// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! The rules for previewing an HTML file in the webview (decision X3).
//!
//! Pure string work, no webview here: which names are HTML, how the page is wrapped so it cannot
//! reach the network until the user asks, and which navigations the webview may follow (none
//! away from the file). The file's bytes are hostile, so nothing here panics or scans more than
//! a bounded prefix.

/// The extensions the webview renders. `.svg` as a document and `.mht` are not included.
pub fn is_html_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".html") || name.ends_with(".htm") || name.ends_with(".xhtml")
}

/// Policy while remote content is blocked: nothing but inline and `data:` resources, no
/// connections, no frames, no forms posting out.
const CSP_LOCAL: &str = "default-src 'none'; img-src data: blob:; media-src data: blob:; \
    font-src data:; style-src 'unsafe-inline' data:; script-src 'unsafe-inline'; \
    form-action 'none'; base-uri 'none'";

/// Policy after "Load remote content": resources may come from anywhere over the network, but
/// the page still cannot post a form or be framed into something else.
const CSP_REMOTE: &str = "default-src * data: blob: 'unsafe-inline'; form-action 'none'";

/// How far into the file the start tags are searched for: a doctype is a short line, and a
/// hostile file must not make this scan long.
const PROLOGUE_BYTES: usize = 1024;

/// The page with a Content-Security-Policy `<meta>` placed first, after a leading doctype when
/// there is one (a tag before the doctype would put the page in quirks mode).
pub fn wrap(html: &str, load_remote: bool) -> String {
    let policy = if load_remote { CSP_REMOTE } else { CSP_LOCAL };
    let meta = format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{policy}\">");
    let body = html.strip_prefix('\u{feff}').unwrap_or(html);
    let at = doctype_end(body).unwrap_or(0);
    let mut out = String::with_capacity(body.len() + meta.len());
    out.push_str(&body[..at]);
    out.push_str(&meta);
    out.push_str(&body[at..]);
    out
}

/// The byte offset just past a leading `<!doctype ...>`, when the file starts with one.
fn doctype_end(html: &str) -> Option<usize> {
    let mut limit = html.len().min(PROLOGUE_BYTES);
    while !html.is_char_boundary(limit) {
        limit -= 1;
    }
    let head = &html[..limit];
    let start = head.len() - head.trim_start().len();
    let rest = &head[start..];
    let tag = rest.get(..9)?;
    if !tag.eq_ignore_ascii_case("<!doctype") {
        return None;
    }
    let close = rest.find('>')?;
    Some(start + close + 1)
}

/// Whether the webview may navigate to `url`. The page itself loads as `about:blank` or a
/// `data:` document depending on the platform; every other address, a link the user clicks or
/// a redirect the page asks for, is refused.
pub fn allow_navigation(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    url == "about:blank" || url.starts_with("data:text/html")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_html_name("Index.HTML"));
        assert!(is_html_name("a.xhtml"));
        assert!(!is_html_name("a.svg"));
        assert!(!is_html_name("a.html.txt"));
    }

    #[test]
    fn policy_goes_after_the_doctype() {
        let page = wrap("<!DOCTYPE html>\n<html><body>x</body></html>", false);
        assert!(page.starts_with("<!DOCTYPE html><meta http-equiv"));
        assert!(page.ends_with("\n<html><body>x</body></html>"));
        let bare = wrap("\u{feff}<p>x</p>", false);
        assert!(bare.starts_with("<meta http-equiv"));
        assert!(bare.contains("default-src 'none'"));
        assert!(wrap("<p>x</p>", true).contains("default-src *"));
    }

    #[test]
    fn hostile_input_is_handled() {
        // Doctype with no end, multibyte text across the scan limit, empty file.
        let unclosed = format!("<!doctype {}", "é".repeat(2000));
        assert!(wrap(&unclosed, false).starts_with("<meta"));
        assert!(wrap(&"é".repeat(2000), false).starts_with("<meta"));
        assert!(wrap("", false).starts_with("<meta"));
        // A doctype that closes past the scan limit is not trusted: the tag goes first.
        let far = format!("<!doctype {}>", "x".repeat(PROLOGUE_BYTES));
        assert!(wrap(&far, false).starts_with("<meta"));
    }

    #[test]
    fn only_the_page_itself_may_load() {
        assert!(allow_navigation("about:blank"));
        assert!(allow_navigation("data:text/html;charset=utf-8,%3Cp%3E"));
        assert!(!allow_navigation("https://example.com/"));
        assert!(!allow_navigation("file:///C:/Windows/win.ini"));
        assert!(!allow_navigation("javascript:alert(1)"));
        assert!(!allow_navigation(""));
    }
}
