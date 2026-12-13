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

//! The unlock sheet's rules (`design/y4-crypto-images.md` §2.3): which encrypted formats have a
//! recovery key, and how one is typed. The engine takes the key as the grouped text.

/// How a format writes its recovery key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryLayout {
    /// APFS (Encrypted): 24 letters and digits in six groups of four.
    Apple,
    /// BitLocker's recovery password: 48 digits in eight groups of six.
    BitLocker,
}

impl RecoveryLayout {
    /// The layout of the volume format named `format`, or `None` when it has no recovery key.
    pub fn of(format: &str) -> Option<Self> {
        match format {
            // FileVault 2 prints its personal recovery key the way APFS does.
            "APFS" | "Core Storage" => Some(Self::Apple),
            "BitLocker" => Some(Self::BitLocker),
            _ => None,
        }
    }

    /// Groups and characters in each.
    fn groups(self) -> (usize, usize) {
        match self {
            Self::Apple => (6, 4),
            Self::BitLocker => (8, 6),
        }
    }

    /// Characters in a whole key, without the hyphens.
    pub fn length(self) -> usize {
        let (count, size) = self.groups();
        count * size
    }

    /// `c` as the key holds it, or `None` for a character it cannot hold.
    fn accept(self, c: char) -> Option<char> {
        match self {
            Self::Apple => c.is_ascii_alphanumeric().then(|| c.to_ascii_uppercase()),
            Self::BitLocker => c.is_ascii_digit().then_some(c),
        }
    }

    /// Appends the characters of `text` the key can hold to `raw`, up to a whole key. Hyphens and
    /// spaces typed or pasted are dropped: [`Self::grouped`] puts them back.
    pub fn push(self, raw: &mut String, text: &str) {
        for c in text.chars().filter_map(|c| self.accept(c)) {
            if raw.len() >= self.length() {
                break;
            }
            raw.push(c);
        }
    }

    /// `raw` with the hyphens of the layout.
    pub fn grouped(self, raw: &str) -> String {
        let (_, size) = self.groups();
        let mut out = String::with_capacity(raw.len() + raw.len() / size);
        for (i, c) in raw.chars().enumerate() {
            if i > 0 && i % size == 0 {
                out.push('-');
            }
            out.push(c);
        }
        out
    }

    /// The shape shown in the empty field.
    pub fn pattern(self) -> &'static str {
        match self {
            Self::Apple => "XXXX-XXXX-XXXX-XXXX-XXXX-XXXX",
            Self::BitLocker => "000000-000000-000000-000000-000000-000000-000000-000000",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_key_is_grouped_as_it_is_typed_or_pasted() {
        let layout = RecoveryLayout::of("APFS").unwrap();
        let mut raw = String::new();
        layout.push(&mut raw, "abcd-ef");
        assert_eq!(layout.grouped(&raw), "ABCD-EF");
        layout.push(&mut raw, " ghjk lmnp qrst uvwx yz!! 12345678");
        assert_eq!(raw.len(), layout.length());
        assert_eq!(layout.grouped(&raw), "ABCD-EFGH-JKLM-NPQR-STUV-WXYZ");
        assert_eq!(layout.pattern().len(), layout.grouped(&raw).len());
    }

    #[test]
    fn a_bitlocker_recovery_password_takes_digits_only() {
        let layout = RecoveryLayout::of("BitLocker").unwrap();
        let mut raw = String::new();
        layout.push(&mut raw, &"12ab-34".repeat(20));
        assert_eq!(raw.len(), 48);
        assert!(raw.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(layout.pattern().len(), layout.grouped(&raw).len());
        assert_eq!(RecoveryLayout::of("LUKS"), None);
        assert_eq!(
            RecoveryLayout::of("Core Storage"),
            RecoveryLayout::of("APFS"),
            "a FileVault 2 recovery key is typed like an APFS one"
        );
    }
}
