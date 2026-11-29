# Y3 lane N progress

## N0: measurements, `$Volume` / `$LogFile` / `hiberfil.sys` readers, the refusals

Built in `atlas-ntfs` (sibling worktree `Libraries/Rust/atlas-ntfs-y3n`, branch `y3-n-ntfs`, commit `8bf1d8e`; see the design's "Changes during build" for why a sibling worktree):

- `volinfo`: `$VOLUME_INFORMATION` version and flags, `Ntfs::volume_state()`.
- `node::Ctx::attributes(n)`: every attribute of a file, extension records included (resident value or joined stream). Used by the checks; N1 and S1 can use it for `$MFT:$BITMAP`, `$Secure`, `$Extend` files.
- `write::logfile::check`: the two restart pages (`RSTR` / `CHKD`, fixups, LFS 1.1 or 2.0, the newer restart area decides, clean flag or no client in use) and the all-`0xFF` reset form.
- `write::volume::preflight` / `Ntfs::check_writable()`: every refusal of design §3's volume table (version, the five flags, unclean log, `hiberfil.sys` `hibr`/`HIBR` in any case, `$MFTMirr`, backup boot sector, `$UpCase`, `$Bitmap` against the system files' clusters, `$MFT:$BITMAP` against records in use, short image, unusual layout, missing `$Secure` / `$Extend` / `$Reparse`). Reads only; `mount_writable` is N3.
- Tests: 53 passing in the crate (31 new): one per refusal, restart-page cases, hostile byte flips over records, boot sector, log and bitmap, `attributes` over an attribute list; clippy `-D warnings` and fmt clean. Ignored test `mkntfs_images_pass_the_preflight` (`Y3_N0_IMAGES`): a 4 KiB and a 1 KiB `mkntfs` image both pass.
- Measurements and what Windows must still settle: design "Changes during build" (N0 lines).

Advisor calls: (1) after the reading: sibling worktree for the crate, readers + refusals this session, Windows measurements carried to the units that use them; (2) before the merge: the mirror check compared up to 16 records and kept the update sequence number, which would refuse Windows volumes and our own later writes, so it now compares four records with the USN masked (commit `59f7a53`, a test for it), the MFT-bitmap probe reads 1 MiB pieces in order, and the Windows-volume risk is an `unverified` item.

**Not on `atlas-ntfs` main yet.** Lane S edits the `atlas-ntfs` main working tree directly (uncommitted `security.rs`, `attr.rs`, `node.rs`, `lib.rs`, `test_volume.rs`), so N0's commits stay on `y3-n-ntfs` in `Libraries/Rust/atlas-ntfs-y3n` until S commits there; then `git rebase main` in the sibling worktree (small additions in the same files) and `git -C atlas-ntfs merge --ff-only y3-n-ntfs`. Asked Julian as e1129144515370 (not blocking). N1 builds on `y3-n-ntfs`; nothing in the app uses N0's code yet, so nothing else is blocked.

**Open.**
- missing: fast-forward of `atlas-ntfs` `y3-n-ntfs` into its `main` (blocked by S's uncommitted work in main's tree, see above) -> N1
- unverified: the preflight on Windows-made volumes (F0's `-Make` VHDs, 4 KiB and 64 KiB clusters): `$Extend` children, a large `$SDS`, an attribute list on `$MFT`, Windows' mirror USNs; a false refusal there blocks N3 -> N3
- unverified: mount-time cost of the free-record probe on a big, old volume (rule 5) -> N3
- missing: the per-item restrictions of design §3 (EFS content, foreign reparse points, metadata files, case-sensitive folders) -> N3
- missing: Windows' log reset form, measured with Windows (provisional all `0xFF`) -> N3
- missing: Windows' unused-record form in a grown `$MFT` (§5.2) -> N1
- missing: `USN_RECORD` version on a Windows journal and the quota flag's place (§6.7, §6.9) -> N6
- missing: where the per-folder case-sensitivity flag is stored (§3) -> N3
