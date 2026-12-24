# The test pipe

A debug-only command pipe that lets a script drive the running app without the mouse, the keyboard
or the focus (WMUX-PLAN section 7, option A). GPUI draws its own pixels, so there is no DOM to
automate; this is the door the app opens for that.

It exists only in a build made with `--features test-driver`, and only in a debug build: the same
feature in a release build does not compile (`compile_error!` in `platform/test_pipe.rs`).

```
cargo build -p disk-atlas --features test-driver --bin disk-atlas
```

Code: `crates/app/src/platform/test_pipe.rs` (the pipe, the protocol checks, the capture) and
`crates/app/src/app/test_driver.rs` (what a request does to the window, and the state JSON).
Client: `tools/test-pipe/pipe.ps1`.

## Running it safely

- `DISK_ATLAS_TEST_CLOAK=1`: the instance stays off the screen and out of the focus (next section).
- Give the instance its own name: `DISK_ATLAS_INSTANCE=<tag>`. Without it a launch is handed to a
  running Disk Atlas (the single instance), and the pipe is `disk-atlas-test`; with it the pipe is
  `disk-atlas-test-<tag>`.
- `DISK_ATLAS_TEST_ROOT=<folder>`: `open` and `select` then only reach paths below that folder
  (checked again after links are resolved). Set it to the scratch folder. The app then starts
  in it instead of Home, and scans only what lies below it (drives and volumes are not indexed or measured and the index
  service is not asked; a search in a folder walks that folder; the storage page's Temp and
  Recycle Bin squares stay empty). `DISK_ATLAS_TEST_INDEX_DRIVES=1` indexes the drives all the
  same, for what only shows while one is being indexed.
- Point `APPDATA` and `LOCALAPPDATA` at scratch folders: a dev run writes the real settings.
- Run it against a scratch folder or image only, never the library or a device.
- `DISK_ATLAS_TEST_ALLOW_WRITES=1` lets commands that write run (`move_to_trash`, `duplicate`,
  `new_folder`, `new_text_file`, `rename`, `undo`, `redo`, `cut`, `paste`, `paste_into`, and the
  requests `name_edit` and `answer`). Without it they are refused. With it, one also needs
  `DISK_ATLAS_TEST_ROOT` and a folder below the root shown, not search results: `go_up` can leave
  the root. So nothing is written inside an opened image or archive. The app still asks where it
  asks a person.
- With a root set the instance keeps a clipboard of its own, so `copy`, `cut`, `paste` and
  `paste_into` never read or write the system clipboard. Without a root they are refused.
- A menu item that writes, and `paste_into`, are refused while a selected row is a link.

## Protocol

One JSON object per line in, one JSON line out, in order. The connection stays open until the
client leaves. At most 4 connections and 64 KiB a line; a longer line gets one error and the
connection closes. Every reply has `id` (echoed when it is a short string or a number), `ok`, and
`error` when `ok` is false.

| Request | Does |
|---|---|
| `{"cmd":"ping"}` | `{"pong":true,"windows":n}`, with or without a window |
| `{"cmd":"open","path":"C:\\x"}` | shows the folder (or the folder of a file); returns at once, wait on `state` |
| `{"cmd":"open_image","path":"C:\\x\\disk.img"}` | opens a disk image (a file, or a sparse bundle folder) as a source, read only like the menu item; wait on `state` (`crumbs` names the place) |
| `{"cmd":"select","name":"a.txt"}` | selects the row of that name in the folder shown |
| `{"cmd":"select","path":"C:\\x\\a.txt"}` | goes to the folder and selects the item |
| `{"cmd":"menu","name":"a.txt"}` | opens that row's context menu (the folder's without `name`); the reply and `state.menu` list its items |
| `{"cmd":"menu_pick","label":"Duplicate","submenu":"More"}` | chooses an item of the open menu; refused for a greyed item, and for one that starts another program, opens a native dialog, writes the system clipboard or takes a disk away |
| `{"cmd":"enter","name":"files.zip"}` | goes into a folder or an archive, as a double click does; a file is refused |
| `{"cmd":"password","text":"..."}` | types into the question in `state.prompt` (a volume's or an archive's) and sends it; `"recovery":true` uses the recovery key |
| `{"cmd":"name_edit","text":"new.txt"}` | gives the rename that is open (`command` `rename`) this name, as Enter does |
| `{"cmd":"answer","button":"Cancel"}` | presses that button of the app's own dialog (`state.dialog`); `"tick":"source"`, `"destination"` or `"both"` ticks the conflict chooser first |
| `{"cmd":"settings","section":"storage"}` | opens Settings, on that section (`storage` is the storage page) |
| `{"cmd":"command","id_of":"select_all"}` | runs a command of Settings > Keys (`state/keybinds.rs`), as if its key were pressed in the view shown; an error when that view does not take it |
| `{"cmd":"search","text":"note"}` | types into the search box and searches; `""` leaves the search |
| `{"cmd":"state"}` | the UI state (below) |
| `{"cmd":"shot","name":"after-search"}` | a PNG of the window at `<temp>\disk-atlas-test<-tag>\shots\<name>.png`, path in the reply |
| `{"cmd":"shot","name":"prefs","window":"settings"}` | the same of another window: `settings`, `properties`, `quick_look`, `log_console`, `transfers`, `permissions` |

| `{"cmd":"key","keys":"secondary-a h i"}` | keystrokes (GPUI's names, space separated) typed in the main window, or in `window`; `handled` says which were taken. Ctrl+C, X and V use the person's clipboard: save and restore it |
| `{"cmd":"mouse","action":"down","x":10,"y":20}` | the left button (`down`, `move` while held, `up`) at a point in logical pixels; two presses in quick succession are a double click; `window` as above |
| `{"cmd":"dpi","percent":150}` | draws the window at that scaling, as on a monitor set to it (Windows); 100 to 300; `window` as above |

`key`, `mouse` and `dpi` reach whatever the app would: they are not limited by
`DISK_ATLAS_TEST_ROOT` or `DISK_ATLAS_TEST_ALLOW_WRITES`, so Enter or a click can write. Use them
only on scratch folders and a scratch profile.

Commands never available: `delete_permanently`, `eject`, `open_item`, `open_in_app`,
`open_terminal`, `show_in_folder`, `open_image`, `open_image_folder`, `copy_to_computer` (they
start another program, take a disk away or open a native dialog). Nothing on the pipe quits the
app. A menu item nobody has judged yet is refused: the list is `menu_class` in
`app/test_driver.rs`.

Two main windows: `command` `new_window` opens a second one, `state.main_windows` lists their
ids, and any request that goes to a window takes `"main":<id>`. Without it the active window is
meant, which in a cloaked instance is not one to rely on once there are two.

`state` holds: `folder` (host folders), `crumbs` (any place, an image included), `load` (`idle`, `loading`, `ready`, `failed`, `unavailable`), `rows`,
`cursor`, `selected_count`, `selected` (up to 50: `position`, `name`, `kind`, `size`),
`in_results`, `result_terms`, `search` (`active`, `text`, `metadata_progress`, `notice`),
`details_open`, `quick_look_open`, `palette_open`, `view` (`list`, `icons`, `columns`,
`space_map`, `disk`, `recycle_bin`), `other_windows` (the names `shot` takes), `window` (`active`,
`width`, `height`, `scale`), `main`, `main_windows`, `busy` (a copy, move or extract is running),
`prompt` (`kind` `volume` or `archive`, `name`, `format`, `wrong`, `trying`, `write`, `failure`),
`menu` (items with `label`, `enabled`, `reason`, `checked`; a submenu has `items`), `name_edit`
(`name`, `text`), `notice` (the account of the last operation), `dialog` (`message`, `detail`,
`buttons`, `chooser`), `settings` (`section`, `query`, and on the storage page `storage`).

Waiting is on state, not on sleeps: `load` is `loading` while a folder is read, and a search is
current when `in_results` is true and `result_terms` are its words (`Wait-AtlasIdle`,
`Wait-AtlasSearch` in `pipe.ps1`). For anything else that is only queued, `Wait-AtlasState` waits
for a condition on the state.

## Staying off the screen and out of the focus

Start the test instance with `DISK_ATLAS_TEST_CLOAK=1`. Each new window (main, Quick Look,
Settings, Properties and the others) is then cloaked at once (`DWMWA_CLOAK`, from
`platform/test_pipe.rs`): it never appears on a desktop, is never in front, cannot be minimised
by accident, and keeps drawing, so PrintWindow still gets the whole frame. Each window is opened
hidden and unfocused, cloaked, then shown without activation (`present_cloaked`): a window GPUI
shows itself appears for a moment and takes the foreground (seen 2026-12-23, the main window
keeping it, so typing went into a window nobody could see). The instance also never
brings a window forward (`platform::raise`): GPUI does that with a synthetic Alt key press.
`tools\test-pipe\smoke.ps1` watches both from before the launch, every millisecond or so: no window
of the instance on screen and the instance never in front (checked 2026-12-23).
The window shows a visible-but-cloaked state (`DWMWA_CLOAKED` = 1).

Without the variable the instance behaves like the app: it opens in front, and the pipe cannot
promise anything about the focus. Even then no pipe request activates the window.

## What PrintWindow does (tried 2026-12-17, Windows 11 26300, Seelen UI 2.8.11)

| Window | Result |
|---|---|
| Visible, behind other windows, not focused | complete frame |
| Cloaked by the app (`DWMWA_CLOAK`) | complete frame, and it was still updating |
| Minimised | black (a stray 160 x 28 patch) |
| `SW_HIDE` | black |

`shot` refuses a minimised window ("the window is minimised ...") and a window that drew nothing
("the window drew nothing"): an error, never a black PNG.

Restoring a minimised window for the frame works (it draws within a moment) but made the app
take the foreground, so the pipe does not do it.

Seelen on this machine: the windows of other workspaces are visible and cloaked by the shell
(`DWMWA_CLOAKED` = 2, three of them when read), not minimised and not hidden. That is the state
the cloak above reproduces for the app's own window, with the cloak reason `APP` (1) instead of
`SHELL` (2). Capturing a real other-workspace window of this app was not tried (it needs a
workspace switch on a desktop somebody is using); the two reasons are expected to behave alike.

The app does not render its own frame to a PNG. GPUI 0.2.2 has no public read-back on Windows
(the swap chain and render target are private to the crate); it would mean vendoring GPUI under
`vendor/` with a `[patch.crates-io]` entry, as is done for `xattr`. The cloak above makes that
unnecessary so far; it is the choice to revisit if a real other-workspace capture comes back
black.

## What it does not cover

Real OS input: hover, drag and drop, native file dialogs, IME and Explorer integration still need
a pass with real input.

## Smoke test and an example script

`tools\test-pipe\smoke.ps1` starts its own cloaked instance on scratch folders (settings, a
3-file folder), opens the folder, selects, searches, takes a shot, checks what is refused, then
starts a second instance with writes for `menu`, `menu_pick`, `enter`, `copy` and `paste`,
`answer`, `name_edit`, `cut`, `paste_into`, `password`, `settings` and a second window, and checks
that no copy or cut changed the system clipboard. It stops only the processes it started. Run it after `cargo build -p disk-atlas --features test-driver --bin disk-atlas`:

```
pwsh -File tools\test-pipe\smoke.ps1
```

It is also the template for a tester script: dot-source `pipe.ps1`, set the environment above,
wait on `Wait-AtlasIdle` / `Wait-AtlasSearch` / `Wait-AtlasState`, assert on `state`. Checked
2026-12-24: all checks pass, and clippy with `-D warnings` is clean with and without the feature.
Checked 2026-12-17: `cargo check --features test-driver --release` is rejected by the
`compile_error!`.
