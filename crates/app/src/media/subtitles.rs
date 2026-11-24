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

//! Subtitle text (X4 W13): SRT, WebVTT and ASS/SSA parsed into cues the player draws itself.
//! The text comes from a hostile file (an ffmpeg extraction of a track, or a sidecar file next to
//! the video), so the input, the cue count and every cue's length are capped, and a malformed
//! line is skipped, never an error. ASS keeps its alignment (`\an`), position (`\pos`), bold and
//! italic; karaoke, drawings and the rest of the override tags are dropped.

use std::path::{Path, PathBuf};

use super::probe::{SubtitleInfo, SubtitleKind};

/// Largest subtitle text read, in bytes.
pub const MAX_INPUT: usize = 16 * 1024 * 1024;

/// Most cues kept.
const MAX_CUES: usize = 100_000;

/// Longest cue text kept, in characters.
const MAX_CUE_CHARS: usize = 2_000;

/// Latest time believed: a day.
const MAX_SECONDS: f64 = 86_400.0;

/// How many earlier cues [`active`] looks back over, for cues that overlap.
const LOOK_BACK: usize = 8;

/// One line of subtitle text and when it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    /// Seconds from the start of the file.
    pub start: f64,
    /// Seconds from the start of the file; after `start`.
    pub end: f64,
    /// Plain text, lines joined by `\n`.
    pub text: String,
    /// Where the block sits, as a numpad digit (2 bottom centre, 8 top centre, 5 middle).
    pub align: u8,
    /// An exact place for the block's anchor, as fractions of the picture (ASS `\pos`).
    pub pos: Option<(f32, f32)>,
    pub bold: bool,
    pub italic: bool,
}

/// Parses `bytes` as SRT, WebVTT or ASS/SSA, found by their content. Cues come back sorted by
/// start time. Never fails: text that is none of these gives no cues.
pub fn parse(bytes: &[u8]) -> Vec<Cue> {
    let bytes = &bytes[..bytes.len().min(MAX_INPUT)];
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let mut cues = if text.contains("[Script Info]") || text.contains("\nDialogue:") {
        parse_ass(text)
    } else {
        parse_blocks(text)
    };
    cues.retain(|cue| !cue.text.is_empty() && cue.end > cue.start);
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues.truncate(MAX_CUES);
    cues
}

/// The cues showing at `at` seconds, from `cues` sorted by start.
pub fn active(cues: &[Cue], at: f64) -> Vec<&Cue> {
    let after = cues.partition_point(|cue| cue.start <= at);
    cues[after.saturating_sub(LOOK_BACK)..after]
        .iter()
        .filter(|cue| cue.end > at)
        .collect()
}

fn clean_line(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

/// A time as seconds: `h:mm:ss,mmm`, `h:mm:ss.mmm`, `mm:ss.mmm` or ASS `h:mm:ss.cc`.
fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    let mut seconds = 0.0_f64;
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    for part in &parts {
        let value: f64 = part.trim().parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        seconds = seconds * 60.0 + value;
    }
    (seconds <= MAX_SECONDS).then_some(seconds)
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// SRT and WebVTT: blocks of an optional id, a `start --> end` line and the text.
fn parse_blocks(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().map(clean_line).peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else {
            continue;
        };
        // WebVTT cue settings follow the end time ("align:start line:0%").
        let to = to.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (parse_time(from), parse_time(to)) else {
            continue;
        };
        let mut body = String::new();
        // Markup on some of the lines only would style them all: a cue is italic or bold when
        // every one of its lines is.
        let mut italic = true;
        let mut bold = true;
        let mut align = 2;
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() || next.contains("-->") {
                break;
            }
            let next = lines.next().unwrap_or_default();
            let (plain, found) = strip_tags(next);
            italic &= found.italic;
            bold &= found.bold;
            if let Some(an) = found.align {
                align = an;
            }
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(plain.trim());
        }
        let body: String = decode_entities(&body).chars().take(MAX_CUE_CHARS).collect();
        let styled = !body.is_empty();
        cues.push(Cue {
            start,
            end,
            text: body,
            align,
            pos: None,
            bold: bold && styled,
            italic: italic && styled,
        });
        if cues.len() >= MAX_CUES {
            break;
        }
    }
    cues
}

#[derive(Default)]
struct Found {
    italic: bool,
    bold: bool,
    align: Option<u8>,
    pos: Option<(f32, f32)>,
    drawing: bool,
}

/// Text without `<...>` markup and `{...}` override blocks, and what the blocks said.
fn strip_tags(line: &str) -> (String, Found) {
    let mut out = String::new();
    let mut found = Found::default();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        let close = match c {
            '<' => '>',
            '{' => '}',
            _ => {
                out.push(c);
                continue;
            }
        };
        let tag: String = chars.by_ref().take_while(|&d| d != close).collect();
        if close == '>' {
            match tag.trim().to_ascii_lowercase().as_str() {
                "i" => found.italic = true,
                "b" => found.bold = true,
                _ => {}
            }
        } else {
            override_block(&tag, &mut found);
        }
    }
    (out, found)
}

/// The tags of one `{...}` block that matter: `\an`, `\pos`, `\i1`, `\b1`, and `\p1` (a drawing).
fn override_block(block: &str, found: &mut Found) {
    for tag in block.split('\\').skip(1) {
        if let Some(digit) = tag.strip_prefix("an").and_then(|r| r.chars().next())
            && let Some(an) = digit.to_digit(10).filter(|d| (1..=9).contains(d))
        {
            found.align = Some(an as u8);
        } else if let Some(args) = tag.strip_prefix("pos(") {
            let args = args.trim_end_matches(')');
            let mut numbers = args.split(',').filter_map(|n| n.trim().parse::<f32>().ok());
            if let (Some(x), Some(y)) = (numbers.next(), numbers.next())
                && x.is_finite()
                && y.is_finite()
            {
                found.pos = Some((x, y));
            }
        } else if tag.starts_with("i1") {
            found.italic = true;
        } else if tag.starts_with("b1") {
            found.bold = true;
        } else if let Some(rest) = tag.strip_prefix('p')
            && rest
                .chars()
                .next()
                .is_some_and(|d| ('1'..='9').contains(&d))
        {
            found.drawing = true;
        }
    }
}

/// ASS and SSA: the `[Events]` section's `Dialogue:` lines, columns named by its `Format:`.
fn parse_ass(text: &str) -> Vec<Cue> {
    let (mut res_x, mut res_y) = (384.0_f32, 288.0_f32);
    let mut in_events = false;
    let mut columns: Vec<String> = Vec::new();
    let mut cues = Vec::new();
    for line in text.lines().map(clean_line) {
        let line = line.trim_start();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if let Some(value) = line.strip_prefix("PlayResX:") {
            res_x = value
                .trim()
                .parse()
                .ok()
                .filter(|v| *v > 0.0)
                .unwrap_or(res_x);
        } else if let Some(value) = line.strip_prefix("PlayResY:") {
            res_y = value
                .trim()
                .parse()
                .ok()
                .filter(|v| *v > 0.0)
                .unwrap_or(res_y);
        }
        if !in_events {
            continue;
        }
        if let Some(format) = line.strip_prefix("Format:") {
            columns = format
                .split(',')
                .map(|name| name.trim().to_ascii_lowercase())
                .collect();
        } else if let Some(dialogue) = line.strip_prefix("Dialogue:") {
            let count = columns.len().max(1);
            let fields: Vec<&str> = dialogue.splitn(count, ',').collect();
            let field = |name: &str| {
                columns
                    .iter()
                    .position(|c| c == name)
                    .and_then(|i| fields.get(i))
                    .copied()
            };
            let (Some(start), Some(end), Some(body)) = (
                field("start").and_then(parse_time),
                field("end").and_then(parse_time),
                field("text"),
            ) else {
                continue;
            };
            let body = body
                .replace("\\N", "\n")
                .replace("\\n", "\n")
                .replace("\\h", " ");
            let (plain, found) = strip_tags(&body);
            if found.drawing {
                continue;
            }
            cues.push(Cue {
                start,
                end,
                text: plain.trim().chars().take(MAX_CUE_CHARS).collect(),
                align: found.align.unwrap_or(2),
                pos: found
                    .pos
                    .map(|(x, y)| ((x / res_x).clamp(0.0, 1.0), (y / res_y).clamp(0.0, 1.0))),
                bold: found.bold,
                italic: found.italic,
            });
            if cues.len() >= MAX_CUES {
                break;
            }
        }
    }
    cues
}

/// A subtitle file next to a video.
#[derive(Debug, Clone, PartialEq)]
pub struct Sidecar {
    pub path: PathBuf,
    /// The language suffix of its name ("en" of `film.en.srt`), when it has one.
    pub language: Option<String>,
}

/// Whether `names` has subtitle files of `video`: the same base name, an `.srt`, `.ass`, `.ssa`
/// or `.vtt` extension, and an optional language between ("film.en.srt", "film.pt-BR.vtt").
/// `dir` is where they are; the names are the folder's, compared without regard to case.
pub fn sidecars(dir: &Path, video_name: &str, names: &[String]) -> Vec<Sidecar> {
    let base = video_name
        .rsplit_once('.')
        .map_or(video_name, |(base, _)| base)
        .to_lowercase();
    let mut found: Vec<Sidecar> = names
        .iter()
        .filter_map(|name| {
            let lower = name.to_lowercase();
            let stem = ["srt", "ass", "ssa", "vtt"]
                .iter()
                .find_map(|ext| lower.strip_suffix(&format!(".{ext}")))?;
            let language = if stem == base {
                None
            } else {
                let rest = stem.strip_prefix(&base)?.strip_prefix('.')?;
                let tag_ok = !rest.is_empty()
                    && rest.len() <= 12
                    && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
                if !tag_ok {
                    return None;
                }
                Some(rest.to_owned())
            };
            Some(Sidecar {
                path: dir.join(name),
                language,
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// The name of a language code for the CC menu ("eng", "en" and "en-US" are English); the code
/// itself when it is not one of the common ones.
pub fn language_name(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    let primary = lower.split(['-', '_']).next().unwrap_or("");
    let name = match primary {
        "en" | "eng" => "English",
        "de" | "deu" | "ger" => "German",
        "fr" | "fra" | "fre" => "French",
        "es" | "spa" => "Spanish",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "nl" | "nld" | "dut" => "Dutch",
        "sv" | "swe" => "Swedish",
        "ru" | "rus" => "Russian",
        "pl" | "pol" => "Polish",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "zh" | "zho" | "chi" => "Chinese",
        "ar" | "ara" => "Arabic",
        "tr" | "tur" => "Turkish",
        _ => return code.to_owned(),
    };
    name.to_owned()
}

/// Where a track's cues come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A text stream of the video, extracted as ASS when `ass` (it keeps position and style).
    Text { stream: u32, ass: bool },
    /// A picture stream of the video: ffmpeg burns it into the frames.
    Bitmap(u32),
    /// A subtitle file next to the video.
    File(PathBuf),
}

/// One entry of the CC menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub label: String,
    /// The language tag, when the track or file name has one.
    pub language: Option<String>,
    pub source: Source,
}

/// The tracks of the video itself, in file order.
pub fn embedded_tracks(subtitles: &[SubtitleInfo]) -> Vec<Track> {
    subtitles
        .iter()
        .enumerate()
        .map(|(n, info)| {
            let language = info
                .language
                .clone()
                .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("und"));
            let name = language.as_deref().map(language_name);
            let title = info.title.clone().filter(|t| !t.trim().is_empty());
            let label = match (name, title) {
                (Some(name), Some(title)) if !title.eq_ignore_ascii_case(&name) => {
                    format!("{name} · {title}")
                }
                (Some(name), _) => name,
                (None, Some(title)) => title,
                (None, None) => format!("Track {}", n + 1),
            };
            let source = match info.kind {
                SubtitleKind::Bitmap => Source::Bitmap(info.index),
                SubtitleKind::Text => Source::Text {
                    stream: info.index,
                    ass: matches!(info.codec.as_str(), "ass" | "ssa"),
                },
            };
            Track {
                label,
                language,
                source,
            }
        })
        .collect()
}

/// The tracks that are files next to the video.
pub fn file_tracks(found: &[Sidecar]) -> Vec<Track> {
    found
        .iter()
        .map(|file| {
            let label = match &file.language {
                Some(language) => format!("{} (file)", language_name(language)),
                None => file.path.file_name().map_or_else(
                    || "Subtitles".to_owned(),
                    |n| n.to_string_lossy().into_owned(),
                ),
            };
            Track {
                label,
                language: file.language.clone(),
                source: Source::File(file.path.clone()),
            }
        })
        .collect()
}

/// The first track in the language `remembered` names (what `language_name` gives), `None` for
/// "off", an empty memory or no match.
pub fn preferred(tracks: &[Track], remembered: &str) -> Option<usize> {
    if remembered.is_empty() || remembered == "off" {
        return None;
    }
    tracks.iter().position(|track| {
        track
            .language
            .as_deref()
            .is_some_and(|language| language_name(language) == remembered)
    })
}

/// How the letters of a cue are drawn: the Quick Look › Subtitles settings (X5 Y13), read once
/// per frame by the player and by the settings page's preview line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Multiplies the size set from the picture's height.
    pub scale: f32,
    /// The letters' colour as 0xRRGGBB.
    pub color: u32,
    pub background: Background,
    /// The dark line around each letter, in logical pixels.
    pub outline: f32,
    /// Draw with the system's own typeface instead of the app's.
    pub system_font: bool,
    /// How far above the bottom edge the lowest line sits, as a fraction of the picture height.
    pub lift: f32,
    /// Ignore the file's placement, bold and italic.
    pub override_ass: bool,
}

/// What sits behind the letters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Background {
    None,
    /// A soft dark shadow under the letters.
    Shadow,
    /// A box, with this opacity (0.1 to 1.0).
    Boxed(f32),
}

impl Style {
    /// The style the settings words describe. An unknown word gives the default for its setting.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per setting; a struct would only rename them"
    )]
    pub fn from_settings(
        size: &str,
        color: &str,
        background: &str,
        box_opacity: i64,
        outline: &str,
        font: &str,
        position: i64,
        override_ass: bool,
    ) -> Self {
        Self {
            scale: match size {
                "xs" => 0.7,
                "s" => 0.85,
                "l" => 1.25,
                "xl" => 1.6,
                _ => 1.0,
            },
            color: match color {
                "yellow" => 0xFFE14D,
                "cyan" => 0x4DE1FF,
                "green" => 0x7DFF8A,
                _ => 0xFFFFFF,
            },
            background: match background {
                "shadow" => Background::Shadow,
                "box" => Background::Boxed(box_opacity.clamp(10, 100) as f32 / 100.0),
                _ => Background::None,
            },
            outline: match outline {
                "none" => 0.0,
                "thin" => 1.0,
                "thick" => 2.5,
                _ => 1.5,
            },
            system_font: font == "system",
            lift: position.clamp(0, 40) as f32 / 100.0,
            override_ass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_and_vtt_give_timed_plain_text() {
        let srt = "1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Hello</i> &amp; {\\an8}hi\r\nsecond\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,250\r\n<i>later</i>\r\n";
        let cues = parse(srt.as_bytes());
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start, cues[0].end), (1.5, 3.0));
        assert_eq!(cues[0].text, "Hello & hi\nsecond");
        assert!(
            !cues[0].italic,
            "one italic line does not make the cue italic"
        );
        assert_eq!(cues[0].align, 8);
        assert_eq!(cues[1].start, 60.0);
        assert!(cues[1].italic);
        let vtt = "WEBVTT\n\n00:05.000 --> 00:07.000 align:start line:0%\nvtt line\n";
        let cues = parse(vtt.as_bytes());
        assert_eq!(
            (cues[0].start, cues[0].end, cues[0].text.as_str()),
            (5.0, 7.0, "vtt line")
        );
    }

    #[test]
    fn ass_keeps_position_and_style_and_drops_drawings() {
        let ass = "[Script Info]\nPlayResX: 640\nPlayResY: 480\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\an7\\pos(320,120)\\i1}Top, left\\Nnext\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}\nDialogue: 0,0:00:05.00,0:00:04.00,Default,,0,0,0,,backwards\n";
        let cues = parse(ass.as_bytes());
        assert_eq!(cues.len(), 1, "{cues:?}");
        assert_eq!(cues[0].text, "Top, left\nnext");
        assert_eq!((cues[0].align, cues[0].italic), (7, true));
        assert_eq!(cues[0].pos, Some((0.5, 0.25)));
    }

    #[test]
    fn hostile_text_gives_few_cues_never_a_panic() {
        assert!(parse(b"").is_empty());
        assert!(parse(&[0xff, 0xfe, 0, 1, 2]).is_empty());
        assert!(parse(b"00:00:99999999999 --> 00:00:01\nx").is_empty());
        let long = format!("00:00:01,000 --> 00:00:02,000\n{}\n", "a".repeat(100_000));
        assert_eq!(
            parse(long.as_bytes())[0].text.chars().count(),
            MAX_CUE_CHARS
        );
        assert!(parse(b"[Events]\nFormat: Start\nDialogue: 0:00:01.00\n").is_empty());
    }

    #[test]
    fn the_cues_showing_now_are_found_even_when_they_overlap() {
        let cue = |start, end| Cue {
            start,
            end,
            text: "x".to_owned(),
            align: 2,
            pos: None,
            bold: false,
            italic: false,
        };
        let cues = [cue(0.0, 10.0), cue(2.0, 3.0), cue(4.0, 5.0)];
        assert_eq!(active(&cues, 2.5).len(), 2);
        assert_eq!(active(&cues, 3.5).len(), 1);
        assert_eq!(active(&cues, 4.5).len(), 2);
        assert!(active(&cues, 11.0).is_empty());
        assert!(active(&[], 1.0).is_empty());
    }

    #[test]
    fn sidecars_match_the_base_name_and_an_optional_language() {
        let names: Vec<String> = [
            "Film.mkv",
            "Film.srt",
            "film.EN.srt",
            "Film.pt-BR.vtt",
            "Film Extras.srt",
            "Other.srt",
            "Film.en.txt",
        ]
        .iter()
        .map(|n| (*n).to_owned())
        .collect();
        let found = sidecars(Path::new("d"), "Film.mkv", &names);
        let langs: Vec<_> = found.iter().map(|s| s.language.as_deref()).collect();
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(
            langs.contains(&None) && langs.contains(&Some("en")) && langs.contains(&Some("pt-br"))
        );
        assert_eq!(language_name("eng"), "English");
        assert_eq!(language_name("xx"), "xx");
    }

    #[test]
    fn tracks_are_labelled_and_the_remembered_language_is_found() {
        let info =
            |index, codec: &str, kind, language: Option<&str>, title: Option<&str>| SubtitleInfo {
                index,
                codec: codec.to_owned(),
                kind,
                language: language.map(str::to_owned),
                title: title.map(str::to_owned),
            };
        let mut tracks = embedded_tracks(&[
            info(2, "ass", SubtitleKind::Text, Some("eng"), Some("Signs")),
            info(
                3,
                "hdmv_pgs_subtitle",
                SubtitleKind::Bitmap,
                Some("ger"),
                None,
            ),
            info(4, "subrip", SubtitleKind::Text, Some("und"), None),
        ]);
        assert_eq!(tracks[0].label, "English · Signs");
        assert_eq!(
            tracks[0].source,
            Source::Text {
                stream: 2,
                ass: true
            }
        );
        assert_eq!(tracks[1].label, "German");
        assert_eq!(tracks[1].source, Source::Bitmap(3));
        assert_eq!(tracks[2].label, "Track 3");
        tracks.extend(file_tracks(&[Sidecar {
            path: PathBuf::from("film.fr.srt"),
            language: Some("fr".into()),
        }]));
        assert_eq!(tracks[3].label, "French (file)");
        assert_eq!(preferred(&tracks, "German"), Some(1));
        assert_eq!(preferred(&tracks, "French"), Some(3));
        assert_eq!(preferred(&tracks, "off"), None);
        assert_eq!(preferred(&tracks, "Polish"), None);
    }

    #[test]
    fn style_words_map_and_unknown_words_fall_back() {
        let d = Style::from_settings("m", "white", "none", 60, "medium", "theme", 0, false);
        assert_eq!(d.scale, 1.0);
        assert_eq!(d.outline, 1.5);
        assert_eq!(d.background, Background::None);
        let odd = Style::from_settings("??", "??", "??", 0, "??", "??", 999, true);
        assert_eq!((odd.scale, odd.color, odd.outline), (1.0, 0xFFFFFF, 1.5));
        assert_eq!(odd.lift, 0.4);
        let boxed = Style::from_settings("xl", "yellow", "box", 5, "thick", "system", -3, false);
        assert_eq!(boxed.background, Background::Boxed(0.1));
        assert_eq!(
            (boxed.scale, boxed.lift, boxed.system_font),
            (1.6, 0.0, true)
        );
    }
}
