# Y4 lane E: ext, qcow2, archives

## E0 (2026-12-02): `atlas-ext` and the reader — in progress

Approach (advisor, moment 1): the old `fs/ext` is a wrapper around the third-party `ext4-view`, so E0 writes an own reader in the new crate `Libraries\Rust\atlas-ext` (work in the sibling worktree `atlas-ext-y4e`, branch `y4-e`), from the kernel's ext4 documentation and measurements; `ext4-view`'s source is not read.

Julian, 2026-12-02 (e12022048494ca): the new Y4 crates are GPL-3.0-or-later.

**Open.**
- unverified: Julian's relicensing request, relayed by the manager during E0, in his words: "oh could you also change high-value atlas-* packages like NTFS and APFS with a lot of efort put into read and write into the same GPL or later licensce you just sent to lane E?" (meaning GPL-3.0-or-later). Not part of E0. Note for Z: before editing, Z lists the existing atlas-* crates it proposes to relicense (NTFS, APFS and others with substantial read and write work) and gets Julian's OK on that list through ask.ps1, before Publish; already published MIT/Apache versions stay under that licence -> Z
