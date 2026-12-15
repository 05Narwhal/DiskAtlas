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

//! The command palette's rules (Y5 Q3): fuzzy matching of a typed query against command names,
//! the order of the list, and the list of recent commands. Pure, so it is tested without a window.

/// How many recent commands are kept.
pub const RECENT_CAP: usize = 8;

/// The setting that holds the recent command ids, comma separated, newest first.
pub const RECENT_KEY: &str = "palette.recent";

/// How well `query` matches `label`, or `None` when it does not. Every character of the query
/// must appear in the label in order (case-blind, spaces in the query ignored). A match scores
/// higher at the start of a word, in a run of neighbours and early in the name. One pass over the
/// label: the cost is linear however hostile the query is.
pub fn score(query: &str, label: &str) -> Option<i32> {
    let mut wanted = query
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .peekable();
    wanted.peek()?;
    let mut total = 0i32;
    let mut previous_matched = false;
    let mut word_start = true;
    for (at, ch) in label.chars().enumerate() {
        let Some(&next) = wanted.peek() else {
            break;
        };
        let mut lowered = ch.to_lowercase();
        let hit = lowered.next() == Some(next) && lowered.next().is_none();
        if hit {
            wanted.next();
            total += 1;
            if word_start {
                total += 8;
            }
            if previous_matched {
                total += 5;
            }
            if at == 0 {
                total += 4;
            }
            // Early matches beat late ones, a little.
            total -= i32::try_from(at.min(40)).unwrap_or(40) / 8;
        }
        previous_matched = hit;
        word_start = !ch.is_alphanumeric();
    }
    wanted
        .peek()
        .is_none()
        .then_some(total + contiguous_bonus(query, label))
}

/// The query typed as one run inside the label ("enc" in "enclosing") beats letters that happen
/// to be found in order across it; at the start of a word it beats a run in the middle of one.
fn contiguous_bonus(query: &str, label: &str) -> i32 {
    let needle: String = query
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let hay: String = label.chars().flat_map(char::to_lowercase).collect();
    let Some(at) = hay.find(&needle) else {
        return 0;
    };
    let word_start = hay[..at]
        .chars()
        .next_back()
        .is_none_or(|before| !before.is_alphanumeric());
    if word_start { 40 } else { 25 }
}

/// What the palette needs to know about a command to order it.
pub struct Row<'a> {
    pub id: &'a str,
    pub label: &'a str,
}

/// The positions of `rows` to show, best first. No query: the recent commands in recency order,
/// then the rest as the registry lists them. A query: the rows it matches, by score, ties broken
/// by recency and then by registry order.
pub fn order(rows: &[Row<'_>], query: &str, recent: &[String]) -> Vec<usize> {
    let recency = |id: &str| recent.iter().position(|r| r == id).unwrap_or(usize::MAX);
    let mut shown: Vec<(usize, i32)> = if query.trim().is_empty() {
        (0..rows.len()).map(|at| (at, 0)).collect()
    } else {
        rows.iter()
            .enumerate()
            .filter_map(|(at, row)| score(query, row.label).map(|s| (at, s)))
            .collect()
    };
    shown.sort_by(|(a, score_a), (b, score_b)| {
        score_b
            .cmp(score_a)
            .then_with(|| recency(rows[*a].id).cmp(&recency(rows[*b].id)))
            .then_with(|| a.cmp(b))
    });
    shown.into_iter().map(|(at, _)| at).collect()
}

/// Reads the saved recent list: ids `known` accepts, once each, at most [`RECENT_CAP`].
pub fn read_recent(saved: Option<&str>, known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in saved.unwrap_or_default().split(',').map(str::trim) {
        if !id.is_empty() && known(id) && !out.iter().any(|seen| seen == id) {
            out.push(id.to_owned());
        }
        if out.len() == RECENT_CAP {
            break;
        }
    }
    out
}

/// `recent` with `id` put first.
pub fn push_recent(recent: &[String], id: &str) -> Vec<String> {
    let mut out = vec![id.to_owned()];
    out.extend(recent.iter().filter(|r| *r != id).cloned());
    out.truncate(RECENT_CAP);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row<'static>> {
        vec![
            Row {
                id: "select_all",
                label: "Select all",
            },
            Row {
                id: "select_by_pattern",
                label: "Select by pattern",
            },
            Row {
                id: "open_terminal",
                label: "Open a terminal here",
            },
            Row {
                id: "open_settings",
                label: "Open Settings",
            },
        ]
    }

    #[test]
    fn a_query_must_match_in_order_and_ignores_case() {
        assert!(score("OSET", "Open Settings").is_some());
        assert!(score("tso", "Open Settings").is_none());
        assert!(score("", "Open Settings").is_none());
        assert!(score("zzz", "Open Settings").is_none());
    }

    #[test]
    fn word_starts_and_runs_rank_first() {
        let list = rows();
        let shown = order(&list, "term", &[]);
        assert_eq!(list[shown[0]].id, "open_terminal");
        // "sbp" is the starts of "Select by pattern", not of "Select all".
        let shown = order(&list, "sbp", &[]);
        assert_eq!(shown.len(), 1);
        assert_eq!(list[shown[0]].id, "select_by_pattern");
    }

    #[test]
    fn a_contiguous_word_beats_scattered_letters() {
        let list = vec![
            Row {
                id: "quick_look",
                label: "Open or close Quick Look",
            },
            Row {
                id: "enclosing",
                label: "Go to the enclosing folder",
            },
        ];
        let shown = order(&list, "enc", &[]);
        assert_eq!(list[shown[0]].id, "enclosing");
    }

    #[test]
    fn recent_commands_lead_an_empty_query_and_break_ties() {
        let list = rows();
        let recent = vec!["open_settings".to_owned()];
        assert_eq!(list[order(&list, "", &recent)[0]].id, "open_settings");
        // Both open commands match "open" equally well; the recent one is first.
        let shown = order(&list, "open", &recent);
        assert_eq!(list[shown[0]].id, "open_settings");
    }

    #[test]
    fn a_hostile_query_stays_cheap_and_never_panics() {
        let query = "a".repeat(100_000);
        assert!(score(&query, "Open Settings").is_none());
        let label = "ab".repeat(50_000);
        assert!(score(&"ab".repeat(1000), &label).is_some());
        assert!(score("\u{130}\u{0}\u{1f600}", "Open").is_none());
    }

    #[test]
    fn the_recent_list_is_deduplicated_capped_and_drops_unknown_ids() {
        let known = |id: &str| id != "gone";
        let saved = "a,b,a,gone,,c,d,e,f,g,h,i,j";
        let read = read_recent(Some(saved), &known);
        assert_eq!(read, ["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert!(read_recent(None, &known).is_empty());
        let pushed = push_recent(&read, "d");
        assert_eq!(pushed[0], "d");
        assert_eq!(pushed.len(), RECENT_CAP);
        assert_eq!(push_recent(&read, "z").len(), RECENT_CAP);
    }
}
