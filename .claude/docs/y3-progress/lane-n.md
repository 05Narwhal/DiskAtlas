# Y3 lane N progress

## N0: measurements, `$Volume` / `$LogFile` / `hiberfil.sys` readers, the refusals

Built in `atlas-ntfs` (sibling worktree `Libraries/Rust/atlas-ntfs-y3n`, branch `y3-n-ntfs`, commit `8bf1d8e`; see the design's "Changes during build" for why a sibling worktree):

- `volinfo`: `$VOLUME_INFORMATION` version and flags, `Ntfs::volume_state()`.
- `node::Ctx::attributes(n)`: every attribute of a file, extension records included (resident value or joined stream). Used by the checks; N1 and S1 can use it for `$MFT:$BITMAP`, `$Secure`, `$Extend` files.
- `write::logfile::check`: the two restart pages (`RSTR` / `CHKD`, fixups, LFS 1.1 or 2.0, the newer restart area decides, clean flag or no client in use) and the all-`0xFF` reset form.
- `write::volume::preflight` / `Ntfs::check_writable()`: every refusal of design §3's volume table (version, the five flags, unclean log, `hiberfil.sys` `hibr`/`HIBR` in any case, `$MFTMirr`, backup boot sector, `$UpCase`, `$Bitmap` against the system files' clusters, `$MFT:$BITMAP` against records in use, short image, unusual layout, missing `$Secure` / `$Extend` / `$Reparse`). Reads only; `mount_writable` is N3.
- Tests: 52 passing in the crate (30 new): one per refusal, restart-page cases, hostile byte flips over records, boot sector, log and bitmap, `attributes` over an attribute list; clippy `-D warnings` and fmt clean. Ignored test `mkntfs_images_pass_the_preflight` (`Y3_N0_IMAGES`): a 4 KiB and a 1 KiB `mkntfs` image both pass.
- Measurements and what Windows must still settle: design "Changes during build" (N0 lines).

Advisor calls: (1) after the reading: sibling worktree for the crate, readers + refusals this session, Windows measurements carried to the units that use them, no Julian ask yet; (2) before the commit: see below.

**Open.**
- missing: the per-item restrictions of design §3 (EFS content, foreign reparse points, metadata files, case-sensitive folders) -> N3
- missing: Windows' log reset form, measured with Windows (provisional all `0xFF`) -> N3
- missing: Windows' unused-record form in a grown `$MFT` (§5.2) -> N1
- missing: `USN_RECORD` version on a Windows journal and the quota flag's place (§6.7, §6.9) -> N6
- missing: where the per-folder case-sensitivity flag is stored (§3) -> N3
