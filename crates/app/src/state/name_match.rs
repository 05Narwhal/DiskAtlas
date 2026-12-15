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

//! Name matching for the live filter and "Select by pattern" (Y5 Q2).
//!
//! One rule for both. Text without a wildcard matches names that contain it; text with `*` (any
//! run of characters) or `?` (one character) must match the whole name. Case does not matter.
//! The match is linear in the name and the pattern together (no backtracking blow-up), and a
//! name or pattern is never indexed past its end, so hostile names cost nothing extra.

use std::sync::Arc;

/// A compiled pattern: lowercase characters, with the wildcards kept apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameMatcher {
    /// The pattern as typed, lowercased. Empty matches every name.
    pattern: Arc<[char]>,
    /// True when it holds `*` or `?`: the whole name must match.
    wild: bool,
}

impl NameMatcher {
    /// The matcher for `text`, or `None` when `text` is empty (it narrows nothing).
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let pattern: Arc<[char]> = text.chars().flat_map(char::to_lowercase).collect();
        let wild = pattern.iter().any(|&c| c == '*' || c == '?');
        Some(Self { pattern, wild })
    }

    /// True when `name` matches.
    pub fn matches(&self, name: &str) -> bool {
        let name: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
        if self.wild {
            glob(&self.pattern, &name)
        } else {
            contains(&name, &self.pattern)
        }
    }
}

/// True when `needle` occurs in `hay`.
fn contains(hay: &[char], needle: &[char]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|window| window == needle)
}

/// Whole-string wildcard match with the classic two-pointer walk: on a mismatch it falls back to
/// the last `*`, so the work is at most `pattern.len() * name.len()` steps, never exponential.
fn glob(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((star_p, star_n)) => {
                    p = star_p + 1;
                    n = star_n + 1;
                    star = Some((star_p, star_n + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p.min(pattern.len())..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(pattern: &str, name: &str) -> bool {
        NameMatcher::new(pattern).is_some_and(|matcher| matcher.matches(name))
    }

    #[test]
    fn plain_text_is_a_case_blind_substring() {
        assert!(hit("rep", "Annual Report.pdf"));
        assert!(!hit("rpt", "Annual Report.pdf"));
        assert!(hit("\u{1F600}", "party \u{1F600}.png"));
        assert!(NameMatcher::new("").is_none());
    }

    #[test]
    fn wildcards_match_the_whole_name() {
        assert!(hit("*.PNG", "a.png"));
        assert!(!hit("*.png", "a.png.bak"));
        assert!(hit("img_??.jpg", "IMG_07.jpg"));
        assert!(!hit("img_??.jpg", "img_7.jpg"));
        assert!(hit("a*b*c", "aXXbYYc"));
        assert!(hit("*", ""));
        assert!(hit("**a", "a"));
        assert!(!hit("?", ""));
    }

    #[test]
    fn a_hostile_pattern_stays_linear() {
        let pattern = "a*".repeat(2000) + "b";
        let name = "a".repeat(5000);
        let started = std::time::Instant::now();
        assert!(!hit(&pattern, &name));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
