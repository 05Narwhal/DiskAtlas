# Writing a Disk Atlas theme

A theme is a folder. Put it in the app's themes folder (Settings › Appearance › Open themes
folder) and it shows up in the picker within a second. Edit `theme.toml` while the theme is
active and the window follows as you save.

```
<config>/themes/
  my-theme/
    theme.toml        required
    fonts/            optional: .ttf, .otf, .ttc files
    icons/            optional: SVG files that replace built-in icons
```

The folder name is the theme's id: letters, digits, `-` and `_`, up to 64 characters.
`day` and `night` are the built-in themes and cannot be used. The built-in files are in
`assets/themes/day/theme.toml` and `assets/themes/night/theme.toml`; copy one to start.

Config folders: Windows `%APPDATA%\DiskAtlas`, macOS `~/Library/Application Support/DiskAtlas`,
Linux `$XDG_CONFIG_HOME/disk-atlas` (default `~/.config/disk-atlas`).

## theme.toml

```toml
schema = 1                 # required; this app reads schema 1
name = "Night Blue"        # shown in the picker
extends = "night"          # optional: a built-in or another installed theme (at most 4 deep)
appearance = "dark"        # dark | light: which slot the theme can fill

[colors]                   # every key optional; "#rrggbb" or "#rrggbbaa"
mark = "#4C8DFF"

[glass]
enabled = true             # ask for translucent chrome
window_blur = true         # ask for the window itself to be blurred
sidebar_alpha = 0.72       # 0.4 to 1
bar_alpha = 0.80
menu_alpha = 0.86
list_alpha = 0.96          # the file list stays nearly opaque, for reading

[shape]                    # pixels
radius_small = 4           # 0 to 16
radius = 6
radius_large = 10
border = 1                 # 0 to 3

[density]                  # pixels
bar_height = 36            # 28 to 56
row_height = 24            # 18 to 40
tile_gap = 8               # 0 to 24
scrollbar = 10             # 6 to 20
scrollbar_hover = 12       # 6 to 24
sidebar_row = 26           # 20 to 40

[fonts]
ui = "Inter"               # a family installed on the system, or supplied in fonts/
mono = "JetBrains Mono"
size = 13                  # 10 to 20
size_small = 11            # 9 to 16

[icons]
set = "default"

[syntax]                   # code highlighting; "#rrggbb"
keyword = "#F28CC0"        # also string, comment, number, function, type,
                           # constant, tag, attribute, punctuation
```

Without `extends`, a theme starts from the built-in theme of its `appearance` (`night` if it
says nothing). With `extends`, it starts from that theme. Either way you write only what you
change.

### Colours

The keys of `[colors]` are the app's palette:

| Key | Used for |
|---|---|
| `desk` | behind floating windows |
| `chrome` | the top bar and the sidebar |
| `sheet` | the file list and content panels |
| `raised` | menus, popovers, the selected segment of a switch |
| `field` | the search field, buttons, switch tracks |
| `hover` | hover on list rows and controls |
| `sidebar_hover` | hover and the current sidebar row |
| `well` | preview wells |
| `track` | disk bars and tracks |
| `line`, `sheet_edge` | separators and outlines |
| `ink`, `ink2`, `ink3` | text: primary, secondary, labels and hints |
| `mark`, `on_mark` | the selection, and text on it |
| `pin` | the current volume and the selected region on a disk |
| `relief` | disk occupancy shading |
| `water`, `water_line` | free-space hatching |
| `log_error` to `log_trace` | the level colours of the log window |
| `caption_close_hover` | the Close button under the pointer |
| `kind_folder`, `kind_document`, `kind_picture`, `kind_audio`, `kind_movie`, `kind_code`, `kind_archive`, `kind_application`, `kind_model`, `kind_font`, `kind_disk_image`, `kind_other` | the tint of each kind of file |
| `bar_folder`, `bar_document`, `bar_picture`, `bar_audio`, `bar_movie`, `bar_code`, `bar_archive`, `bar_application`, `bar_model`, `bar_font`, `bar_disk_image`, `bar_other` | the colour of each kind on the storage bar (apart from the file icons so that neighbouring segments stay easy to tell apart) |
| `wash_alpha` | a number, 0 to 1: how strong the tint's background wash is |

`mark` and `pin` mean the selection and where it is on the disk. Use them for nothing else
in your own designs either.

### Fonts

`fonts.ui` and `fonts.mono` name a font family. Put the font files in `fonts/` (at most four,
each at most 8 MB, with a real font header) when the family is not installed on the system.
If the family cannot be found, the app uses its own and says so under Settings › Appearance.
`size` and `size_small` are read and checked now; the app's text sizes move onto them screen by screen, so a size you set may not reach every screen yet.

### Icons

`icons/<name>.svg` replaces the built-in icon of the same name (for example `folder.svg`,
`kind_picture.svg`, `back.svg`). Draw in black on a transparent background: the app tints the
icon with the text colour. Each file is at most 256 KB and must parse as SVG; others are
skipped. Icons already drawn on screen may keep their old picture until the app restarts.

### Glass

Glass needs two things: the theme asks for it (`glass.enabled`) and the Transparency switch in
Settings › Appearance is on. Turning the switch off always wins. The built-in themes have `enabled = false` until the glass
pass lands.

## What the app checks

A theme never crashes the app or hides its controls. Whatever is wrong is reported under
Settings › Appearance, in plain words, and the base theme's value is used instead:

- Unknown keys are ignored and reported.
- Numbers outside their range are held to the nearest end of it.
- A colour that is not `#rrggbb` or `#rrggbbaa` keeps the base colour.
- A font that is missing or fails to load falls back to the app's font.
- An SVG over 256 KB, or one that does not parse, is skipped.
- Text colours below 4.5:1 contrast against the sheet and the chrome give a warning; the theme
  still loads.

A theme is refused outright only when `theme.toml` is not valid TOML, over 64 KB, has no
`schema = 1`, or extends a theme that is missing or loops.
