# Disk Atlas as a file picker

`disk-atlas --pick <mode>` opens Disk Atlas as a file dialog and reports what the user chose on
standard output. A program that needs a file or folder from the user (Lumen's extension, a
script) starts it, waits for it to exit and reads the answer.

## Command line

```
disk-atlas --pick <mode> [options]
```

| Mode | Asks for |
|---|---|
| `open` | one existing file |
| `open-multiple` | one or more existing files |
| `save` | a file name in a folder, to be written by the caller |
| `folder` | one existing folder |

| Option | Meaning |
|---|---|
| `--title <text>` | Window title. Default: "Open", "Save as" or "Select folder". |
| `--start <dir>` | Folder to start in. Ignored when it does not exist. |
| `--name <name>` | Suggested file name (`save`). A name, not a path. |
| `--filter "Label\|*.a;*.b"` | A file filter; repeat for several. Patterns are separated by `;` and use `*` and `?`, matched without regard to case. The first filter is chosen at start, unless `--filter-index` names another. Files that do not match are dimmed and cannot be picked; folders always show. |
| `--filter-index <n>` | The filter chosen at start, counting from 0. A number past the end means 0; anything but a number is a bad argument. |
| `--parent <id>` | The caller's window, decimal or `0x` hex. See below. |
| `--allow-disks` | Let the user pick files inside disks and disk images (see below). |

Every option takes its value as the next argument. Options may come in any order.

## In the window

- **New folder** (`save` and `folder`, and Ctrl+Shift+N) makes a folder in the folder shown and
  names it in place. It is greyed out in search results and outside this computer's folders.
- **Search results can be picked.** A hit on this computer returns its full path. A hit inside a
  disk or image needs `--allow-disks`, like any file there.
- The picker never asks for permission to open locked disks.

## Output

On success, exactly one line on standard output, UTF-8, ending with a newline:

```
{"paths":["C:\\Users\\me\\Documents\\notes.txt"],"filter":1}
```

- `paths`: absolute paths, one for `open`, `save` and `folder`, one or more for `open-multiple`.
  A path that is not valid Unicode is written with replacement characters. For `save` the name
  already has the extension of the chosen filter's first `*.ext` pattern when the user typed
  none; the file need not exist. If it exists, the user was asked whether to replace it.
- `filter`: the index of the chosen `--filter` (0 when none was given).

Nothing else is ever written to standard output in this mode. Diagnostics go to standard error
and to Disk Atlas's log file.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | The user picked; the JSON is on standard output. |
| 1 | The user cancelled (Cancel, Esc, or closing the window). Nothing on standard output. |
| 2 | Bad arguments. The reason is on standard error. No window opens. |
| 3 | The user turned the picker off for other apps (Settings > General > "Let other apps use Disk Atlas as their file dialog"). Nothing on standard output, no window: show the system's dialog instead. The Linux portal below is not affected. |

## Asking first: `--pick status`

```
> disk-atlas.exe --pick status
{"version":"26.1.0-beta","enabled":true}
```

Opens no window and exits 0. `version` is the build's version; `enabled` is the setting above.
A build older than this question answers exit 2 ("unknown mode"). The `atlas-picker` crate
uses it for `is_available()`; a pick itself does not need it, since exit 3 says the same.

## From Rust: `atlas-picker`

The `atlas-picker` crate finds Disk Atlas, runs it as below, maps the exit codes and falls back
to the system's dialog (feature `native-fallback`) when Disk Atlas is missing, too old or turned
off. See its README.

## Calling it

The Windows release build is a GUI-subsystem program, so there is no console to inherit: start
it with standard output redirected to a pipe (for example `CreateProcess` with
`STARTF_USESTDHANDLES`, or `subprocess.run(..., stdout=PIPE)`), and wait for the process to exit
before reading its exit code. Read standard output to the end; the answer is one short line.

A picker launch never joins a running Disk Atlas window and never hands its request on: it is
always a window and a process of its own, so a caller may have several open at once and the
user's explorer window is untouched. The picker does not save a window position of its own,
and its visits do not count as the last location or toward the often-used folders
(a view or sort the user changes in it is remembered like anywhere else).

## `--parent`

On Windows, `--parent` takes the caller's `HWND`. When it names a window, the picker becomes
owned by it (it stays above the caller and minimises with it) and opens centred over it, kept
inside the work area of that monitor. A value that is not a window is ignored and the picker
opens on its own. On other systems the value is accepted and ignored.

## `--allow-disks`

Without it, the user can browse disks and images in the sidebar, but choosing a file inside one
shows "Pick a file on this computer". With it (`open` and `open-multiple` only), the chosen files
are copied out to a folder `disk-atlas-pick-<pid>` in the system's temporary folder and those
paths are returned. The caller owns the copies and should delete them when done.

## Example

```
> disk-atlas.exe --pick open-multiple --title "Choose photos" --start C:\Photos ^
      --filter "Images|*.png;*.jpg" --filter "All files|*"
{"paths":["C:\\Photos\\a.png","C:\\Photos\\b.jpg"],"filter":0}
> echo %ERRORLEVEL%
0
```

## Linux portal

`disk-atlas --portal` serves `org.freedesktop.impl.portal.FileChooser` on the session bus, so
other programs' Open and Save dialogs (through xdg-desktop-portal) can use this picker. Each
request starts one `disk-atlas --pick ...` and turns its answer into the portal's reply; the
service leaves after five idle minutes and D-Bus starts it again when needed. `current_filter`
chooses the starting filter when it matches one of the offered filters; MIME-type filters are
dropped.

Install, with the package or by hand:

| File | Where |
|---|---|
| `packaging/linux/diskatlas.portal` | `/usr/share/xdg-desktop-portal/portals/` |
| `packaging/linux/org.freedesktop.impl.portal.desktop.diskatlas.service` | `/usr/share/dbus-1/services/` |

Then choose it, either with Settings > General > "Use Disk Atlas for file dialogs" or by putting
this in `~/.config/xdg-desktop-portal/portals.conf` (or `<desktop>-portals.conf`; only the first
file xdg-desktop-portal finds is read, so keep your other lines):

```
[preferred]
org.freedesktop.impl.portal.FileChooser=diskatlas
```

Sign out and in (or restart `xdg-desktop-portal`) for it to take effect.
