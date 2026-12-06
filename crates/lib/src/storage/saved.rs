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

//! The saved result of a volume's scan: what Settings, Storage shows at once next time while the
//! scan runs again in the background. One small fixed-size record per volume. The file is not
//! trusted: anything but an exact, current record reads as absent.

use super::Breakdown;

const MAGIC: [u8; 4] = *b"DASB";
const VERSION: u32 = 1;
/// Magic, version, serial, time, capacity, over, partial, thirteen categories.
const LEN: usize = 4 + 4 + 8 + 8 + 8 + 8 + 1 + 13 * 8;

/// A breakdown with the volume it is of and when it was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    /// The volume's serial number (a volume formatted again is a different one).
    pub serial: u64,
    /// Seconds since the Unix epoch.
    pub taken: u64,
    pub breakdown: Breakdown,
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(LEN);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.serial.to_le_bytes());
        out.extend_from_slice(&self.taken.to_le_bytes());
        out.extend_from_slice(&self.breakdown.capacity.to_le_bytes());
        out.extend_from_slice(&self.breakdown.over.to_le_bytes());
        out.push(u8::from(self.breakdown.partial));
        for bytes in self.breakdown.bytes {
            out.extend_from_slice(&bytes.to_le_bytes());
        }
        out
    }

    /// `None` for a record of another length or version, with a wrong marker or a flag that is
    /// not 0 or 1.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LEN || bytes.get(..4)? != MAGIC {
            return None;
        }
        let word = |at: usize| -> Option<u64> {
            let end = at.checked_add(8)?;
            Some(u64::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
        };
        if u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?) != VERSION {
            return None;
        }
        let partial = match *bytes.get(40)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let mut parts = [0u64; 13];
        for (i, part) in parts.iter_mut().enumerate() {
            let at = 41usize.checked_add(i.checked_mul(8)?)?;
            *part = word(at)?;
        }
        Some(Self {
            serial: word(8)?,
            taken: word(16)?,
            breakdown: Breakdown {
                bytes: parts,
                capacity: word(24)?,
                over: word(32)?,
                partial,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Saved {
        let mut bytes = [0u64; 13];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i as u64 + 1) * 1000;
        }
        Saved {
            serial: 0xDEAD_BEEF,
            taken: 1_700_000_000,
            breakdown: Breakdown {
                bytes,
                capacity: 99_000,
                over: 7,
                partial: true,
            },
        }
    }

    #[test]
    fn a_record_round_trips() {
        let saved = sample();
        assert_eq!(Saved::decode(&saved.encode()), Some(saved));
    }

    #[test]
    fn a_damaged_record_reads_as_absent() {
        let good = sample().encode();
        assert_eq!(Saved::decode(&[]), None);
        assert_eq!(Saved::decode(&good[..good.len() - 1]), None);
        let mut longer = good.clone();
        longer.push(0);
        assert_eq!(Saved::decode(&longer), None);
        for (at, value) in [(0, b'X'), (4, 9), (40, 2)] {
            let mut bad = good.clone();
            bad[at] = value;
            assert_eq!(Saved::decode(&bad), None, "byte {at}");
        }
        // Every single-byte change either decodes to something or does not; none panics.
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0xFF;
            let _ = Saved::decode(&bad);
        }
    }
}
