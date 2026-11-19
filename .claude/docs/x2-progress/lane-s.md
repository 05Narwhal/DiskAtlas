# Lane S progress (X2: system and reach)

Branch `lane-s-system`, worktree `.worktrees/lane-s`. Spec: `design/x2-look-reach-preview.md` §3.

## Asks for lane S (from other lanes)

None yet.

## S1: the leak, the crash, the missing disk (§3.1). Done (3 sessions, 2026-11-18)

### Done

- **Second Lexar (item 10): found and fixed.** Nothing dropped it. `device::list` returns all three disks (disk 0 NM790 `C:`, disk 1 NM790 `X:`, disk 2 ADATA). The sidebar hid any disk whose volumes the host mounts in full (r1's "move out" rule, `Sources::is_host_mounted`). Elevated, disk 1 (`X:` only) matched the rule and left Disks. Disk 0 stayed only because its Windows Recovery partition counted as a data volume. Not elevated, neither disk can be read, so both stayed (W3's screenshot). So the list changed with admin rights. **Julian chose (2026-11-18): Disks always lists every physical disk.** The rule, `is_host_mounted`, `host_covers_disk` and its test are removed; the locked-disk notice counts every disk that needs elevation.
- `tools/memwatch/memwatch.ps1`: samples one process once a second (private bytes, working set, handles, threads, GPU dedicated and shared, system commit %) into a CSV, and prints first, peak and last for each column. `powershell.exe -File tools/memwatch/memwatch.ps1 -ProcId <pid> -Out shots/mem.csv`.

### Findings so far (not yet measured)

- **Quit timeout: cause found.** GPUI 0.2.2 gives all `on_app_quit` futures together `SHUTDOWN_TIMEOUT` = 100 ms (`gpui/src/app.rs:56`, `:713`), then logs `timed out waiting on app_will_quit` and goes on. `Sizes::save_unsaved` (`state/sizes.rs:1278`) serialises every unsaved host size table at quit. After a whole-drive walk (475k items) one table cannot be written in 100 ms, so the save is cut off and the log line appears. Fix for session 2: save each host table in the background when it settles (debounced, after the walk finishes and after later updates), so quit only flushes settings. Also check that `saved_sizes::save` writes to a temp file and renames, so a cut-off write never leaves a torn file. 500 ms per task is not possible without patching GPUI; the 100 ms is GPUI's.
- **Image caches are bounded and free their textures**: thumbnails (512 entries / 48 MB, `cx.drop_image` on evict), Quick Look and the model view drop theirs; the shell and cloud icons are a fixed few. `ChunkCache` is 256 MB. `MetaCache` is capped at 2M records (up to about 0.5–1 GB at the 255-byte text cap: worth a smaller cap in the budget).
- A lead that turned out wrong: raw volumes on the Lexars are not eagerly indexed, because there is no NTFS reader (they show as unsupported). The 475k items came from a host-root index.

### Session 2 (2026-11-18)

- **Quit fixed** (`420dd64`): host size tables save when they settle (`saved_sizes::save_at`: 5 s quiet, at least 60 s apart, at most 5 min after the first unsaved change), and quit no longer saves them, so GPUI's 100 ms quit budget only holds the settings flush. Writes already went through `.tmp` + rename. Measured: Alt+F4 to exit in 1.1 s, no timeout. Test: `saves_wait_for_quiet_within_the_gap_and_the_cap`.
- **Measured** (table in `performance.md` › "Memory (X2 S1, Y12)"). Idle 99 MB (157 MB with folder sizes, from `C:`'s 96.7 MB saved size tree). Searching Home builds an index of **4.77M entries = 361 MB** (79.4 B/entry, on budget), build peak 1.38x, all returned on drop (`index_mem` example). GPU memory flat at 26.5 MB.
- **The "leak" is not a leak**: the 475k in the spec was likely 4.75M. Each searched place's index stays in `Search::indexes` for the whole session at ~80 B/entry, so Home + `C:\` + `X:\` can hold well over 1 GB, plus the size trees. That is what Windows flagged (RADAR_PRE_LEAK watches commit growth). The fix (an index budget with eviction) belongs in `state/search.rs`, which P7 rewrites: written as an ask for P below.
- Driving the app: `WScript.Shell.SendKeys` lost keys (Ctrl+L typed into the list). `tools/screenshot/shot.ps1 key|type -ProcId` works. Driver script: `scratchpad/drive2.ps1` (not kept; it is short: launch, memwatch, `shot.ps1 key ctrl+f`, `type`, waits, Alt+F4).

### Session 3 (2026-11-18)

- **Picture folder measured** (`performance.md` › "Memory"): icon view over 8,792 pictures, 100 pages scrolled, then Quick Look through 40. Private 159 → peak 287 MB, GPU 26.5 → 70.5 MB (106.5 MB peak in Quick Look, back to 70.5 on close). Both plateau at the caps; after leaving the folder 244 MB private (+85 MB over idle, the thumbnail cache). No leak in thumbnails or images: hypothesis 2 is out.
- **Home searched again in the same session: +369 MB**, the same as session 2. Two places side by side were not measured: lane P kept an instance open and the app is one instance per user. They add up by construction (`Search::indexes`, one per place).
- **Caps written** into `performance.md` (a table of every cache and a session budget: under 1.5 GB private, GPU under 150 MB). **`MetaCache::MAX_RECORDS` lowered from 2M to 500k** (about 100 MB instead of up to about 400 MB); a full cache stores no new paths, and an older, bigger file fails to load and starts empty.
- **Hypothesis 4 (the elevated helper, the keyboard hook agent) not pursued**: the measurements explain the report. Commit grows by about 80 bytes per indexed entry for each place searched, and elevated runs can index whole drives. Windows' RADAR_PRE_LEAK watches exactly that growth. If CPM or Seelen UI still crash after P7's index budget is in, reopen it.
- Driving the app: `shot.ps1 type` into the path field stops after a backslash (the field's completion appears to take the keys), so open folders with a command-line argument instead (`disk-atlas.exe "<folder>"`; a running instance takes it over). In PowerShell, `'X:'` and not `"X:\"`: `\"` escapes the quote. Wait for every other lane's `disk-atlas.exe` to exit first (one instance per user).

### Asks for lane P (from S1)

- **P7: an index memory budget.** `Search::indexes` keeps every built index for the session at ~80 B/entry (Home alone: 4.77M entries, 361 MB). Add a budget (suggest 768 MB of `Index::heap_bytes` across ready indexes), evicting the least recently searched index that is not the current source's; an evicted host index goes back to `Absent` and rebuilds on the next search (or loads, once P7 persists host indexes). Drop `LastSearch` with the evicted index. Record the cap in `performance.md` › "Memory".

### Hand-check for Julian

- After P7's index budget is on `dev`: an elevated session that searches Home, `C:\` and `X:\`, with CPM and Seelen UI open. Neither should crash, and Task Manager should show Disk Atlas under about 1.5 GB.
- Quit after a long session (a whole drive measured): the window closes at once and the log has no `timed out waiting on app_will_quit`.

- Sidebar › Disks lists both Lexar NM790s and the ADATA, elevated and not, each Lexar with its letter in the detail column.

## S2 ◆: new windows, no console, WIC decode (§3.2). Done (1 session, 2026-11-18; `dev` fast-forwarded)

### Done

- **`shell::decode_image(ImageSource::{Path, Bytes}, max_edge) -> Option<RgbaImage>`** (`platform/shell.rs`, opus-engineer, `unsafe` reviewed and accepted): WIC frame 0, `MAX_DECODE_INPUT` 256 MB checked before WIC sees anything, Fant scaler to `max_edge` (clamped 1..=16384), converter size rechecked, checked buffer arithmetic. Bytes through `SHCreateMemStream`. Feature `Win32_Graphics_Imaging` added. Tests: PNG from bytes and path, 3000x1000 → 300x100, garbage/empty/missing → None.
- **No console (Y10)**: `crates/app/build.rs` sets `cfg(disk_atlas_console)` when built with `DISK_ATLAS_CONSOLE=1`; otherwise debug builds are GUI-subsystem too. `platform/console.rs`: any `-`-prefixed argument (`--pick`, `--portal`, `--agent`, `--help`, unknown flags) calls `attach_parent()`, which attaches to the parent console only when stdout or stderr is not already valid, and points only the invalid ones at `CONOUT$` (redirects keep working). `unsafe` reviewed and accepted.
- **Ctrl+N (Y9)** (sonnet-builder, reviewed): `open_main_window(cx, folder)` in `main.rs` makes every main window (cascade 24 px, same size). `aux_window` tracks `mains` by activation; aux windows close and the app quits only when the last main closes; macOS keeps running and `on_reopen` opens one (not compiled here). `app::Shared` global holds `Sources` and `Transfers` for all windows; `SourcesEvent::Selected` moves only the active window. Properties' env follows the active main window. Quit-while-copying prompts only for the last window. `Request::NewWindow { path }` on the wire as `+[path]`; `disk-atlas --new-window [path]` sends it. Command `new_window`, `secondary-n`, in the command bar menu.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (lib 1162, app 966) all pass. Live: Ctrl+N gave 2 windows in one process; closing both ended it (`shots/s2-new-window.png`). No new screen, so no light/dark pair.

### Left / deviations

- **Search and Sizes stay per window** (lead's call, in "Changes during build"): they hold the window's query and listing, so two windows searching the same place build two indexes (~80 B/entry each). The split belongs with P7's rewrite of `state/search.rs`: ask below.
- Properties windows keep the env they were opened with; its "go to place" activates the active main, which may differ after switching windows. Minor.
- `wants_console` matches any `-` argument, broader than `single_instance::is_flag` (`--`): a path starting with `-` would attach a console. Harmless.

### Asks for lane P (from S2)

- **P2**: WIC fallback is ready: `crate::platform::shell::decode_image(ImageSource::Bytes(&bytes) | ImageSource::Path(path), max_edge)`, blocking, background executor only. Add `Kind::Shell` in `preview/pictures.rs` for HEIC, AVIF, JXL and RAW without an embedded preview.
- **P7**: with the index budget, move the index store out of `Search` into one app-wide store shared by every main window (`app::Shared` is where windows get shared entities). Each window keeps its own query, filters and generation. Same for `Sizes`' host trees if cheap.

### Asks for lane L (from S2)

- **L5**: "Open in new window" can be shown now: dispatch `workspace::NewWindow`, or call `open_main_window(cx, Some(folder))` in `main.rs` for a folder.

### Hand-check for Julian (S2)

- Ctrl+N: the new window sits 24 px down-right and shows the same folder; opening an image in one window leaves the other where it is; closing one window while a copy runs does not ask, closing the last one does.
- From a terminal: `disk-atlas.exe --new-window C:\Windows` opens a second window in the running app; `disk-atlas.exe --pick ...` prints to that terminal; a plain launch from Explorer shows no console, debug build included.
- A HEIC or AVIF photo once P2 wires the fallback (needs the HEIF/AV1 extensions from the Store).

## S3 ◆: removable media and optical drives (§3.3). Done (2 sessions, 2026-11-18)

### Done (session 1, `4f2c151`, engine only)

- `io::device`: `DeviceInfo` gains `bus: Bus` (Usb, Sd, Mmc, Sata, Nvme, Scsi, Other; Atapi → Sata), `optical`, `media_present`. `list()` also walks `\\.\CdRom0..31` after the physical disks; an empty optical drive is listed (size 0, sector 2048, `media_present = false`, from `IOCTL_STORAGE_CHECK_VERIFY2`). Live: the two NM790s are `Nvme`, the ADATA `Usb` + removable.
- `device::eject(path)` and `device::load_media(path)` (non-Windows: `Unsupported`). Windows eject: lock each volume on the device (5 × 200 ms), dismount, then `IOCTL_STORAGE_MEDIA_REMOVAL(0)` + `IOCTL_STORAGE_EJECT_MEDIA` for removable media and optical, or `CM_Request_Device_EjectW` on the disk devnode's parent (then the node) for fixed USB disks. Refusal is `Error::InUse { holders }`, names from Restart Manager (capped at 8); empty holders means "in use by another program".
- `unsafe` (opus-engineer, `windows.rs`): CM_Get_Parent, CM_Request_Device_EjectW, interface list size/list, CM_Get_Device_Interface_PropertyW, CM_Locate_DevNodeW, RmStartSession/RegisterResources/GetList/EndSession (guard). **Reviewed and accepted** with one fix by the lead: our own volume handles are closed before the CM eject (PnP removal is vetoed by any open handle). The volume handle opened read/write is used only for the lock and dismount; nothing is written through it.
- windows-sys features added in `crates/lib/Cargo.toml`: `Win32_Devices_DeviceAndDriverInstallation`, `Win32_Devices_Properties`, `Win32_System_RestartManager`.
- Checks: clippy `-D warnings` clean, `cargo test -p disk-atlas-lib device` 30/30. Eject, RM and CM have never run against real hardware (no optical drive here; the ADATA was not ejected).

### Done (session 2, 2026-11-18, app side; sonnet-builder ×2, lead reviewed)

- **2a `65556c1`**: `Disk { bus, optical, media_present }` from `DeviceInfo` (images: `Found::plain`, `Bus::Other`). Hot-plug by a 2 s poll in `Sources` (`device::list` + `native::host_roots`), skipped while the first scan or the last poll runs; `diff_devices` on `(path, size, media_present)`, only changed devices are rescanned (sizes come from `DeviceInfo`, so an unreadable disk does not rescan every tick). New `SourcesEvent::Removed(ids)`; `Listing` shows a designed **Disconnected** state ("Go to Home") and empty optical drives show **No disc** (`Availability::NoDisc`, device not opened). New disk rows fade in (`Entrance`, `motion::STANDARD`); removal is not animated. `remove_disk` now also drops snapshot sources of the removed volumes (they leaked).
- **2b**: Eject on Disks rows (button faint until hover or current, menu item, command `eject` Ctrl+Shift+E) for removable, optical, USB/SD/MMC disks. Native prompt "Eject <label>?" (skipped for an empty optical drive). The disk is removed from `Sources` first (rule 1; `Removed` reaches Search and Sizes), then `device::eject` on the background executor; failure puts it back and the footer says who holds it (`eject_error_text`). The poll ignores an ejected path for 10 s unless its media state changes. Close tray for empty optical drives.
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (lib 1165, app 982 after rebase on L7) pass; `dev` fast-forwarded. Shots: `shots/s3-sidebar-light.png` (Disks rows). The dark shot `s3-sidebar-dark.png` shows lane P's test folder (lane P had instances running; may be their window): retake. Hover button, prompt, notices, Disconnected and No disc not seen live.

### Left / deviations

- Windows notifications (`CM_Register_Notification`) not built: the poll is the first cut the spec allows. Linux UDisks2 eject/PowerOff and macOS `diskutil eject` not built (engine returns `Unsupported` there).
- `ChunkCache` has no drop-by-source API: an ejected disk's cached chunks stay until evicted (bytes, no handles).
- No Eject on drive-letter rows or on volume rows; only disk rows. Notices go to the footer, not a toast.
- Optical data discs: `fs/probe` checks `CD001`/`NSR02|03` at fixed byte offsets, so a 2048-byte-sector disc should probe; unverified, as is UDF 2.60 and the `.iso` probe. Audio CD tracks not built.
- "Close tray" uses `Icon::Drive` (no tray glyph).

### Asks for lane L (from S3)

- **L3**: `Disk::bus` (`Bus::{Usb, Sd, Mmc, Sata, Nvme, Scsi, Other}`), `optical`, `media_present` are on `dev` for the disk icons.

### Was "Left for session 2"

- Hot-plug: Windows `CM_Register_Notification` or `WM_DEVICECHANGE` (or poll `device::list` every 2 s as the first cut, like Linux `/sys/block` and macOS `/Volumes`); Linux UDisks2 over `zbus`. The sidebar adds and removes rows with the slide/fade motion; an open disk that goes away shows "Disconnected".
- Eject in the app: hover button on the Disks row and its menu item, confirmation, an app-open disk closed first (rule 1), the `InUse` holders in the message. Close tray for optical. Linux UDisks2 `Unmount` + `PowerOff`, macOS `diskutil eject`.
- Optical in the sidebar: "No disc", disc label and format; data discs through `fs/iso9660`/`fs/udf` (*verify* UDF 2.60), `.iso` probe *verify*, audio CD tracks read-only.
- Bus facts on `Source` for L3's icons (`state/sources.rs` copies `removable` today: add `bus`, `optical`, `media_present`).
- Checkpoint ◆: fmt, clippy, `cargo test --workspace`, light and dark screenshots, rebase, fast-forward `dev`.

### Hand-check for Julian (S3, once the app side lands)

- Eject the ADATA (USB) from the sidebar with Explorer showing a folder on it: the message names `explorer.exe`; close it and Eject succeeds and the row slides out.
- An SD card or USB stick: plug in, the row appears within 2 s; Eject.
- A DVD drive if any: empty shows "No disc", Close tray works, a data disc opens.

## Asks for lane S (from P5, 2026-11-18): review `unsafe` before `dev` gets lane P's P5
**Review `crates/app/src/platform/preview_handler.rs` line by line** (`opus-engineer` built it; every `unsafe` block carries a `// SAFETY:` comment). Branch `lane-p-preview`, worktree `.worktrees/lane-p`. P5's `dev` fast-forward is **pending** on this review; record "accepted" or the fixes here, and commit fixes on `lane-p-preview` (lane P is parked after P5 until its next session; if it is not, write the fixes as an ask back).
- What it does: preview handler (`IPreviewHandler`) of a host file, created **out of process only** (`CLSCTX_LOCAL_SERVER`), on its own STA thread with a message loop, parented (`SetWindow`) to an owned popup made by `html_pane::imp::create_popup` (GPUI hides child windows). `IInitializeWithFile` then `IInitializeWithStream` then `IInitializeWithItem`.
- Things to look at hardest: (1) the abandon logic: a handler that hangs inside a COM call cannot see Quit; `Shared` (`in_call`, `counted`, `exited`) and the process-wide `STUCK` counter (spawn refused at 3); (2) every COM call is bracketed by `shared.enter()` and followed by `is_abandoned()`; (3) drop order in `Session::drop` (Unload, release the handler, destroy the popup, then `CoUninitialize`); (4) `AssocQueryStringW` buffer handling in `handler_clsid`; (5) a poisoned lock is read through.
- Checked live on this machine (Office click-to-run installed; Word and Excel handlers are `LocalServer32` = WINWORD.EXE / EXCEL.EXE): the handler shows in Quick Look for .docx and .xlsx, follows moves and resizes, hides with the tab, 0 popups after Esc, rapid Up/Down keeps one popup and no crash. Not tested: a handler that really hangs (the 5 s path is by construction), in-process-only handlers (fail cleanly: "Failed" and the built-in view shows), keyboard focus inside the handler (not wired: no `TranslateAccelerator`).
- Also `unsafe` from earlier: P3's job object uses `win32job`, no `unsafe` of ours.
- **Done: accepted with two fixes** (`ba18c96` on `dev`: post-abandon calls count as stuck, no timer re-arm with id 0); details in `lane-p.md`.

## S4: archive engine (§3.4). Done (3 sessions, 2026-11-19)

### Done (session 1, `756a5c1`, opus-engineer, lead reviewed the caps one by one: accepted)

- `crates/lib/src/archive/`: `ArchiveFs::open(Arc<dyn BlockSource>, name_hint, ArchiveOptions) -> Result<Arc<ArchiveFs>>` implements `FileSystem` (read-only, `scan` walks the in-memory tree). `detect(head, name_hint) -> Option<ArchiveFormat>` (`#[non_exhaustive]`: Zip, Tar, TarGz/Bz2/Xz/Zst, Gz, Bz2, Xz, Zst). Files: `mod.rs`, `index.rs` (tree, names), `stream.rs` (`SourceReader`, codecs, `Guard`), `cache.rs`, `zip.rs`, `tar.rs`, `single.rs`, `tests.rs`, `fuzz_seeds.rs`.
- Zip: zip64, deflate, deflate64, bzip2, lzma, xz, zstd, AES and ZipCrypto (`ArchiveOptions::password` callback; `Error::PasswordRequired` new, wrong password reuses `Error::WrongPassword`, whose text still says "volume"). Stored zip entries and plain-tar entries are ranges of the source; compressed entries ≤ 4 MiB decompress to memory, larger ones (and every compressed-tar or single-file entry) go through `ExtractionCache`.
- Caps (`Limits`, each documented): 1M entries, 256 path components, 1024-byte names (both errors for the whole archive), bomb stop at > 1 GiB output and > 1000:1 (zip input = declared compressed size, which the zip crate bounds; tar/single input = bytes consumed), a zip entry may not pass its declared size, declared total ≤ max(1 GiB, 1000 × archive length), xz dictionary ≤ 256 MiB (`lzma-rust2` mem limit), zstd window at the crate's default limit (128 MiB). Names: per component through `sanitize` with `HostRules::Windows` everywhere, `Uniquer` for duplicates, lookup case-insensitive; `..`/`.`/empty dropped; symlinks listed with target, never followed; GNU sparse, devices, fifos are `NodeKind::Other` and do not open.
- `ExtractionCache::new(dir, cap)` (default `DEFAULT_CACHE_BYTES` 2 GiB): clears its own `atlas-archive-*` files at creation, temp + rename, LRU, never evicts an open file, an entry larger than the cap is an error. Progress callback `Fn(done, Option<total>) -> bool` every 256 KiB; `false` gives the new `Error::Cancelled`.
- New deps (workspace, commented): `tar` 0.4 (MIT/Apache), `flate2` 1.1 with `zlib-rs` (MIT/Apache), `zstd` 0.14 (MIT, C via `cc`, the same one zip's zstd uses), `lzma-rust2` 0.25 (Apache-2.0, already in the lock through zip). `zip` features extended.
- Fuzz targets `archive_zip`, `archive_tar` (tar target also covers `.tar.gz`); seeds via the ignored `write_fuzz_seeds`. `fuzz/` type-checks on stable. Not run (Windows).
- Checks: `cargo test -p disk-atlas-lib archive` 15 pass, clippy `-D warnings` clean.

### Done (session 2, 2026-11-19, opus-engineer ×2, lead reviewed)

- **7z reader** (`f264a77`, `sevenz.rs`): `ArchiveFormat::SevenZ` (magic `37 7A BC AF 27 1C`). New dep `sevenz-rust2` 0.25 (Apache-2.0; features aes256, ppmd, bzip2, deflate, compress; adds only ppmd-rust, cbc, block-padding to the lock). Caps, reviewed: our own start-header check before the crate parses (all-zero header refused, so the crate's 1 MiB tail scan never runs; next header inside the file, checked add); **new `Limits::max_header_bytes` = 16 MiB** (the lead lowered it from 64: the crate's `try_vec(num_files, Default)` commits ~100 B per header byte, bounded only by header length, so this is the only guard; 16 MiB holds ~250k real entries, worst hostile spike ~1.6 GB transient, freed on the error); decoder memory through `BlockDecoder::new_with_memory_limit(xz_memory_kib)` (LZMA, LZMA2, PPMd checked by the crate before allocating; crate audit with line numbers in `sevenz.rs`'s module doc). A solid folder decodes from its start, skipped entries counted by one cumulative `Guard` (`Guard::resume`, `produced`). CRC checked; encrypted header asks the password at list time; wrong password → `WrongPassword`. Symlink targets not read (listed with no target). Fuzz target `archive_7z` + 3 seeds; type-checks on stable, not run.
- **Writer** (`9b4a5aa`, `write.rs`): `archive::create(WriteFormat::{Zip, SevenZ, TarGz, TarZst}, &[PathBuf], dest, &CreateOptions { level 0..=9, password, progress, max_entries }) -> CreateResult { path, files, bytes }` (level and password in the options struct, not positional: lead's call). Walk first (sorted, links skipped, `dest` never stored, root clashes " (2)", entry cap before any file exists). Levels: 0 = stored/Copy/gzip 0/zstd 1; 1..9 = deflate, LZMA2 preset, gzip, zstd 1,3,5,7,9,12,15,17,19. AES-256 for zip (names visible) and 7z (header encrypted too); password with tar is `Unsupported`. 7z non-solid (reader memory stays one dictionary). Temp `.<name>.<pid>-<n>.partial` (`create_new`), sync, then `hard_link` to the first free of "name", "name (2).tar.gz", … (cannot replace); FAT/exFAT falls back to check + `rename` (small race). Cancel or error removes the temp. Lead fix: the extension split compares ASCII on a char boundary (no panic on non-ASCII names).
- Checks: `cargo test -p disk-atlas-lib archive` 23 pass, clippy `-D warnings` clean, fmt.
- Not tested: the rename fallback, links skipped, zip files over 4 GiB; the 7z writer checks cancel only between reads, not inside the encoder.

### Done (session 3, 2026-11-19, `9c5f54e`, opus-engineer, lead reviewed)

- **RAR 4/5 read-only (Y5)** through libarchive **3.8.11**, vendored in `vendor/libarchive/` (sha256, kept/removed files and the two CMake patches in `vendor/libarchive/DISK_ATLAS.md`; 4.7 MB, no C source changed). `libarchive_src` failed freshness (last release 2023-01); `zmanager-libarchive-sys` needs vcpkg + OpenSSL. New crate `crates/libarchive-sys` (`disk-atlas-libarchive-sys`): `build.rs` through the `cmake` crate (new build-dep, MIT/Apache), static `archive_static`, every external library off (zlib, bzip2, lzma, zstd, lz4, OpenSSL, CNG, xml, iconv, ACL, xattr, pcre), `POSIX_REGEX_LIB=NONE`, Release flags, CRT from `+crt-static`; hand-written FFI. **Building now needs CMake** (Linux/macOS untested); `disk-atlas-lib` feature `rar` (default on) can be turned off, then RAR opens as `Unsupported`.
- `archive/rar.rs`: `ArchiveFormat::Rar` (RAR4 and RAR5 magic). Listing walks headers with one handle; an entry is a fresh handle skipped to its index, streamed into `ExtractionCache` under `Guard`. Same name caps as 7z. Encrypted entries or headers → `Unsupported` (libarchive cannot decrypt RAR). Running declared-size cap during listing.
- **`unsafe` reviewed line by line, accepted**: callback state `Box::into_raw`, freed after `archive_read_free`; callbacks behind `catch_unwind`, null state checked; `*out` points into the state's buffer, live until the next callback; strings copied at once; FFI types checked against the vendored headers (`la_ssize_t` = isize, `__LA_MODE_T` u16 on Windows, `time_t` i64 on MSVC).
- **Memory audit** (table in `rar.rs`'s module doc, file:line): RAR4 PPMd ≤ 256 MiB, window ≤ 4 MiB; RAR5 window refused above 64 MiB (RAR7 big dictionaries error), ≤ 128 MiB with filter buffer; headers ≤ 2 MiB. Bounded inside libarchive only (no pre-check possible); ~260 MiB per open handle worst case.
- Tests (6, fixtures decoded from libarchive's BSD test files, origin in `fixtures/rar/README.txt`): RAR4 list/read with symlink and empty folder, RAR5 stored and compressed, RAR5 solid out of order, encrypted entry and encrypted headers, every prefix plus ~97 flipped bytes per fixture without panic, declared-size cap. Fuzz target `archive_rar` + 4 seeds (type-checks, not run). Release build linked (CRT matches).
- Checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (lib 1206, app 1017 after rebase on P5–P8) pass; `dev` fast-forwarded. Engine only: no screenshots.

### Left / deviations (S4)

- **RAR4 solid archives do not open**: libarchive 3.8.11 has no RAR4 solid support ("RAR solid archive support unavailable", rar.c 1432) and fails the whole listing with `Unsupported`. RAR5 solid works. Fixing it means a RAR4 solid decoder upstream; not ours.
- **RAR5 solid listing decodes everything** (libarchive's skip decodes, rar5.c 4526), bounded by the declared-size cap but with no cancel or progress. S5 lists on the background executor anyway.
- Multi-volume RAR: only the first volume; a split last entry fails the listing (not traced further).
- libarchive error text goes out as `Error::Io(InvalidData, "RAR: …")` because `CorruptKind::Other` only takes `&'static str`. Fine for the app's message; an owned-text corruption kind is a later cleanup.
- Hardlink entries (RAR5 redir) untested; RAR4 non-Unicode names rely on libarchive's default charset (Windows falls back to `pathname_w`).
- `Limits::xz_memory_kib` is documented as covering PPMd; it does not cover RAR's (libarchive's own 256 MiB cap).

### Notes for S5

- Without `ArchiveOptions::cache` the engine makes a private cache in the system temp folder per pid (never cleared after a crash). The app must always pass one in its cache folder with `archive.cache_gb`.
- `ArchiveFs` is not registered in `fs/probe`; S5 opens archives explicitly by `detect`.
- Panics inside the `zip` and `tar` crates are not caught; fuzzing on Linux should cover them.
- Compress uses `archive::create` and replaces `ops/zip_up.rs`; show `CreateResult::path` (it may be "name (2).zip"). Run it on the background executor with the progress callback wired to `state/transfers.rs`.
- RAR: each entry read opens a fresh libarchive handle and skips to it, so a solid RAR5 has the same O(n²) cost as solid 7z; RAR4 solid shows `Unsupported` (say so plainly in the UI). Encrypted RAR has no password sheet: it is `Unsupported`, not `PasswordRequired`.
- Opening entries one by one in a solid 7z folder decodes from the folder start each time (O(n²) over the folder). Fine for opening a few files; Extract of a whole solid archive should walk each folder once (a later engine API), or accept it for S5's first cut.

## S5 ◆: archives in the app (§3.5). Done (3 sessions, 2026-11-19)

Split into parts: **a** open as folder, breadcrumb, Quick Look, password (done); **b** Extract here / to "<name>/" / to…, Compress to <name>.zip and the Compress… sheet replacing `ops/zip_up.rs`, progress through `state/transfers.rs`, toast with "Show"; **c** drag out of an archive, drop onto an archive row → "Add to a new archive…", then the ◆ checkpoint (light + dark shots, full checks, rebase, ff `dev`).

### Done (part a, `4d83677`, sonnet-builder, lead reviewed: accepted)

- An archive is a hidden source: `SourceKind::Archive { path }`, `SourceGroup::Archives` (never in the sidebar). `Sources::open_archive(path, outer, navigation)` opens on the background executor (request counter drops stale results), reuses an open one, caps at `MAX_OPEN_ARCHIVES` = 8 (evicts the oldest not shown in any window; `track_navigation` holds weak `Navigation`s). One app-wide `ExtractionCache` in `cache_sibling("archives")`, size from new setting `archive.cache_gb` (2, clamp 1..=64, read at first use: a change applies after restart).
- `Location::outer` = the host folder holding the archive: breadcrumb shows host crumbs, the archive with `Glyph::Archive`, then inner folders; Up from the archive root returns with the cursor on the archive; path field shows `<host>\<archive>\<inner>`. `Listing::activate` opens host rows named like archives (`state/archives.rs::is_archive_name`); Enter does too.
- Password: `components/archive_password.rs` `PasswordStrip` above the footer (like the fork strip), masked; wrong password says "Wrong password. Try again."; the password lives in the source's `PasswordFn`. Failures go to the footer (`open_failure_text`; RAR `Unsupported` says so plainly).
- Quick Look: `preview/archive.rs` lists the top level as text (folders first, sizes, cap 2000); encrypted → "Encrypted archive".
- Checks: check, clippy `-D warnings` (app), `cargo test -p disk-atlas archive` 4 pass. Live in dark: `shots/s5a-archive-dark.png`.

### Left for parts b/c (from a)

- **No loading state** between double-click and arrival (navigation waits for the open). Add an "Opening <name>…" footer note or a listing loading state in part b.
- **The password strip does not animate in** (neither does the fork strip): add an entrance from `theme::motion` in part b (design rule).
- An entry read that needs a password later (zip with plaintext directory, encrypted entries) is not prompted; check what the error says.
- No search, storage bar or space map inside an archive; typing an archive path into the path field does not work; crumb context menu off inside an archive; archives inside archives and on non-host sources keep old behaviour; rename/move of an open archive file not tracked. If the cache folder cannot be made, the engine falls back to its private temp cache.
- Copy-out from an archive was checked by reading only (transfers take the non-host `copy_out` path): verify live in part c.

### Done (part b, session 2, 2026-11-19, sonnet-builder, lead reviewed: accepted)

- Extract here (smart: one top-level folder is copied as is, anything else goes into a new unique "<stem>" folder), Extract to "<stem>/", Extract to… (folder prompt, same smart rule) on host archive rows (menu; command bar "Extract here" when only archives are selected). One job per archive; an encrypted one asks through the password strip (now a queue in `Sources::password_asks`) and continues. `Sources::extract_archive` reuses an open archive source or opens one without registering it.
- `state/transfers.rs`: `Work { Copy, Extract, Compress }` in the one queue; wording per kind ("Extract stopped", "Compressing X of Y", "Created x.zip"); `TransfersEvent::Finished` → toast "Extracted <name>" / "Created <name>" with "Show" in the window that asked; windows showing the folder refresh.
- Compress: "Compress to “<name>.zip”" (zip, level 6) and "Compress…" (`components/compress_sheet.rs`: name, format chips zip/7z/tar.gz/tar.zst, level Store/Fast/Normal/Best = 0/1/6/9, masked password for zip/7z only; `motion::Entrance`). `state/compress.rs` sanitises the typed name (no separators, no reserved chars, ending once). `ops/zip_up.rs` deleted.
- Part a leftovers: footer "Opening <name>…" while an archive opens; the password strip and fork strip animate in.
- Checks: check, clippy `-D warnings` (app), `cargo test -p disk-atlas -- archive transfers menus compress` 48 pass, fmt. Live (dark): `shots/s5b-menu-dark.png`, the row menu with the two Compress items. **Not yet seen live**: Extract items, the sheet, the toast, cancel mid-compress (the path field did not take typed keys from `shot.ps1`; navigate by clicking next time).

### Left for part c (from b)

- Live check first: open a folder with a zip by clicking (Desktop/Downloads in the sidebar), right-click the zip → three Extract items, Extract here result and toast "Show"; Compress… sheet in dark and light (motion, chips, password row hides for tar forms, Tab/Enter/Esc); cancel a compress from the footer leaves no partial file. Use a small test folder, never a big one like `.cache`.
- Extract items use `Icon::CopyTo` (no extract glyph); add an `extract` SVG if the set has room.
- "Opening <name>…" shows in every window's footer (it is per `Sources`), and extract opens show nothing until their job starts.
- "Show" after a folder change rides `pending_select`, which can miss if the old listing notifies while Ready: check live.
- Typed reserved device names (CON, NUL) in the Compress name are not refused by `compress::file_name`; check whether the writer's unique-name path catches them.

### Done (part c, session 3, 2026-11-19, lead inline; ◆ checkpoint)

- **Live checks of part b** (dark, small test folder in the scratchpad): Extract here on a one-folder zip copies the folder as is ("src (2)" beside an existing "src"), on a loose zip wraps into "loose/"; toast and footer "Show"; Compress… sheet (chips, password row hides for tar forms, Enter submits); progress in the footer, Cancel mid-7z leaves no `.partial`. **Two bugs found and fixed** (`2557f54`): the toast's "Show" cleared the selection it had just made (the press fell through the pill to the list's empty area: the pill now `occlude()`s); a mouse click on a format or level chip took the keyboard, so typing and Enter did nothing (focus goes back to the name). Typed device names ("CON", "nul.tar.gz", "COM1") become "_CON.zip" (`compress::file_name`, test).
- **Drag out** (`cf3bedf`): rows of an archive, disk or image drag a `dnd::DragEntries` (a `transfers::Selection`); host folder rows, the host folder background, crumbs and sidebar rows (`accept_drops`, through `DropRequests::push_entries`) take it and queue a copy-out job. Inside an archive the host crumbs are the in-window targets. Live: `src` from a zip onto the "scratchpad" crumb: "Copied 4 items to scratchpad."
- **Drop onto an archive row** → the Compress sheet titled "Add to a new archive" (`compress_sheet::ADD_TITLE`), named after the archive (`compress::archive_stem`, ".tar.gz" as one ending, test), writing beside it; the writer's free-name rule gives "loose (2).zip". The archive itself is never touched (hash checked live). Files from other programs (`ExternalPaths`) too.
- **Zip times were an hour off** (UTC+1 here): MS-DOS times are the creator's clock; `ArchiveFs::info().local_times` is now true for zip (test). Tar, 7z and RAR (libarchive converts) stay UTC.
- `tools/screenshot/shot.ps1 drag -X -Y -ToX -ToY` (README row). `shot.ps1 type` sends Unicode input, which the app's text fields do not take; `key` per letter works.
- Checkpoint: fmt, clippy `-D warnings` (workspace), `cargo test --workspace`; shots `shots/s5c-add-dark.png`, `s5c-add-light.png`, `s5c-toast-dark.png`, `s5c-toast-light.png`.

### Left / deviations (S5)

- Drag out reaches only this window: GPUI 0.2.2 has no outgoing OS drag (to Explorer or another Disk Atlas window). Copy and "Copy to this computer" remain the way out.
- **Extraction ignores `local_times`** for every format (classic HFS and FAT too, older than S5): extracted zip files get mtimes shifted by the UTC offset. Needs a local-to-UTC conversion in `extract::file_times`.
- PowerShell's `Compress-Archive` writes no folder entries, so folders in such zips show no date (engine behaviour, fine).
- The temp `.<name>.<pid>-<n>.partial` shows in the folder while a compress runs (dot files are not hidden on Windows). Could set the hidden attribute.
- From part b, still open: Extract items use `Icon::CopyTo`; "Opening <name>…" shows in every window's footer; extract opens show nothing until their job starts. From part a: no search, storage bar or space map inside an archive; typed archive paths; archives inside archives.

## S6: Android phones and cameras (§3.6). Done (4 sessions, 2026-11-19)

Parts: **a** WPD engine + GVfs discovery (done); **b** devices in the app: Disks rows with `phone`/`camera` glyphs, storages as volumes, `WpdFs` as a source, listing first page as it arrives (budget-trace it), copy-out through the existing copy UI, Linux GVfs rows as host folders; **c** writes through WPD (copy to device, New folder, Delete always asks, no undo), then checks.

### Done (part a, `4539f69`, opus-engineer, lead reviewed: `unsafe` accepted with one fix)

- `crates/app/src/platform/wpd.rs` (cfg windows): `list_devices() -> Result<Vec<WpdDevice { id, name, manufacturer, kind: WpdKind::{Phone, Camera, Other}, storages: Vec<WpdStorage { object_id, name, capacity, free }> }>>` (own `wpd-list` thread, 90 s wait, opens each device for type and storages; a device that fails to open is listed as Other with no storages). `open_storage(device_id, storage_object_id, label, Arc<ExtractionCache>) -> Result<Arc<WpdFs>>`; `WpdFs: FileSystem`, read-only (opened `GENERIC_READ`).
- Threading: one `wpd-device` MTA thread per opened storage owns every interface; requests over a channel, 30 s timeout per reply (transfers send `Progress`, which resets it); timeout or device-gone marks the fs dead (every later call errors at once). Last handle dropped → enumerators, `Close`, interfaces, `CoUninitialize`; never joined, so a hung device cannot block a caller.
- `read_dir` lazy: one round trip per ≤ 64 objects, per-object `GetValues` (no bulk API yet). Names through `sanitize(HostRules::Windows)` + `NameSet::unique`, empty → "Unnamed". Caps: 100k children per folder (the next one is `Corrupt LimitExceeded`, entries already given stay), 500k interned nodes per storage, 32 open enumerators, 64 storages, 64 devices, 64-folder listing cache. Lead fix: a folder ends only on `S_FALSE` or an empty chunk (short chunks mid-folder happen).
- `open`: streams `WPD_RESOURCE_DEFAULT` into `cache.dir()/atlas-wpd-<pid>-<n>.bin` (≤ 1 MiB reads, cut at declared size + 1 MiB, short read is an error, refused above the cache cap), deleted when the source drops; a second open of the same object shares it.
- `crates/app/src/platform/gvfs.rs`: `gvfs_devices()` (Linux: `$XDG_RUNTIME_DIR/gvfs`, `mtp:` → Phone, `gphoto2:` → Camera, name from `host=` percent-decoded) and the pure `parse_entry`.
- `windows` features: `Win32_Devices_PortableDevices`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`. Tests: 8 (`platform::wpd`, `platform::gvfs`), clippy clean. **Never run against a device** (none here: `list_devices()` = []).

### Left / notes for part b

- The WPD spool files are outside `ExtractionCache`'s accounting (`get_or_extract`/`register` are `pub(crate)` in the lib): not counted in `used_bytes`, not swept after a crash (`ExtractionCache::new` sweeps only `atlas-archive-*`). Part b: make the lib API public and switch `WpdFs::open` to it, or sweep `atlas-wpd-*` at start.
- `WpdFs::metadata` builds `Metadata` from a `NativeFs` template (one stat per call) because `Metadata` is `#[non_exhaustive]` with no constructor: add `Metadata::new` in the lib.
- Dates treated as UTC (`local_times` false); check against a real phone. Locked phones show zero storages until unlocked: the row should say "Unlock the phone".
- `platform/mod.rs` has `#[allow(dead_code)]` on `wpd` and `gvfs` until part b wires them.

### Done (part b, session 2, 2026-11-19, `fe3c961`, sonnet-builder, lead reviewed: accepted with one fix)

- `Disk.portable: Option<Portable { kind: PortableKind::{Phone, Camera, Other}, device_id }>`; a WPD device is a `Disks` disk (`path` = PnP id, `Bus::Other`, size = sum of capacities, no Eject). Each storage is a `SourceKind::Portable { disk, storage }` source, format "PTP" (camera) or "MTP", fs = `WpdFs`; a storage that fails to open is `Failed` with the reason. A locked phone (no storages) gets a `whole` source with new `Availability::DeviceLocked`: the explorer shows "Unlock <name>" and what to do (`state_message`).
- Discovery: a WPD poll of its own every 5 s (`wpd_polling`, first run once the first scan is done), all on the background executor (`wpd_poll`: list, diff, open storages). `wpd::list_devices(reuse)` copies devices already described with storages instead of reopening them (lead change, no new `unsafe`), so a quiet poll is one `GetDevices`; a locked one is reopened each poll. Pure `diff_portable` (removed / added / storages changed → `Replaced`). **Lead fix**: the 2 s disk poll built its `known` list from every `Disks` disk, so it would have removed each phone every tick; it now skips portable disks.
- `shared_cache()` makes the one `ExtractionCache` for archives and phones, sweeping `atlas-wpd-*` crash leftovers when first made (`sweep_spool`). Sidebar `disk_glyph`: `Icon::Phone` / `Icon::Camera` / `Icon::DiskExternal`. Writes and drops are already gated on `SourceKind::Host`, so portable sources are read-only; copy-out goes through the existing non-host path. Not indexed for search (search covers `Volume` and `Host` only), so no size walk over MTP. Listing already shows each `read_dir` batch as it arrives, and `listed folder` (debug) logs `first_page_ms` and `done_ms` for every folder: that is the budget trace.
- Checks: fmt, clippy `-D warnings` (app), `cargo test -p disk-atlas -- wpd sources portable spool` 37 pass (new: `portable_diff_finds_plugs_unplugs_and_unlocks`, `spool_sweep_removes_only_matching_files`). The app ran 14 s through the first WPD poll with no device and did not crash. No screenshot: nothing new is visible without a device.

### Left for part c

- Writes through WPD (copy to device, New folder, Delete always asks, no undo): spec §3.6. Needs `opus-engineer` for the COM side (`IPortableDeviceContent::CreateObjectWithPropertiesAndData`, `Delete`) and the lead's `unsafe` review. Opening for writing is allowed only once that writer passes its checks (rule 1).
- Linux GVfs is not wired (`gvfs_devices()` exists, `allow(dead_code)` stays). It needs a host-folder source under a portable `Disk`, and that cannot be compiled here.
- Unchecked: a phone unplugged while a copy from it runs; whether `Replaced` listeners handle an old `WholeDisk` source being replaced by `Portable` ones (locked → unlocked); storages open one after another in one poll, so a slow phone delays other new devices. Free space on storage rows is not shown (`Source` has no free-space field). `WpdDevice::manufacturer` is unused (`allow(dead_code)`, kept for Properties).
- From part a, still open: `Metadata::new` in the lib (WpdFs stats a `NativeFs` template); dates treated as UTC, check on a real phone.

### Done (part c1, session 3, 2026-11-19, `2947eeb`, opus-engineer, lead reviewed: `unsafe` accepted, no fixes)

- Engine side of the writes, all in `platform/wpd.rs` (no new features or deps). `WpdStorage::access: StorageAccess::{ReadWrite, ReadOnly, ReadOnlyWithDeletion, Unknown}` from `WPD_STORAGE_ACCESS_CAPABILITY` (Unknown counts as ReadWrite: many phones omit it). `WpdFs::{writable, can_delete}`.
- **A write connection opens only on the first write command** (`writer_ctx`, GENERIC_READ|WRITE, kept for the worker's life, retried if it failed); reads keep the read-only one (rule 1).
- `WpdFs::create_folder(dir, name) -> Result<NodeId>` (refuses an existing name), `copy_in(dir, &[PathBuf], &dyn Fn(CopyInProgress) -> bool) -> Result<CopyInReport { names, files, folders, bytes, skipped_links, skipped_names }>` (host walk planned before any write: depth 256, 100k per folder, 500k total; links, reparse points (OneDrive placeholders too) and special files skipped; top-level clashes get "name (2)", never overwrite; cancel reverts the current upload, items already copied stay), `delete(&[NodeId])` (root refused; `WITH_RECURSION`, falling back to depth-first `NO_RECURSION` on E_INVALIDARG / ERROR_NOT_SUPPORTED, capped). Uploads: generic-file content type, optimal chunk clamped 64 KiB..1 MiB, `Progress(bytes)` resets the 30 s timeout, a file that shrinks or grows against its size reverts. Names to the device: `check_device_name` (no `/\:*?"<>|`, control chars, `.`/`..`, > 255 UTF-16 units). Caches invalidated after each write.
- Review notes: `PROPVARIANT` drop is `PropVariantClear` (windows 0.61 `extensions/.../StructuredStorage.rs:32`), so `lpwstr_variant`'s CoTaskMemAlloc block is freed once; every `take_pwstr` frees; per-item delete results read `scode` only for VT_ERROR, bounded by the ids asked.
- Tests: 5 new (`device_names_are_checked`, `free_names_count_up_before_the_extension`, `storage_access_mapping`, `host_walk_is_planned_and_bounded`, `removed_nodes_are_not_found_and_caches_forget_them`); `cargo test -p disk-atlas wpd` 10 pass, clippy `-D warnings` clean. New API carries `allow(dead_code)` until c2. **Never run against a device.**
- Risks: a recursive delete or a `Commit` of a big file is one COM call under the 30 s timeout (a slow phone could be marked dead). Media content types not used; if a camera refuses generic files, map by extension.

### Done (part c2, session 4, 2026-11-19, `3530f02`, sonnet-builder, lead reviewed: accepted, no fixes)

- `state/portable.rs`: `PortableWriter` (wraps `Arc<WpdFs>` on Windows, an uninhabited type elsewhere, so no `cfg` spreads), held on `SourceKind::Portable { writer }`; pure `free_name`, `delete_prompt`, `read_only_notice`. `SourceFacts` gains `portable`, `portable_write`, `portable_delete`; the menus offer a portable source only New folder, Paste and Delete, greyed with the reason when the storage refuses.
- **New folder** (Ctrl+Shift+N, menu): "New folder" or the first free "New folder (N)" against the shown rows, `create_folder` through `run_op` (background), then refresh and select. No name-in-place (rename on a device is not built).
- **Delete** (Delete, Shift+Delete, menu): a native prompt every time, "Delete “x” from <storage>?" / "Delete n items from <storage>?" + "This cannot be undone."; no bin, no undo step.
- **Copy to the device**: Paste of copied host files (Cut refused with a footer line), drop of host rows (`DragPaths`) or Explorer files (`ExternalPaths`) on the background or a writable folder row → `Work::CopyIn` in the one transfers queue (progress, Cancel keeps finished files, skipped links/names in the summary, toast "Copied N items to <storage>", the shown device folder refreshes). Portable → portable drags not accepted.
- Host paths fall through to the portable handlers only when the listing has no host folder, so host behaviour is unchanged.
- Checks: fmt, clippy `-D warnings` (workspace), `cargo test --workspace` (lib 1206, app 1042) pass. Tests: `a_new_folder_takes_the_first_free_name`, `the_delete_question_names_the_item_or_counts_and_the_storage`, `a_phone_menu_offers_only_its_three_actions_and_greys_what_the_storage_refuses`. **No screenshots: nothing new shows without a device.** Never run against a device.

### Left / deviations (S6)

- The command bar's Delete, Paste and New buttons stay host-gated on a phone (keys and menus work).
- Rename on a device, move/cut onto a device, portable → portable copies: not built.
- `has_name` sees only loaded rows of the listing; `create_folder` refuses an existing name anyway (footer error).
- The footer bar is indeterminate until `copy_in` has planned the host walk and sent its total.
- Linux GVfs not wired (`gvfs_devices()` exists; cannot compile here). From earlier parts: `Metadata::new` in the lib, dates as UTC unchecked, a big `Commit` or recursive delete is one COM call under the 30 s timeout.

## S7 ◆: iPhone and iPad over `idevice` (§3.7). Done (3 sessions, 2026-11-19; `dev` fast-forwarded)

Parts: **a** engine (done); **b** devices in the app: Disks rows (phone glyph), two volumes per device ("Media" over AFC, "Apps" with one folder per File Sharing app), states on the row (`ServiceMissing` → `service_hint()`, Trust/Locked/NotPaired), a poll like WPD's, copy-out through the existing path; **c** writes (upload into AFC folders and app Documents, New folder, Delete always asks) through a `PortableWriter` that wraps `IosFs` as it wraps `WpdFs`, then the ◆ checkpoint.

### Done (part a, session 1, 2026-11-19, `4692b1e`, opus-engineer, lead reviewed: accepted with one fix)

- `crates/app/src/platform/ios.rs` (all platforms, no `unsafe`, `allow(dead_code)` in `platform/mod.rs` until part b). New deps: `idevice` 0.1.68 (MIT; default-features off; `ring`, `usbmuxd`, `afc`, `pair`, `house_arrest`, `installation_proxy`, which pulls `async_zip` and `futures`), `tokio` 1 (MIT; `rt`, `net`, `time` only, used only inside ios.rs workers), `plist` 1.10 (MIT/Apache).
- `list_devices(&mut IosNames) -> Result<Vec<IosDevice { udid, name, model, state: IosState::{Ready, TrustRequired, Locked, NotPaired}, capacity, free }>, IosError::{ServiceMissing, Device}>`: Lumen's `unique_phones` (USB is preferred over Wi-Fi), lockdown `com.apple.disk_usage`, then AFC device info. Timeouts: usbmuxd connect 3 s, each lockdown step 5 s, the whole call 20 s. Max 64 devices; the name cache holds Ready devices only. `service_hint()` gives the text to show per platform.
- `list_file_sharing_apps(udid)`: installation_proxy, user apps with `UIFileSharingEnabled`, display name, sorted, cap 1000.
- `IosFs: FileSystem`, read-only (AFC `RdOnly` only), from `open_media` (AFC "/") or `open_apps` (a virtual root of app folders, each with a lazy house_arrest `vend_documents` at "/Documents", 16 connections at most, the least recently used closed). There is one worker thread per fs with its own current-thread runtime. A reply that takes more than 30 s, or a fatal error (socket, no connection, device gone, usbmuxd, timeout), marks the fs dead; a missing file does not. Device info is read with `get_file_info_raw` and a tolerant parser (`parse_info`). Names go through `sanitize` and `NameSet`. Caps: 100k children, 500k nodes, 64 cached listings, 32 open listings, depth 256, raw path 4096 and raw name 1024 bytes. Spool files are `atlas-ios-*` in the shared cache (the sweep covers them on every platform).
- **Lead fix**: when a file is fetched, the AFC handle is now closed on every way out, including errors and cancel (before, it stayed open on the device). A short read in the middle of a file of known size now carries on instead of ending the copy ("ended early").
- Checks: clippy `-D warnings` (app) clean, fmt, `cargo test -p disk-atlas ios` 13 pass (wpd 10, the sweep test 1). The live test `missing_usbmuxd_is_a_distinct_answer_and_quick` checks that `list_devices` answers `ServiceMissing` in under 5 s here, where no Apple service is installed. **Never run against a device.**

### Left / notes for part b

- State mapping: no pair record shows `NotPaired`. A pair record plus `InvalidHostID`/`PairingDialogResponsePending` shows `TrustRequired`. **Any other lockdown failure shows `Locked`**, timeouts included. A phone never asked to pair reads `NotPaired`, and the engine does not start pairing. Part b: the row for `NotPaired` should say "Unlock the iPhone and tap Trust" too; consider starting pairing (`idevice` `pair` feature) only after an explicit click.
- idevice's AFC packet reader allocates whatever `entire_len` the device sends, and `list_dir` returns a whole folder's names at once. The library bounds neither, and we cap only after it returns. A paired USB device is the one sending them; written down here, not fixed.
- On a timeout the whole `list_devices` result is dropped, partial results included. Cached names and free space are not refreshed until the device is replugged.
- Not audited by the lead: the listing `step` and `open`'s spool sharing are ported from wpd.rs; I read the worker, request, fetch and parse paths.

### Done (part b, session 2, 2026-11-19, sonnet-builder, lead reviewed: accepted with three fixes)

- `state/sources.rs`: an iOS poll on every platform (its own 5 s loop, first run after the first scan, `ios_poll` on the background executor, `IosNames` moved in and back). Pure `diff_ios` keys on `(udid, state)`: unplug → `Removed`, a state change (locked → ready) → `Replaced`. One `Disks` disk per device, `path = "ios:<udid>"`, `PortableKind::Phone` (phone glyph). A Ready device gets "Media" (`open_media`) and "Apps" (`open_apps`) as `SourceKind::Portable { storage: "media" | "apps", writer: None }`, format "AFC" (read-only until part c). A device that is not Ready gets one `whole` source with new `Availability::DeviceWaiting { title, detail }` from pure `ios_wait_text` ("Unlock <name>" / "Trust this computer on <name>"). `add_portable` now takes a `PortableDisk` (path, format, waiting state), so WPD is unchanged.
- **Lead fixes**: (1) usbmuxd going away after devices were listed now removes their rows (they would have gone dead). (2) The WPD-twin removal emitted no `Changed`/notify. (3) **The WPD twin was never matched on a real iPhone**: Windows lists the WPD interface (`USB\VID_05AC&PID_12A8&MI_00\7&64E2E35&1&0000`), and the UDID serial is only on the parent composite device. `wpd_twin` keeps the serial match and adds: one Apple (`vid_05ac`) WPD device + one Ready iPhone = the same phone. The iOS apply checks every WPD disk each poll, so a twin added earlier goes within 5 s. Two iPhones on USB at once: both WPD rows stay (finding the parent needs cfgmgr32 `CM_Get_Parent`, new `unsafe`; not done).
- ServiceMissing: logged once (`info`, with `service_hint()`), no row. Spec says the row says what to install; without usbmuxd we cannot know an iPhone is there. Left for part c: show the hint under an Apple WPD device when the service is missing.
- **Run against Julian's real iPhone (iPhone 12, iOS, USB + Wi-Fi)**: "Julian's iPhone" 119.2 GB, phone glyph, Media lists DCIM, Downloads, Books, Recordings, etc. (21 items, first page 30 ms); Apps lists 14 File Sharing apps; VLC's Documents opens through house_arrest (4 ms). The WPD "Apple iPhone" row is gone. Shots: `shots/s7b-sidebar-dark.png`, `s7b-apps-dark.png`, `s7b-vlc-dark.png`.
- Checks: fmt, clippy `-D warnings` (app) clean, `cargo test -p disk-atlas -- ios portable wpd sources` 61 pass (new: `ios_diff_finds_plugs_unplugs_and_unlocks`, `ios_wait_text_says_what_to_do`, `same_iphone_matches_the_serial_in_a_pnp_id`, `an_apple_wpd_interface_is_the_one_ready_iphone`). Workspace tests not run (checkpoint is part c).

### Done (part c, session 3, 2026-11-19, `a3683df`, opus-engineer for the engine, lead inline for the app; ◆ checkpoint)

- **Engine** (`platform/ios.rs`, no `unsafe`): `IosFs::{writable, can_delete, create_folder, copy_in, delete}` with `WpdFs`'s signatures. WPD's host-side planning (`check_device_name`, `free_name`, `plan_sources`, `CopyInProgress`/`CopyInReport`, `limit_error`) moved to the new `platform/upload.rs` (all platforms) and is shared. **AFC has no O_EXCL and `WrOnly` truncates**: every `MakeDir` and `Put` asks `get_file_info_raw` first and refuses an existing path (`Fail::Exists`); top-level clashes get "name (2)" from the listing. Upload in 1 MiB chunks, each a `Reply::Progress(bytes)` that resets the 30 s wait; cancel or any non-fatal error closes the handle and removes the partial file; host mtime set afterwards (best effort). Delete is `remove`/`remove_all` per node, 300 s on the device (310 s wait); refuses the root, the Apps root, app folders and each app's `/Documents`; forgets removed subtrees, clears every listing after a failure. Writing into the Apps root says "Choose an app's folder first". Lead review: accepted; **one fix**: `delete` held the listing lock while taking the node table (un-nested).
- **App**: `PortableWriter` is now `Backend::{Wpd (Windows), Ios}` on every platform (the uninhabited non-Windows form is gone); `PortableWriter::ios(fs)` is set on the Media and Apps volumes, so New folder, Paste/drop (`Work::CopyIn`) and Delete (always asks) from S6 apply to iPhones. `Sources::disk_hint`: an Apple WPD device (`vid_05ac`) while usbmuxd is missing gets a faint second line under its heading, "Photos only. Install Apple Devices from the Microsoft Store, or iTunes." (tooltip with the full text). `allow(dead_code)` removed from `ios` and `upload` (kept on `list_file_sharing_apps` only).
- Checkpoint: fmt, clippy `-D warnings` (workspace), `cargo test --workspace` (lib 1206, app 1062) pass. Live with Julian's iPhone (read-only on purpose; no writes to his phone without him): Media lists, a file row's menu offers Delete (`shots/s7c-menu-dark.png`), `s7c-sidebar-dark.png`. **No light pair**: no new surface shows here (the hint needs the service missing), and the settings file is not live-reloaded (Settings › Appearance would be the way).

### Left / deviations (S7)

- **Writes never run against a device.** First hand-check below.
- New folder and Paste are offered at the Apps root and fail there with the footer error (no per-folder writability in `SourceFacts`). Command bar New/Paste/Delete stay host-gated (as S6).
- The exists check races with another AFC client; names in the listing are display names (sanitised), so a raw device name that sanitised differently is caught by the device check as an error instead of a free name.
- From part b: the waiting text, unplug while listing, a big video copy-out not seen; two iPhones on USB keep both WPD rows; idevice's AFC packet length unbounded inside the library.

## S8 ◆: labels, ratings and comments sync (§3.8). Done (4 sessions, 2026-11-19)

Parts: **a** engine (done); **b** app: Properties shows label, rating (0–5 stars) and comment editable (L5's `MetaProvider`, `state/meta.rs:46`) plus "This kind of file cannot store these" on `Unsupported`; write-through on the background executor after the user sets a value (toast on failure; record `WriteOutcome::Written.mtime`); read-back and `resolve` on Properties and Quick Look open; label ↔ tag through `tags_for`/`colour_from_tags`, other tags as a read-only list; macOS note that Finder may keep comments in `.DS_Store` (never written); **c** the throttled background pass over the shown folder (≤ 50 files/s, idle, cached by (path, mtime)), Mac disks' Finder tags from HFS+ xattrs read-only (`mac::xattr::read_attributes`), then the ◆ checkpoint.

### Done (part a, session 1, 2026-11-19, `703779f`, opus-engineer, lead reviewed `unsafe`: accepted, no fixes)

- `platform/file_meta.rs`: `ExternalMeta { tags: Vec<ExternalTag { name, colour }>, rating: Option<u8>, comment }`, `read(path) -> Option<ExternalMeta>`, `write(path, &meta) -> io::Result<WriteOutcome::{Written { mtime }, Unsupported}>` (blocking, background only; `write` replaces: empty values clear). Windows: property store `GPS_READWRITE`, local `PROPERTYKEY`s for Keywords/Rating/Comment (no new features), `IsPropertyWritable` on any of the three refusing → `Unsupported` (all or nothing: a handler that takes Rating but not Keywords counts as unsupported), folders `Unsupported`, access-denied/not-found/sharing-violation → `Err`. Unix over the **new dep `xattr` 1.x** (MIT/Apache, cfg(unix) only; gpui's vendored 0.2.3 fails freshness). Pure mappings tested: rating buckets (1,25,50,75,99), Baloo ×2, xdg tag split/join, Finder tags/comment via the new lib `bplist::encode_string(s)`. Caps: comment 2048 bytes, 64 tags × 255 bytes, 64 KiB xattr.
- `state/labels.rs`: `Entry { colour, rating, comment, changed_at }`, file `DATLABELS 2` (path last, comment escaped; v1 loads), `entry`, `set_rating`, `set_comment`, `resolve -> Resolution::{TakeFile, KeepOurs { write }, Same}` (missing file mtime → ours wins), `tags_for`, `colour_from_tags`. `#![allow(dead_code)]` on both files until part b.
- `unsafe` (Windows half only): `ComGuard` (uninit only after S_OK/S_FALSE), `SHGetPropertyStoreFromParsingName`, `take_pwstr` (bounded scan, `CoTaskMemFree` once), `GetValue`/`PropVariantTo*`/`GetStringElem` (≤ 64), `string_variant` (`CoTaskMemAlloc`, null checked, owned by PROPVARIANT whose Drop clears), `InitPropVariantFromStringVector`, `SetValue`/`Commit`. Lead read each: accepted. **The lead did not review `labels.rs`' parser or `resolve` line by line** (budget): do it at the start of part b.
- Checks: `cargo test -p disk-atlas -- file_meta labels` 23 pass, `-p disk-atlas-lib bplist` 8 pass, clippy `-D warnings` (app + lib) clean, fmt. Live: a `.txt` and a folder give `Unsupported` on Windows. **Not run**: a write through an accepting handler (JPEG), the Unix half (type-checked only in a scratch crate for linux-gnu and darwin; errno numbers hard-coded in `classify_errno`).

### Done (session 2, 2026-11-19, `375740a`, lead inline): review of part a's `labels.rs`

- Parser read line by line: accepted (lines capped by `MAX_ENTRIES`, path ≤ 4096, comment ≤ 2×cap before unescape then cut, `moved` slices on a prefix boundary even when lower-casing changes byte length, `render` skips line breaks). One fix: `changed_at` ahead of the clock is cut to now on load (else ours wins forever).
- **`resolve` had three bugs, fixed**: (1) a renamed label ("Urgent") was written as its tag but `colour_named` knew only default names, so the read-back saw no colour and, our write having made the mtime newer, `TakeFile` cleared the label: `colour_named` now matches the custom names first (search's `label:` gets them too). (2) A blank file won when newer: Windows reads a `.txt` as an empty meta, and save-by-replace drops xattrs, so editing a labelled file cleared its label. **A file carrying none of the three never wins** (recorded in the spec's "Changes during build"). (3) macOS compared a rating Finder cannot hold: `FILES_CARRY_RATING`.
- New: `labels::take_file(path, &meta, mtime)` (applies a `TakeFile`, keeps our rating where files carry none, stamps with the file's mtime) and `labels::stamp(path, mtime)` (after a write-through, so our own write never counts as a newer change). Test `take_file_and_stamp`, blank-file cases in `conflict_rule`; `cargo test -p disk-atlas -- labels file_meta` 24 pass.

### Plan for part b (built, see below)

- **Not a `MetaProvider`**: providers return read-only `Fact` rows. Build an editable "Labels" section directly in `views/properties.rs` (623 lines; sections through `render_section`, keyboard stops `Stop`), only for host files (`PropertiesTarget` with a path on this computer), titled from the reserved `labels` key (`SectionId::title`).
- Rows: **Label**: seven dots in `labels::MENU_ORDER` plus clear (reuse the colour tokens the row dots use); **Rating**: five stars, click sets, click on the set star clears, Left/Right/0–5 keys; **Comment**: single-line field through `state/rename.rs` `RenameEdit` + `components/rename_text.rs` (as `compress_sheet.rs` does), Enter commits, Esc reverts, cap `MAX_COMMENT`; **Other tags**: read-only list of file tags that are not label names; **Unsupported** line "This kind of file cannot store these. Disk Atlas keeps them for you." when the last read or write said so; macOS adds "Finder may also keep comments in .DS_Store; Disk Atlas never writes it."
- Open: on the background executor `file_meta::read(path)` + mtime → `labels::resolve` → `TakeFile` → `labels::take_file` + `save` + `touch`; `KeepOurs { write: true }` → write-through. Drop results for a window that moved on (generation).
- Set: update the store (`labels::set` / `set_rating` / `set_comment`), `touch`, then background: `file_meta::write(path, &ExternalMeta { tags: tags_for(colour, &file_tags), rating, comment })`. `Written { mtime }` → `labels::stamp` + `save`; `Unsupported` → show the line, no toast; `Err` → toast "Could not save the label to <name>: <error>" (the app's value stays). Also do the write-through from `explorer.rs::label_selection` (menu labels) for each path.
- Quick Look open: the same read + resolve (no UI there beyond what the row already shows).
- Motion from `theme::motion` for the section and the star hover; tokens only. Tests: a pure helper for the star keys and for "tags that are not label names". Check: `cargo check -p disk-atlas`, `cargo test -p disk-atlas -- labels properties`, dark shot of Properties on a JPEG (Windows takes Keywords/Rating/Comment there) and on a `.txt` (unsupported line).

### Done (part b, session 3, 2026-11-19, sonnet-builder, lead reviewed: accepted with three fixes)

- New `state/label_sync.rs`: `refresh(path)` (read + mtime → `resolve` → `take_file`/write-through), `write_through(path)` (keeps the file's non-label tags, `stamp` on `Written`), pure `other_tags`, `star_key`, `star_click` (tests `other_tags_leave_out_label_names`, `star_keys_step_set_and_clear`).
- Properties: editable "Labels, rating and comment" section (`LABELS_SECTION` = `Provided("labels")`) after Image details for one host file: no-label + 7 dots (`label_colour`, ring on the set one, name tooltip), five stars (★ text glyph, `QUICK` cross-fade, click/Left/Right/0–5), comment field (`RenameEdit` + `rename_text`, Enter commits, Esc reverts, `MAX_COMMENT`), other tags read-only, the unsupported line (+ macOS `.DS_Store` line), the error inline (the window has no toast). Section fades in (`STANDARD`, reduced form). Refresh on open (generation-gated); `label_selection` writes through every selected host path (one toast for failures); Quick Look refreshes a host file when the panel is open.
- **Lead fixes**: (1) `Sheet::relist` (runs when an item's metadata arrives) rebuilt the list from `sections_for` and **dropped every `Provided` section**: the Labels section vanished, and so would lane P's media/document sections on host files. It now keeps provided sections after Image (test `relisting_keeps_provided_sections_after_the_picture_details`). (2) The Properties write-through is detached (not in the window's tasks, so closing the window cannot cancel it) and applies its result only if the window still shows that file. (3) **Space is not typed in GPUI 0.2.2 on Windows through `key_char`** (`parse_immutable` maps VK_SPACE to "space" with no `key_char`; the char goes only to an `EntityInputHandler`): the comment field types it explicitly.
- Live (dark, Windows, scratchpad JPEG and .txt): red label + 3 stars + comment "Oktrip now" reach the JPEG (Shell reads Keywords=Red, Rating=50, Comment), survive a relaunch; the `.txt` shows "This kind of file cannot store these…". Shots `shots/s8b-props-dark.png`, `s8b-props-set-dark.png`, `s8b-comment-typing-dark.png`, `s8b-txt-unsupported-dark.png`.
- Checks: fmt, clippy `-D warnings` (app), `cargo test -p disk-atlas -- labels label_sync properties relisting` 51 pass.

### Left for part c (and notes from b)

- Part c as planned: the throttled background pass over the shown folder (≤ 50 files/s, idle, cached by (path, mtime)), Mac disks' Finder tags read-only from HFS+ xattrs, then the ◆ checkpoint (fmt, clippy workspace, `cargo test --workspace`, **light** shots of the Labels section, rebase, ff `dev`).
- **Space in other text fields (finding, not fixed)**: the list's rename (`explorer.rs::key_down`), the Compress sheet's name, Settings' and the log console's fields take text only from `key_char`, so on Windows Space may type nothing there too. Check live with a real keyboard; if confirmed, one shared helper (`key == "space"` → " ") fixes all (an ask for lane L, or do it in part c).
- Windows writing Rating/Comment adds EXIF tags the Image section shows raw ("Tag 0x9C9C 79, 0, 107…" is XPComment as UTF-16 bytes): lane P's image facts should decode or hide XP* tags. Ask for P.
- Typed but uncommitted comment text stays shown after focus leaves (no commit on blur). Properties' Modified row does not refresh after a write. "Unsupported" is learned only from a write (`read` gives `None` for both). Star is a text glyph, not an SVG.

### Done (part c, session 4, 2026-11-19, `9cac264`, lead inline; ◆ checkpoint)

- `state/label_pass.rs`, started from `Explorer::start_label_pass` once per folder when the listing is `Ready` (not in results); leaving the folder drops the task. **Host**: chunks of 10 rows on the background executor, then a timer of 20 ms per file actually read (≤ 50/s); at most 20k rows; Windows skips folders. Each file: stat → `Seen` (path, mtime; 200k, starts over when full) → `label_sync::take_if_newer` (read + `resolve`; only `TakeFile` acts, **never writes**) → save the store when something was taken, `labels::touch` + notify. **Mac disks** (any non-host fs; others answer `read_xattr` with `None`): `_kMDItemUserTags` of each row's node in chunks of 256 → colour (Finder index first, then label name) in `Explorer::mac_labels` by node; rows and tiles use it when there is no host folder. Read-only, not stored.
- New HFS+ seed volume `tags` in `fuzz_seeds.rs` (four tagged items, a comment, a garbage tag value), also the live test image (`write_fuzz_seeds` → `hfsplus_mount/tags`, open with `DISK_ATLAS_OPEN_IMAGE`).
- Tests: `seen_is_keyed_by_path_and_mtime_and_bounded`, `finder_tags_give_the_label_colour`, `hostile_tag_values_are_no_label`.
- Live: JPEGs tagged by Windows (WPF `BitmapMetadata`: Keywords Green/Purple/Holiday, rating, comment) show green and purple dots after the pass, "Holiday" only stays unlabelled; Properties shows green, 4 stars, "set by Windows", other tag Holiday. The `tags` image: orange folder, red, blue (index beats the name "Work"), "Green" by name, garbage and plain none. Shots: `shots/s8c-host-dark.png`, `s8c-host-light.png`, `s8c-mac-dark.png`, `s8c-mac-light.png`, `s8c-props-light.png` (Labels section in light).
- Checkpoint: fmt, clippy `-D warnings` (workspace), `cargo test --workspace` (lib 1207, app 1083) pass.

### Left / deviations (S8)

- The pass reads a folder once per visit; a file another program tags while the folder is shown updates on the next visit (or on Properties/Quick Look open). Search results get no pass.
- Mac disk Finder comments are shown in Properties (existing xattrs section) but not in a Labels section; Mac disk labels are not searchable with `label:` (the store holds host paths only).
- From part b, still open: Space in other text fields (rename, Compress name, Settings, log console) may type nothing on Windows: check with a real keyboard; lane P should decode or hide XP* EXIF tags (the shot shows "Tag 0x9C9C 115, 0, 101…" for XPComment and "Tag 0x4746 4" for the rating); no commit on blur; Modified row not refreshed after a write.

### Asks for lane P (from S8)

- Image details: decode the Windows XP* EXIF tags (0x9C9B title, 0x9C9C comment, 0x9C9D author, 0x9C9E keywords, 0x9C9F subject; UTF-16LE bytes) and the rating tags 0x4746/0x4749, or hide them: they now show raw on every JPEG labelled through Windows.

### Hand-check for Julian (S8 part c)

- Tag a JPEG in Explorer (Details tab: Tags "Red", 3 stars) while Disk Atlas is closed, then open its folder: within a second or two the row gets a red dot; Properties shows 3 stars.
- A Mac disk or image with Finder-tagged files: the rows show the tag colours.

### Hand-check for Julian (S8 part b)

- Properties of a JPEG: pick a label, 3 stars, type a comment with spaces, Enter. Explorer's Details tab shows the tag, 3 stars and the comment. Properties of a `.txt`: pick a label; the line says the file cannot store it, and the list row still shows the label.
- Set a rating in Explorer on a labelled JPEG, then open Disk Atlas' Properties on it: the new rating shows (file newer wins).

### Hand-check for Julian (S7 part c)

- On the iPhone: Media › Downloads, New folder (Ctrl+Shift+N) makes "New folder"; drag a host folder of a few files onto it: footer progress, toast "Copied N items to Media"; the files show with their host dates. Cancel a big file mid-way: no half file on the phone. Delete the folder: "Delete “New folder” from Media? This cannot be undone.", then it is gone (check in the Files app too).
- Apps › VLC (or any File Sharing app): drop a video into it; VLC shows it. Delete it from there. New folder on the Apps list itself says "Choose an app's folder first".
- With Apple Devices uninstalled or its service stopped: the WPD "Apple iPhone" row shows "Photos only. Install Apple Devices…".

### Hand-check for Julian (S7 part b)

- With the Apple Devices app installed: plug in the iPhone, unlocked. One row "<name>" with a phone glyph (no second "Apple iPhone" row); Media shows DCIM and Downloads; a photo opens in Quick Look and copies to the Desktop; Apps lists the File Sharing apps and each opens its Documents.
- Lock the phone, unplug it, then plug it back in while it is locked: the row says "Unlock <name>". Unlock it and the Media and Apps rows appear within about 5 s.

### Hand-check for Julian (S6, once part b lands)

- A locked phone shows "Unlock <name>"; unlocking (File transfer) swaps in its storages within about 5 s. Unplug: the row goes and an open listing shows Disconnected.

- An Android phone over USB (file transfer mode, unlocked): it shows under Disks with a phone glyph, its storage opens, DCIM lists, a photo opens in Quick Look and copies to the Desktop. A camera in PTP mode the same way.
- Writes on the phone: New folder in Download makes "New folder"; drag a host folder with a few files onto it, the footer shows progress, Cancel mid-way keeps finished files and leaves no half file; Delete asks "… This cannot be undone." and the folder goes. A camera card that says read-only greys those menu items.

### Hand-check for Julian (S5 part a)

- Double-click a zip in Downloads: it opens as a folder, the breadcrumb shows the archive glyph, Back and Up leave it. A password 7z asks once and opens.
- Right-click a zip: Extract here, then "Show" in the toast selects the result. Compress… a folder as 7z with a password, then open it (asks once).
- Inside a zip, drag a file onto the Desktop row in the sidebar: it is copied there. Drag a file from Explorer onto a zip row: "Add to a new archive" opens; the old zip is unchanged.
- File times inside a zip match what Explorer's zip view shows.

### Hand-check for Julian (S4, once S5 shows archives)

- A RAR5 and a non-solid RAR4 file from the wild (with folders and non-ASCII names) list and open; a solid RAR4 says plainly that it is not supported.
- A fresh clone builds on a machine with CMake installed; without CMake, `cargo build` fails in `disk-atlas-libarchive-sys` with CMake's message.
