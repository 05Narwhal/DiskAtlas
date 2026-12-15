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

//! Which part of a sidebar row gives way first when the sidebar is narrow (Y5 U1).
//!
//! A row has up to three texts: its name, a fact (a size, a format) and a note (a drive letter
//! or the physical disk's name). The name is worth most, then the fact, then the note: the
//! lowest rank shrinks, and ellipsizes, until nothing of it is left before the next rank is
//! touched. The row is a flex row, and flex shrinks every item in proportion to its shrink
//! factor times its basis, so the ranks are factors a thousand times apart: the lower rank
//! takes the whole shortfall until it has none left to give (its minimum width is nothing).
//! [`distribute`] states the same rule as a plain function, which the tests pin down.

/// What a row text is worth. The first is the last to give way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rank {
    Name,
    Fact,
    Note,
}

/// The flex shrink factor of a text of `rank`.
pub fn shrink_factor(rank: Rank) -> f32 {
    match rank {
        Rank::Name => 1e-6,
        Rank::Fact => 1e-3,
        Rank::Note => 1.0,
    }
}

/// One text of a row for [`distribute`]: its whole width, the least it is cut to, its rank.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub natural: f32,
    pub least: f32,
    pub rank: Rank,
}

/// The widths the parts of a row end up with in `room`, flex's way: a shortfall is shared out
/// in proportion to shrink factor times natural width, and a part that reaches its least is
/// frozen there while the rest take what is left.
#[cfg(test)]
pub fn distribute(room: f32, parts: &[Part]) -> Vec<f32> {
    let mut width: Vec<f32> = parts.iter().map(|part| part.natural).collect();
    let mut frozen = vec![false; parts.len()];
    for _ in 0..=parts.len() {
        let excess = width.iter().sum::<f32>() - room;
        if excess <= 0. {
            break;
        }
        let weight: Vec<f32> = parts
            .iter()
            .zip(&frozen)
            .map(|(part, &frozen)| {
                if frozen {
                    0.
                } else {
                    shrink_factor(part.rank) * part.natural
                }
            })
            .collect();
        let total: f32 = weight.iter().sum();
        if total <= 0. {
            break;
        }
        let mut clamped = false;
        for (index, part) in parts.iter().enumerate() {
            if frozen[index] {
                continue;
            }
            let wanted = width[index] - excess * weight[index] / total;
            if wanted < part.least {
                width[index] = part.least;
                frozen[index] = true;
                clamped = true;
            } else {
                width[index] = wanted;
            }
        }
        if !clamped {
            break;
        }
    }
    width
}

#[cfg(test)]
mod tests {
    use super::{Part, Rank, distribute};

    fn row(name: f32, fact: f32, note: f32) -> Vec<Part> {
        vec![
            Part {
                natural: name,
                least: 20.,
                rank: Rank::Name,
            },
            Part {
                natural: fact,
                least: 0.,
                rank: Rank::Fact,
            },
            Part {
                natural: note,
                least: 0.,
                rank: Rank::Note,
            },
        ]
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.5
    }

    #[test]
    fn everything_fits_when_there_is_room() {
        assert_eq!(distribute(400., &row(100., 50., 80.)), vec![100., 50., 80.]);
    }

    #[test]
    fn the_note_goes_first_and_the_others_are_not_touched() {
        let width = distribute(200., &row(100., 50., 80.));
        assert!(near(width[0], 100.) && near(width[1], 50.), "{width:?}");
        assert!(near(width[2], 50.), "{width:?}");
    }

    #[test]
    fn the_fact_shrinks_only_when_the_note_is_gone() {
        let width = distribute(130., &row(100., 50., 80.));
        assert!(near(width[0], 100.) && near(width[2], 0.), "{width:?}");
        assert!(near(width[1], 30.), "{width:?}");
    }

    #[test]
    fn the_name_gives_way_last_and_keeps_its_floor() {
        let width = distribute(60., &row(100., 50., 80.));
        assert!(near(width[1], 0.) && near(width[2], 0.), "{width:?}");
        assert!(near(width[0], 60.), "{width:?}");
        let width = distribute(5., &row(100., 50., 80.));
        assert!(near(width[0], 20.), "{width:?}");
    }
}
