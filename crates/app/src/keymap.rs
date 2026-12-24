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

//! Actions and key bindings.
//!
//! Each view declares a key context on its root element and handles its actions there; this file
//! binds keys to those actions. "secondary" is Ctrl on Windows and Linux and Cmd on macOS.

use gpui::{App, KeyBinding};

use crate::state::keybinds;
use crate::state::settings::Settings;

/// Binds every key again after a key was changed in Settings: GPUI cannot remove one binding, so
/// the whole keymap is cleared and installed from the settings.
pub fn reload(cx: &mut App) {
    cx.clear_key_bindings();
    init(cx);
}

/// Key context of the file list (`views/explorer.rs`).
pub const FILE_LIST: &str = "FileList";

/// Key context of the frame every auxiliary window shares (`views/aux_window.rs`). It sits
/// above the window's own context in the stack, so a deeper context's Escape wins.
pub const AUX_WINDOW: &str = "AuxWindow";

/// Key context of the Settings window's body (`views/settings.rs`). It sits below the frame's
/// `AuxWindow`, so its Escape (clear the search, then close) wins.
pub const SETTINGS_WINDOW: &str = "SettingsWindow";

/// Key context of the Settings window's list of sections: Up and Down move through it.
pub const SETTINGS_SECTIONS: &str = "SettingsSections";

/// Key context of a segmented control in the Settings window: Left and Right move it.
pub const SETTINGS_SEGMENTS: &str = "SettingsSegments";

/// Key context of the Properties window's body (`views/properties.rs`). It sits below the
/// frame's `AuxWindow`, so Escape and Ctrl+W close the window from anywhere in it.
pub const PROPERTIES: &str = "Properties";

/// Key context of the space map (`views/space_map.rs`).
pub const SPACE_MAP: &str = "SpaceMap";

/// Key context of the Quick Look panel (`views/preview.rs`).
pub const QUICK_LOOK: &str = "QuickLook";

/// Key context of a button inside the Quick Look panel. Only Enter presses it: Space belongs to
/// the panel (it closes), so it must reach the panel's context from a focused button.
pub const QUICK_LOOK_BUTTON: &str = "QuickLookButton";

/// Key context of the bytes grid of the Quick Look panel (`views/bytes.rs`): the arrow keys move
/// its selection instead of the file list's.
pub const BYTES_GRID: &str = "BytesGrid";
/// The side pane: its text preview can be selected and copied like Quick Look's.
pub const DETAILS_TEXT: &str = "DetailsText";

/// Key context of the bytes view's "Go to byte" field. Space, the arrows and the other keys the
/// panel binds are bound to nothing here, so the field can take typing.
pub const BYTES_GO_TO: &str = "BytesGoTo";

/// Key context of the bytes view's Find field, bound like [`BYTES_GO_TO`].
pub const BYTES_FIND: &str = "BytesFind";

/// Key context of the PDF viewer's Find and password boxes, bound like [`BYTES_GO_TO`].
pub const PDF_INPUT: &str = "PdfInput";

/// Key context of the unlock sheet's secret field: only Enter and Escape are bound, so every
/// other key reaches the field as text (`PdfInput` swallows space, K, M and the arrows for the
/// PDF viewer's sake).
pub const UNLOCK_INPUT: &str = "UnlockInput";

/// Key context of a focusable button.
pub const BUTTON: &str = "Button";

/// Key context of the Compress sheet (`components/compress_sheet.rs`).
pub const COMPRESS_SHEET: &str = "CompressSheet";

/// Key context of the unlock sheet (`components/unlock_sheet.rs`).
pub const UNLOCK_SHEET: &str = "UnlockSheet";

/// Key context of the strip that asks about resource forks above the footer.
pub const COPY_STRIP: &str = "CopyStrip";

/// Key context of the panel with the details of a copy.
pub const COPY_DETAILS: &str = "CopyDetails";

/// Key context of the search field (`components/search_field.rs`).
pub const SEARCH_FIELD: &str = "SearchField";
/// The file list while a name is being edited in place.
pub const RENAMING: &str = "Renaming";
/// Added to the file list's context while the name bar (live filter, select by pattern) is open.
pub const NAME_BAR: &str = "NameBar";
/// Added to the name bar's context while it takes a pattern: it is a text field then.
pub const NAME_SELECT: &str = "NameSelect";

/// Key context of the command palette (`components/palette.rs`).
pub const PALETTE: &str = "CommandPalette";

/// Key context of an open menu (`components/menu.rs`).
pub const MENU: &str = "Menu";

/// Key context of the sidebar (`components/sidebar.rs`). It holds the focus after a right click
/// there, so the Menu key and Shift+F10 open the menu of the current place.
pub const SIDEBAR: &str = "Sidebar";

/// Actions of an open menu, and the one that opens a context menu.
pub mod menu {
    gpui::actions!(
        menu,
        [
            /// Open the context menu of the focused item, at the cursor row.
            Open,
            /// Cursor up one row.
            SelectPrevious,
            /// Cursor down one row.
            SelectNext,
            /// Cursor to the first row.
            SelectFirst,
            /// Cursor to the last row.
            SelectLast,
            /// Open the submenu of the row under the cursor.
            OpenSubmenu,
            /// Close the open submenu.
            CloseSubmenu,
            /// Choose the row under the cursor (open its submenu, for a submenu row).
            Confirm,
            /// Close one level: the submenu, or else the menu, returning to where it opened.
            Close,
            /// Close the menu and move focus to the next control.
            FocusNext,
            /// Close the menu and move focus to the previous control.
            FocusPrev,
        ]
    );
}

/// Actions the context menus (`state/menus.rs`) dispatch that no key binds. The element that
/// opened the menu handles them.
pub mod context {
    gpui::actions!(
        context,
        [
            /// Open the place the menu was opened on (sidebar, breadcrumb).
            Open,
            /// Open the disk image under the cursor in Disk Atlas.
            OpenInDiskAtlas,
            /// Put the command bar into edit mode (X2 L6).
            CustomizeToolbar,
            /// Put the sidebar into edit mode (X2 L6).
            CustomizeSidebar,
            /// Copy the names of the selected rows.
            CopyName,
            /// Copy the paths of the selected rows.
            CopyPath,
            /// Copy the paths of the selected rows, each in double quotes.
            CopyPathQuoted,
            /// Make a copy of each selected item beside it (Ctrl+D).
            Duplicate,
            /// Open a terminal in the folder shown (or the selected folder).
            OpenTerminal,
            /// Show the Checksum section of the selected file's Properties.
            ChecksumItem,
            /// Hide or show the selected host items.
            ToggleHidden,
            /// Select every row of the same kind as the one under the cursor.
            SelectSameKind,
            /// Copy the paths of the selected rows with colons, as the classic Mac OS wrote them.
            CopyMacPath,
            /// Copy the node ids of the selected rows.
            CopyNodeId,
            /// Copy the path of the folder shown, or of the breadcrumb segment.
            CopyFolderPath,
            /// Copy the device path of a disk, or the file of an image.
            CopyDevicePath,
            /// Open the Properties window of the place the menu was opened on (sidebar,
            /// breadcrumb).
            Properties,
            /// Open a volume and start a search in it.
            SearchVolume,
            /// Ask the password of the locked volume the menu was opened on.
            UnlockVolume,
            /// Lock the unlocked volume the menu was opened on again.
            LockVolume,
            /// Say that the volume the menu was opened on is VeraCrypt (it has no signature), and ask its password.
            OpenAsVeraCrypt,
            /// Say that the drive the menu was opened on is VeraCrypt system-encrypted, and ask its password.
            OpenAsVeraCryptSystem,
            /// Ask, then turn writing on for the volume the menu was opened on.
            EnableWriting,
            /// Close the writer of the volume the menu was opened on and mount it read-only.
            TurnWritingOff,
            /// Restart with the rights to read whole disks.
            AllowReadingDisks,
            /// Eject the disk the menu was opened on.
            EjectDisk,
            /// Close the tray of the optical drive the menu was opened on.
            CloseTray,
            /// Sort by name.
            SortByName,
            /// Sort by the date modified.
            SortByModified,
            /// Sort by size.
            SortBySize,
            /// Sort by the resource fork's size.
            SortByResourceFork,
            /// Sort by kind.
            SortByKind,
            /// Sort search results by their folder.
            SortByFolder,
            /// Sort search results by relevance.
            SortByRelevance,
            /// Sort ascending.
            SortAscending,
            /// Sort descending.
            SortDescending,
            /// Switch listing folders before files on or off.
            SortFoldersFirst,
            /// Share the selected files through the system's share sheet.
            Share,
            /// Send the selected files to a paired device with Hop.
            SendWithHop,
            /// Choose an app for the selected file.
            OpenWith,
            /// Use the selected picture as the desktop background.
            SetWallpaper,
            /// Turn the selected picture a quarter turn to the left.
            RotateLeft,
            /// Turn the selected picture a quarter turn to the right.
            RotateRight,
            /// Put the selected files in a new ZIP archive beside them (one click).
            Compress,
            /// Open the Compress sheet: format, level, name and password.
            CompressDialog,
            /// Extract the selected archives into the folder shown.
            ExtractHere,
            /// Extract each selected archive into a new folder named for it.
            ExtractToFolder,
            /// Extract the selected archives into a folder chosen in the system prompt.
            ExtractTo,
            /// Label the selection red.
            LabelRed,
            /// Label the selection orange.
            LabelOrange,
            /// Label the selection yellow.
            LabelYellow,
            /// Label the selection green.
            LabelGreen,
            /// Label the selection blue.
            LabelBlue,
            /// Label the selection purple.
            LabelPurple,
            /// Label the selection gray.
            LabelGray,
            /// Remove the label from the selection.
            ClearLabel,
            /// Pin the selected folder to the sidebar.
            PinFolder,
            /// Pin the folder shown to the sidebar.
            PinCurrentFolder,
            /// Remove the pinned folder the menu was opened on from the sidebar.
            Unpin,
            /// Move the pinned folder the menu was opened on up one place.
            MovePinUp,
            /// Move the pinned folder the menu was opened on down one place.
            MovePinDown,
            /// Put back the default pins (Home, Recycle Bin, known folders) that are missing.
            RestorePins,
        ]
    );
}

/// Actions of the search field.
pub mod search_field {
    gpui::actions!(
        search_field,
        [
            /// Caret one character left.
            Left,
            /// Caret one character right.
            Right,
            /// Extend the selection one character left.
            SelectLeft,
            /// Extend the selection one character right.
            SelectRight,
            /// Caret to the start of the text.
            Home,
            /// Caret to the end of the text.
            End,
            /// Extend the selection to the start of the text.
            SelectHome,
            /// Extend the selection to the end of the text.
            SelectEnd,
            /// Delete the selection or the character before the caret.
            Backspace,
            /// Delete the selection or the character after the caret.
            Delete,
            /// Select all the text.
            SelectAll,
            /// Copy the selection.
            Copy,
            /// Cut the selection.
            Cut,
            /// Paste at the caret.
            Paste,
            /// Clear the field and leave search, or return to the list when it is empty.
            Escape,
            /// Move focus to the first result in the list.
            ToList,
            /// Highlight the previous search tag suggestion.
            SuggestionPrevious,
            /// Highlight the next search tag suggestion.
            SuggestionNext,
            /// Turn the highlighted (or first) suggestion into a chip (Tab).
            AcceptSuggestion,
            /// Turn the highlighted suggestion into a chip; with none highlighted, go to the list.
            ConfirmSuggestion,
            /// Close the suggestion list.
            DismissSuggestions,
        ]
    );
}

/// Actions of the file list.
pub mod file_list {
    gpui::actions!(
        file_list,
        [
            /// Cursor up one row.
            MoveUp,
            /// Cursor down one row.
            MoveDown,
            /// Cursor up one screen.
            PageUp,
            /// Cursor down one screen.
            PageDown,
            /// Cursor to the first row.
            MoveToFirst,
            /// Cursor to the last row.
            MoveToLast,
            /// Extend the selection up one row.
            SelectUp,
            /// Extend the selection down one row.
            SelectDown,
            /// Extend the selection up one screen.
            SelectPageUp,
            /// Extend the selection down one screen.
            SelectPageDown,
            /// Extend the selection to the first row.
            SelectToFirst,
            /// Extend the selection to the last row.
            SelectToLast,
            /// Icon view: cursor one tile left.
            MoveLeft,
            /// Icon view: cursor one tile right.
            MoveRight,
            /// Icon view: extend the selection one tile left.
            SelectLeft,
            /// Icon view: extend the selection one tile right.
            SelectRight,
            /// Open the folder under the cursor.
            Open,
            /// Select every row.
            SelectAll,
            /// Open the name bar to narrow this folder as you type (Y5 Q2).
            FilterFolder,
            /// Open the name bar to select the names a pattern matches.
            SelectByPattern,
            /// Select what is not selected and deselect what is.
            InvertSelection,
            /// In search results, show the file under the cursor in its folder.
            ShowInFolder,
            /// Open the file under the cursor in its own app (files of this computer).
            OpenInApp,
            /// Go inside the package under the cursor.
            ShowPackageContents,
            /// Go to what the link or alias under the cursor points at.
            ShowOriginal,
        ]
    );
}

/// The keys of the command palette.
pub mod palette {
    gpui::actions!(
        palette,
        [
            /// Cursor up one command.
            Previous,
            /// Cursor down one command.
            Next,
            /// Run the command under the cursor.
            Run,
            /// Close the palette.
            Close,
            /// Delete the character before the end of the text.
            Backspace,
            /// Delete the last word.
            DeleteWord,
        ]
    );
}

/// The keys of the name bar (live filter and select by pattern).
pub mod name_bar {
    gpui::actions!(
        name_bar,
        [
            /// Delete the character before the end of the text.
            Backspace,
            /// Delete the last word.
            DeleteWord,
            /// Clear the text and close the bar.
            Clear,
            /// Apply: select the matches, or open the item under the cursor.
            Commit,
        ]
    );
}

/// Actions on the host's own files (R8), in the file list, and the keys of the in-place name
/// editor.
pub mod host_ops {
    gpui::actions!(
        host_ops,
        [
            /// Rename the item under the cursor in place (F2).
            Rename,
            /// Make a new folder and start naming it (Ctrl+Shift+N).
            NewFolder,
            /// Make an empty text file and start naming it (command bar, New).
            NewTextFile,
            /// Move the selected items to the Recycle Bin (Delete).
            MoveToTrash,
            /// Delete the selected items for good, after asking (Shift+Delete).
            DeletePermanently,
            /// Take back the last operation (Ctrl+Z).
            Undo,
            /// Do the last undone operation again (Ctrl+Y, Ctrl+Shift+Z).
            Redo,
            /// Remember the selected items to copy (Ctrl+C).
            CopyItems,
            /// Remember the selected items to move (Ctrl+X).
            CutItems,
            /// Copy or move the remembered items here (Ctrl+V).
            PasteItems,
            /// Copy or move them into the selected folder (Ctrl+Shift+V).
            PasteIntoItems,
            /// Name editor: caret left.
            EditLeft,
            /// Name editor: caret right.
            EditRight,
            /// Name editor: extend the selection left.
            EditSelectLeft,
            /// Name editor: extend the selection right.
            EditSelectRight,
            /// Name editor: caret to the start.
            EditHome,
            /// Name editor: caret to the end.
            EditEnd,
            /// Name editor: delete before the caret.
            EditBackspace,
            /// Name editor: delete after the caret.
            EditDelete,
            /// Name editor: select the whole name.
            EditSelectAll,
            /// Name editor: caret to the start of the previous word (Ctrl+Left).
            EditWordLeft,
            /// Name editor: caret to the end of the next word (Ctrl+Right).
            EditWordRight,
            /// Name editor: extend the selection by a word to the left.
            EditSelectWordLeft,
            /// Name editor: extend the selection by a word to the right.
            EditSelectWordRight,
            /// Name editor: delete the word before the caret (Ctrl+Backspace).
            EditDeleteWordBack,
            /// Name editor: delete the word after the caret (Ctrl+Delete).
            EditDeleteWordForward,
            /// Name editor: keep the new name.
            EditCommit,
            /// Name editor: leave the name as it was.
            EditCancel,
        ]
    );
}

/// Actions of Quick Look. The panel handles them in its own window (the arrow keys, Close, the
/// tabs); the workspace handles Toggle and Open in the main window, where the list is.
pub mod quick_look {
    gpui::actions!(
        quick_look,
        [
            /// Open the panel on the selected file, or close it (Space in the list).
            Toggle,
            /// Close the panel and return to the list (Escape).
            Close,
            /// Escape in the Quick Look window: leaves full screen, else closes the panel.
            Escape,
            /// Space in the Quick Look window: plays or pauses while full screen, else closes.
            Space,
            /// Full screen on or off (F11, Ctrl+Cmd+F on macOS).
            ToggleFullscreen,
            /// Opens or closes the Details panel of the full screen view (I).
            FullDetails,
            /// Show the next tab.
            NextTab,
            /// Show the previous tab.
            PreviousTab,
            /// Go to a byte offset (Bytes tab).
            GoToByte,
            /// Select the file above the current one while the panel has focus.
            PreviousFile,
            /// Select the file below the current one while the panel has focus.
            NextFile,
            /// Select the first file while the panel has focus.
            FirstFile,
            /// Select the last file while the panel has focus.
            LastFile,
            /// Scroll the preview up one page.
            ScrollPageUp,
            /// Scroll the preview down one page.
            ScrollPageDown,
            /// Scroll the preview left.
            ScrollLeft,
            /// Scroll the preview right.
            ScrollRight,
            /// Play or pause the video or audio on screen (K).
            PlayPause,
            /// Mute or unmute the video or audio on screen (M).
            ToggleMute,
            /// Pause and step the video on screen one picture forward (.).
            StepFrame,
            /// Pause and step the video on screen one picture back (,).
            StepFrameBack,
            /// Copy the selected text of the text preview (Ctrl+C).
            CopyText,
            /// Select all of the text preview (Ctrl+A).
            SelectAllText,
            /// Open Find in the PDF on screen (Ctrl+F).
            PdfFind,
            /// Zoom the PDF on screen in (Ctrl+=).
            PdfZoomIn,
            /// Zoom the PDF on screen out (Ctrl+-).
            PdfZoomOut,
            /// Fit the PDF on screen to the panel's width (Ctrl+0).
            PdfFitWidth,
            /// Fit one whole page of the PDF on screen in the panel (P).
            PdfFitPage,
            /// Show or hide the page sidebar of the PDF on screen (S).
            PdfSidebar,
        ]
    );
}

/// The keys that move and edit in a single-line field (`RenameEdit::key`).
const CARET_KEYS: &[&str] = &[
    "secondary-a",
    "secondary-c",
    "secondary-x",
    "secondary-v",
    "delete",
    "left",
    "right",
    "home",
    "end",
    "shift-left",
    "shift-right",
    "shift-home",
    "shift-end",
];

/// [`CARET_KEYS`] and Backspace.
const EDIT_KEYS: &[&str] = &[
    "secondary-a",
    "secondary-c",
    "secondary-x",
    "secondary-v",
    "backspace",
    "delete",
    "left",
    "right",
    "home",
    "end",
    "shift-left",
    "shift-right",
    "shift-home",
    "shift-end",
];

/// What the Quick Look panel binds that a field inside it must get instead: the plain keys that
/// are also text, and the keys that would move the panel behind the field.
const PANEL_KEYS: &[&str] = &[
    "space",
    "k",
    "m",
    "i",
    "p",
    "s",
    "0",
    "-",
    "=",
    "+",
    ".",
    ",",
    "up",
    "down",
    "pageup",
    "pagedown",
    "secondary-f",
];

/// Unbinds `keys` in the key context of a text field, so that no context around it takes them:
/// they reach the field's key listener.
fn leave_to_field(cx: &mut App, context: &str, keys: &[&[&str]]) {
    cx.bind_keys(
        keys.iter()
            .flat_map(|keys| keys.iter())
            .map(|key| KeyBinding::new(key, gpui::NoAction, Some(context))),
    );
}

/// Actions of the unlock sheet's fields.
pub mod unlock {
    gpui::actions!(
        unlock,
        [
            /// Move the typing to the next text field (VeraCrypt's PIM and hidden password).
            NextField,
            /// Move the typing to the field before.
            PreviousField,
        ]
    );
}

/// Actions of the PDF viewer's two text boxes (Find and the password).
pub mod pdf {
    gpui::actions!(
        pdf,
        [
            /// Go to the next match, or try the password.
            Confirm,
            /// Go to the previous match.
            Previous,
            /// Close the box.
            Close,
        ]
    );
}

/// Actions of the Quick Look bytes view (`views/bytes.rs`).
pub mod bytes {
    gpui::actions!(
        bytes,
        [
            /// Move the selection one byte left.
            Left,
            /// Move the selection one byte right.
            Right,
            /// Move the selection one row up.
            Up,
            /// Move the selection one row down.
            Down,
            /// Extend the selection one byte left.
            ExtendLeft,
            /// Extend the selection one byte right.
            ExtendRight,
            /// Extend the selection one row up.
            ExtendUp,
            /// Extend the selection one row down.
            ExtendDown,
            /// Move the selection a page up.
            PageUp,
            /// Move the selection a page down.
            PageDown,
            /// Select the first byte.
            Start,
            /// Select the last byte.
            End,
            /// Copy the selected bytes as hex text.
            Copy,
            /// Go to the offset typed in the "Go to byte" field.
            GoToConfirm,
            /// Close the "Go to byte" field.
            GoToClose,
            /// Open the Find field.
            Find,
            /// Go to the next match (Enter in the field, F3 in the grid).
            FindNext,
            /// Go to the previous match.
            FindPrevious,
            /// Close the Find field.
            FindClose,
            /// Switch the Find field between text and hex.
            FindMode,
            /// Copy the selected bytes as plain hex.
            CopyHex,
            /// Copy the selected bytes as a C array.
            CopyCArray,
            /// Copy the selected bytes as Base64.
            CopyBase64,
            /// Copy the selected bytes as text.
            CopyText,
        ]
    );
}

/// Actions of auxiliary windows (Quick Look, Properties, Settings).
pub mod aux {
    gpui::actions!(
        aux,
        [
            /// Close the auxiliary window (Escape, Ctrl+W).
            Close,
        ]
    );
}

/// Actions of the file picker (`picker.rs`, `components/picker_bar.rs`). Not bound to a key of
/// their own: Enter on a file and a double-click send `Accept` to the window.
pub mod pick {
    gpui::actions!(
        pick,
        [
            /// Accept what is selected (Enter on a file, double-click, the primary button).
            Accept,
        ]
    );
}

/// Actions of the Settings window.
pub mod settings {
    gpui::actions!(
        settings,
        [
            /// Focus the "Find a setting" field (Ctrl+F).
            FocusSearch,
            /// Clear the search; with nothing to clear, close the window (Escape).
            Escape,
            /// The section above the current one.
            SectionPrevious,
            /// The section below the current one.
            SectionNext,
            /// The previous option of the focused segmented control.
            Previous,
            /// The next option of the focused segmented control.
            Next,
        ]
    );
}

/// Actions of the space map.
pub mod space_map {
    gpui::actions!(
        space_map,
        [
            /// Go out to the enclosing folder (Backspace).
            ZoomOut,
            /// Open the region under the pointer, or the folder, in the list (Enter).
            OpenInList,
        ]
    );
}

/// Actions of the whole window: history, enclosing folder, panes.
pub mod workspace {
    gpui::actions!(
        workspace,
        [
            /// Step back in the history.
            GoBack,
            /// Step forward in the history.
            GoForward,
            /// Go to the enclosing folder.
            GoUp,
            /// Show or hide the details pane.
            ToggleDetails,
            /// Open another main window (Ctrl+N).
            NewWindow,
            /// Eject the disk being browsed.
            EjectDisk,
            /// Choose a disk image and add it to the sidebar.
            OpenImage,
            /// Choose a disk image that is a folder (a sparse bundle) and add it to the sidebar.
            OpenImageFolder,
            /// Move focus to the next control.
            FocusNext,
            /// Move focus to the previous control.
            FocusPrev,
            /// Turn the breadcrumb into the editable path (Ctrl+L, Alt+D).
            EditPath,
            /// Focus the search field, select its text and start a search.
            Search,
            /// Leave search from the file list (Escape).
            LeaveSearch,
            /// Read the current folder again.
            Refresh,
            /// Show or hide the items the disk marks hidden (the `show_hidden` setting).
            ToggleHidden,
            /// Show or hide housekeeping files (the `show_system_items` setting).
            ToggleSystemItems,
            /// Open the Settings window, or bring the one that is open to the front (Ctrl+,).
            OpenSettings,
            /// Open the log console, or bring the open one to the front (Ctrl+Shift+L).
            OpenLogConsole,
            /// Open the command palette (Ctrl+Shift+P).
            CommandPalette,
            /// Full screen on or off for the main window (F11).
            ToggleFullscreen,
            /// Open the Properties window of the selection, or of the folder shown when nothing
            /// is selected (Alt+Enter, Ctrl+I).
            Properties,
            /// Copy the selected rows of a disk to a folder of this computer (Ctrl+Shift+C, the
            /// details pane's button, the file list's menu).
            CopyToComputer,
            /// Open a new tab (Ctrl+T).
            NewTab,
            /// Close the tab, or the window when it is the last (Ctrl+W).
            CloseTab,
            /// Show the next tab.
            NextTab,
            /// Show the previous tab.
            PreviousTab,
            /// Show the first tab (Ctrl+1; Alt+1 in the Linux preset).
            GoToTab1,
            /// Show the second tab.
            GoToTab2,
            /// Show the third tab.
            GoToTab3,
            /// Show the fourth tab.
            GoToTab4,
            /// Show the fifth tab.
            GoToTab5,
            /// Show the sixth tab.
            GoToTab6,
            /// Show the seventh tab.
            GoToTab7,
            /// Show the eighth tab.
            GoToTab8,
            /// Show the last tab (Ctrl+9).
            GoToLastTab,
            /// Show the folder as a list (Ctrl+Shift+1).
            ShowList,
            /// Show the folder as icons (Ctrl+2).
            ShowIcons,
            /// Show the folder as the space map (Ctrl+3).
            ShowSpaceMap,
            CalculateSize,
            /// Show the folder as columns (Ctrl+Shift+4).
            ShowColumns,
            /// Open the disk view in Layout mode: where the selected file lies on the disk.
            ShowOnDisk,
            /// Show the sidebar items the user hid, dimmed (View menu).
            ToggleHiddenSidebar,
            /// Show or hide the volumes without a drive letter under This computer (the
            /// `show_system_volumes` setting; View menu).
            ToggleSystemVolumes,
        ]
    );
}

/// Actions of the copy to this computer's footer, strip and panel (`components/statusbar.rs`,
/// `components/copy_ui.rs`).
pub mod transfers {
    gpui::actions!(
        transfers,
        [
            /// Stop the copy that is running.
            Cancel,
            /// Close the fork question without copying (Escape).
            CancelAsk,
            /// Close the panel with the details of a copy (Escape).
            CloseDetails,
            /// Flip "Keep resource forks and Finder information" in the copy menu.
            ToggleForks,
            /// Flip "Also copy housekeeping files" in the copy menu.
            ToggleSystemItems,
        ]
    );
}

/// Actions of focusable controls.
pub mod controls {
    gpui::actions!(
        controls,
        [
            /// Activate the focused button.
            Press,
        ]
    );
}

/// Installs every key binding. Call once at startup, after the settings are loaded: the keys a
/// person changed in Settings > Keyboard (`key.<command> = <chord>`) are read from them.
pub fn init(cx: &mut App) {
    use controls::*;
    use file_list::*;
    use workspace::*;

    // The preset the keys come from: the system's own unless Settings > Keyboard says another.
    let preset = match cx.try_global::<Settings>() {
        Some(settings) => keybinds::Preset::from_setting(settings.choice_of("key_preset")),
        None => keybinds::Preset::native(),
    };
    keybinds::set_active(preset);
    // The rebindable commands: the defaults, or what the settings say.
    let saved = |id: &str| match cx.try_global::<Settings>() {
        Some(settings) => keybinds::read_saved(settings.dynamic(&keybinds::setting_key(id))),
        None => keybinds::Saved::Default,
    };
    let bindings = keybinds::bindings(&saved);
    cx.bind_keys(bindings);

    let list = Some(FILE_LIST);
    cx.bind_keys([
        KeyBinding::new("up", MoveUp, list),
        KeyBinding::new("down", MoveDown, list),
        KeyBinding::new("pageup", PageUp, list),
        KeyBinding::new("pagedown", PageDown, list),
        KeyBinding::new("home", MoveToFirst, list),
        KeyBinding::new("end", MoveToLast, list),
        KeyBinding::new("left", MoveLeft, list),
        KeyBinding::new("right", MoveRight, list),
        KeyBinding::new("shift-left", SelectLeft, list),
        KeyBinding::new("shift-right", SelectRight, list),
        KeyBinding::new("shift-up", SelectUp, list),
        KeyBinding::new("shift-down", SelectDown, list),
        KeyBinding::new("shift-pageup", SelectPageUp, list),
        KeyBinding::new("shift-pagedown", SelectPageDown, list),
        KeyBinding::new("shift-home", SelectToFirst, list),
        KeyBinding::new("shift-end", SelectToLast, list),
        // Enter, Open, is a command of its own (`open_item`): the Mac preset gives Enter to rename.
        // Backspace is the file list's own, so a text field can keep it.
        KeyBinding::new("backspace", GoUp, list),
        KeyBinding::new("menu", menu::Open, list),
        KeyBinding::new("shift-f10", menu::Open, list),
    ]);
    let editing = Some(RENAMING);
    cx.bind_keys([
        KeyBinding::new("left", host_ops::EditLeft, editing),
        KeyBinding::new("right", host_ops::EditRight, editing),
        KeyBinding::new("shift-left", host_ops::EditSelectLeft, editing),
        KeyBinding::new("shift-right", host_ops::EditSelectRight, editing),
        KeyBinding::new("home", host_ops::EditHome, editing),
        KeyBinding::new("end", host_ops::EditEnd, editing),
        KeyBinding::new("backspace", host_ops::EditBackspace, editing),
        KeyBinding::new("delete", host_ops::EditDelete, editing),
        KeyBinding::new("secondary-a", host_ops::EditSelectAll, editing),
        // Word jumps. Alt+Left/Right are Back/Forward elsewhere; in a field they jump words too
        // on every platform, which is what macOS expects.
        KeyBinding::new("ctrl-left", host_ops::EditWordLeft, editing),
        KeyBinding::new("ctrl-right", host_ops::EditWordRight, editing),
        KeyBinding::new("ctrl-shift-left", host_ops::EditSelectWordLeft, editing),
        KeyBinding::new("ctrl-shift-right", host_ops::EditSelectWordRight, editing),
        KeyBinding::new("ctrl-backspace", host_ops::EditDeleteWordBack, editing),
        KeyBinding::new("ctrl-delete", host_ops::EditDeleteWordForward, editing),
        KeyBinding::new("alt-left", host_ops::EditWordLeft, editing),
        KeyBinding::new("alt-right", host_ops::EditWordRight, editing),
        KeyBinding::new("alt-shift-left", host_ops::EditSelectWordLeft, editing),
        KeyBinding::new("alt-shift-right", host_ops::EditSelectWordRight, editing),
        KeyBinding::new("alt-backspace", host_ops::EditDeleteWordBack, editing),
        KeyBinding::new("alt-delete", host_ops::EditDeleteWordForward, editing),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-left", host_ops::EditHome, editing),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-right", host_ops::EditEnd, editing),
        KeyBinding::new("enter", host_ops::EditCommit, editing),
        KeyBinding::new("escape", host_ops::EditCancel, editing),
    ]);
    // Copy, cut and paste are the field's own, not the files' of a list around it.
    leave_to_field(
        cx,
        RENAMING,
        &[&["secondary-c", "secondary-x", "secondary-v"]],
    );
    cx.bind_keys([
        KeyBinding::new("menu", menu::Open, Some(SIDEBAR)),
        KeyBinding::new("shift-f10", menu::Open, Some(SIDEBAR)),
    ]);
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        // Quick Look's own F11 binding below is more specific, so it wins in that window.
        KeyBinding::new("f11", ToggleFullscreen, None),
        // Ctrl on every platform, as the design says: Cmd+Tab is the system's.
        KeyBinding::new("ctrl-tab", quick_look::NextTab, None),
        KeyBinding::new("ctrl-shift-tab", quick_look::PreviousTab, None),
        KeyBinding::new("secondary-g", quick_look::GoToByte, None),
        // Quick Look's full screen key is the rebindable command `quick_look_fullscreen`
        // (F11; Ctrl+Cmd+F in the macOS preset), bound with the others in `keybinds`.
    ]);
    // Escape and Ctrl+W close any auxiliary window. Quick Look's own Escape and Space (below) are in
    // a deeper context, and GPUI tries the deepest matching context first, so they win there.
    let aux_window = Some(AUX_WINDOW);
    cx.bind_keys([
        KeyBinding::new("escape", aux::Close, aux_window),
        KeyBinding::new("secondary-w", aux::Close, aux_window),
    ]);
    // The Settings window's own keys; its Escape is deeper than the frame's and wins.
    cx.bind_keys([
        KeyBinding::new("escape", settings::Escape, Some(SETTINGS_WINDOW)),
        KeyBinding::new("secondary-f", settings::FocusSearch, Some(SETTINGS_WINDOW)),
        KeyBinding::new("up", settings::SectionPrevious, Some(SETTINGS_SECTIONS)),
        KeyBinding::new("down", settings::SectionNext, Some(SETTINGS_SECTIONS)),
        KeyBinding::new("left", settings::Previous, Some(SETTINGS_SEGMENTS)),
        KeyBinding::new("right", settings::Next, Some(SETTINGS_SEGMENTS)),
    ]);
    // Inside the panel the arrow keys still move the selection of the list.
    cx.bind_keys([
        KeyBinding::new("backspace", space_map::ZoomOut, Some(SPACE_MAP)),
        KeyBinding::new("enter", space_map::OpenInList, Some(SPACE_MAP)),
    ]);
    let panel = Some(QUICK_LOOK);
    cx.bind_keys([
        KeyBinding::new("escape", quick_look::Escape, panel),
        // Space closes from anywhere in the panel, a focused button included. A text field inside
        // the panel (the bytes view's "Go to byte") must bind Space in its own, deeper context.
        KeyBinding::new("space", quick_look::Space, panel),
        KeyBinding::new("up", quick_look::PreviousFile, panel),
        KeyBinding::new("down", quick_look::NextFile, panel),
        KeyBinding::new("home", quick_look::FirstFile, panel),
        KeyBinding::new("end", quick_look::LastFile, panel),
        KeyBinding::new("pageup", quick_look::ScrollPageUp, panel),
        KeyBinding::new("pagedown", quick_look::ScrollPageDown, panel),
        KeyBinding::new("left", quick_look::ScrollLeft, panel),
        KeyBinding::new("right", quick_look::ScrollRight, panel),
        KeyBinding::new("i", quick_look::FullDetails, panel),
        KeyBinding::new("k", quick_look::PlayPause, panel),
        KeyBinding::new("m", quick_look::ToggleMute, panel),
        KeyBinding::new(".", quick_look::StepFrame, panel),
        KeyBinding::new(",", quick_look::StepFrameBack, panel),
        KeyBinding::new("secondary-f", quick_look::PdfFind, panel),
        KeyBinding::new("secondary-=", quick_look::PdfZoomIn, panel),
        KeyBinding::new("secondary-+", quick_look::PdfZoomIn, panel),
        KeyBinding::new("secondary--", quick_look::PdfZoomOut, panel),
        KeyBinding::new("secondary-0", quick_look::PdfFitWidth, panel),
        // Plain keys too: the panel's text fields bind their own contexts, so typing is safe.
        KeyBinding::new("=", quick_look::PdfZoomIn, panel),
        KeyBinding::new("+", quick_look::PdfZoomIn, panel),
        KeyBinding::new("-", quick_look::PdfZoomOut, panel),
        KeyBinding::new("0", quick_look::PdfFitWidth, panel),
        KeyBinding::new("p", quick_look::PdfFitPage, panel),
        KeyBinding::new("s", quick_look::PdfSidebar, panel),
        // The text preview's selection (Y4 U4); the bytes grid and the text fields are deeper.
        KeyBinding::new("secondary-c", quick_look::CopyText, panel),
        KeyBinding::new("secondary-a", quick_look::SelectAllText, panel),
    ]);
    let side_text = Some(DETAILS_TEXT);
    cx.bind_keys([
        KeyBinding::new("secondary-c", quick_look::CopyText, side_text),
        KeyBinding::new("secondary-a", quick_look::SelectAllText, side_text),
    ]);
    cx.bind_keys([KeyBinding::new("escape", pdf::Close, Some(COMPRESS_SHEET))]);
    cx.bind_keys([KeyBinding::new("escape", pdf::Close, Some(UNLOCK_SHEET))]);
    let unlock_input = Some(UNLOCK_INPUT);
    cx.bind_keys([
        KeyBinding::new("enter", pdf::Confirm, unlock_input),
        KeyBinding::new("escape", pdf::Close, unlock_input),
        KeyBinding::new("down", unlock::NextField, unlock_input),
        KeyBinding::new("up", unlock::PreviousField, unlock_input),
    ]);
    leave_to_field(cx, UNLOCK_INPUT, &[EDIT_KEYS, &["space"]]);
    let pdf_input = Some(PDF_INPUT);
    cx.bind_keys([
        KeyBinding::new("enter", pdf::Confirm, pdf_input),
        KeyBinding::new("shift-enter", pdf::Previous, pdf_input),
        KeyBinding::new("escape", pdf::Close, pdf_input),
    ]);
    leave_to_field(cx, PDF_INPUT, &[EDIT_KEYS, PANEL_KEYS]);
    // The bytes grid: deeper than the panel, so its arrows win there.
    let grid = Some(BYTES_GRID);
    cx.bind_keys([
        KeyBinding::new("left", bytes::Left, grid),
        KeyBinding::new("right", bytes::Right, grid),
        KeyBinding::new("up", bytes::Up, grid),
        KeyBinding::new("down", bytes::Down, grid),
        KeyBinding::new("shift-left", bytes::ExtendLeft, grid),
        KeyBinding::new("shift-right", bytes::ExtendRight, grid),
        KeyBinding::new("shift-up", bytes::ExtendUp, grid),
        KeyBinding::new("shift-down", bytes::ExtendDown, grid),
        KeyBinding::new("pageup", bytes::PageUp, grid),
        KeyBinding::new("pagedown", bytes::PageDown, grid),
        KeyBinding::new("home", bytes::Start, grid),
        KeyBinding::new("end", bytes::End, grid),
        KeyBinding::new("secondary-c", bytes::Copy, grid),
        KeyBinding::new("secondary-shift-c", bytes::CopyHex, grid),
        KeyBinding::new("secondary-alt-c", bytes::CopyCArray, grid),
        KeyBinding::new("secondary-shift-b", bytes::CopyBase64, grid),
        KeyBinding::new("secondary-shift-t", bytes::CopyText, grid),
        KeyBinding::new("secondary-f", bytes::Find, grid),
        KeyBinding::new("f3", bytes::FindNext, grid),
        KeyBinding::new("shift-f3", bytes::FindPrevious, grid),
    ]);
    let find = Some(BYTES_FIND);
    cx.bind_keys([
        KeyBinding::new("enter", bytes::FindNext, find),
        KeyBinding::new("shift-enter", bytes::FindPrevious, find),
        KeyBinding::new("f3", bytes::FindNext, find),
        KeyBinding::new("shift-f3", bytes::FindPrevious, find),
        KeyBinding::new("escape", bytes::FindClose, find),
        KeyBinding::new("alt-h", bytes::FindMode, find),
    ]);
    leave_to_field(cx, BYTES_FIND, &[EDIT_KEYS, PANEL_KEYS]);
    let go_to = Some(BYTES_GO_TO);
    cx.bind_keys([
        KeyBinding::new("enter", bytes::GoToConfirm, go_to),
        KeyBinding::new("escape", bytes::GoToClose, go_to),
    ]);
    leave_to_field(cx, BYTES_GO_TO, &[EDIT_KEYS, PANEL_KEYS]);
    // Escape in the list leaves a search. The field has its own Escape in its own context; the
    // two never meet because only one of them holds focus.
    cx.bind_keys([KeyBinding::new("escape", LeaveSearch, list)]);
    // The name bar shares the list's focus; its keys come after the list's so they win.
    let bar = Some(NAME_BAR);
    cx.bind_keys([
        KeyBinding::new("backspace", name_bar::Backspace, bar),
        KeyBinding::new("ctrl-backspace", name_bar::DeleteWord, bar),
        KeyBinding::new("alt-backspace", name_bar::DeleteWord, bar),
        KeyBinding::new("escape", name_bar::Clear, bar),
        KeyBinding::new("enter", name_bar::Commit, bar),
    ]);
    // The Select bar's copy, paste and caret keys are its own. The Filter bar stays open while
    // the files are worked on, so there they remain the list's.
    leave_to_field(cx, NAME_SELECT, &[EDIT_KEYS]);
    // Backspace stays the palette's own action.
    leave_to_field(cx, PALETTE, &[CARET_KEYS]);
    let palette_keys = Some(PALETTE);
    cx.bind_keys([
        KeyBinding::new("up", palette::Previous, palette_keys),
        KeyBinding::new("down", palette::Next, palette_keys),
        KeyBinding::new("ctrl-p", palette::Previous, palette_keys),
        KeyBinding::new("ctrl-n", palette::Next, palette_keys),
        KeyBinding::new("enter", palette::Run, palette_keys),
        KeyBinding::new("escape", palette::Close, palette_keys),
        KeyBinding::new("backspace", palette::Backspace, palette_keys),
        KeyBinding::new("ctrl-backspace", palette::DeleteWord, palette_keys),
        KeyBinding::new("alt-backspace", palette::DeleteWord, palette_keys),
    ]);
    use search_field as field;
    let field_context = Some(SEARCH_FIELD);
    cx.bind_keys([
        KeyBinding::new("left", field::Left, field_context),
        KeyBinding::new("right", field::Right, field_context),
        KeyBinding::new("shift-left", field::SelectLeft, field_context),
        KeyBinding::new("shift-right", field::SelectRight, field_context),
        KeyBinding::new("home", field::Home, field_context),
        KeyBinding::new("end", field::End, field_context),
        KeyBinding::new("shift-home", field::SelectHome, field_context),
        KeyBinding::new("shift-end", field::SelectEnd, field_context),
        KeyBinding::new("backspace", field::Backspace, field_context),
        KeyBinding::new("delete", field::Delete, field_context),
        KeyBinding::new("secondary-a", field::SelectAll, field_context),
        KeyBinding::new("secondary-c", field::Copy, field_context),
        KeyBinding::new("secondary-x", field::Cut, field_context),
        KeyBinding::new("secondary-v", field::Paste, field_context),
        KeyBinding::new("escape", field::Escape, field_context),
        KeyBinding::new("down", field::ToList, field_context),
        KeyBinding::new("enter", field::ToList, field_context),
        KeyBinding::new("menu", menu::Open, field_context),
        KeyBinding::new("shift-f10", menu::Open, field_context),
        // While the suggestion list is open (the field's context then also says `Suggesting`).
        KeyBinding::new(
            "down",
            field::SuggestionNext,
            Some("SearchField && Suggesting"),
        ),
        KeyBinding::new(
            "up",
            field::SuggestionPrevious,
            Some("SearchField && Suggesting"),
        ),
        KeyBinding::new(
            "tab",
            field::AcceptSuggestion,
            Some("SearchField && Suggesting"),
        ),
        KeyBinding::new(
            "enter",
            field::ConfirmSuggestion,
            Some("SearchField && Suggesting"),
        ),
        KeyBinding::new(
            "escape",
            field::DismissSuggestions,
            Some("SearchField && Suggesting"),
        ),
    ]);
    let menu_context = Some(MENU);
    cx.bind_keys([
        KeyBinding::new("up", menu::SelectPrevious, menu_context),
        KeyBinding::new("down", menu::SelectNext, menu_context),
        KeyBinding::new("home", menu::SelectFirst, menu_context),
        KeyBinding::new("end", menu::SelectLast, menu_context),
        KeyBinding::new("left", menu::CloseSubmenu, menu_context),
        KeyBinding::new("right", menu::OpenSubmenu, menu_context),
        KeyBinding::new("enter", menu::Confirm, menu_context),
        KeyBinding::new("space", menu::Confirm, menu_context),
        KeyBinding::new("escape", menu::Close, menu_context),
        KeyBinding::new("tab", menu::FocusNext, menu_context),
        KeyBinding::new("shift-tab", menu::FocusPrev, menu_context),
    ]);
    // The fork question above the footer and the panel of a copy's details close on Escape.
    cx.bind_keys([
        KeyBinding::new("escape", transfers::CancelAsk, Some(COPY_STRIP)),
        KeyBinding::new("escape", transfers::CloseDetails, Some(COPY_DETAILS)),
    ]);
    cx.bind_keys([KeyBinding::new("enter", Press, Some(QUICK_LOOK_BUTTON))]);
    let button = Some(BUTTON);
    cx.bind_keys([
        KeyBinding::new("enter", Press, button),
        KeyBinding::new("space", Press, button),
    ]);
}

#[cfg(test)]
mod tests {
    use gpui::{KeyContext, Keystroke, TestAppContext};

    use super::*;

    /// The panel's one-letter keys and the clipboard keys must reach the listener of a field
    /// inside Quick Look: no binding, the panel's included, may take them.
    #[gpui::test]
    fn fields_in_quick_look_keep_their_keys(cx: &mut TestAppContext) {
        cx.update(init);
        let keymap = cx.update(|cx| cx.key_bindings());
        let keymap = keymap.borrow();
        for field in [BYTES_FIND, BYTES_GO_TO, PDF_INPUT] {
            let contexts = [QUICK_LOOK, field].map(|name| {
                KeyContext::parse(name).unwrap_or_else(|error| panic!("{name}: {error}"))
            });
            for key in [
                "k",
                "0",
                "space",
                "secondary-c",
                "secondary-x",
                "secondary-v",
            ] {
                let typed = Keystroke::parse(key).unwrap_or_else(|error| panic!("{key}: {error}"));
                let (bound, _) = keymap.bindings_for_input(&[typed], &contexts);
                assert!(bound.is_empty(), "{key} in {field}: {bound:?}");
            }
        }
    }

    /// The same for the clipboard keys in the other fields, each under the contexts around it.
    /// A field with no context of its own is listed by the window it is in.
    #[gpui::test]
    fn every_field_keeps_the_clipboard_keys(cx: &mut TestAppContext) {
        cx.update(init);
        let keymap = cx.update(|cx| cx.key_bindings());
        let keymap = keymap.borrow();
        let fields: &[&[&str]] = &[
            &[COMPRESS_SHEET, RENAMING],
            &[COMPRESS_SHEET, PDF_INPUT],
            &[PDF_INPUT],
            &[UNLOCK_SHEET, UNLOCK_INPUT],
            &[PROPERTIES, RENAMING],
            &[SIDEBAR, RENAMING],
            &[SETTINGS_WINDOW],
            &["FileList NameBar NameSelect"],
        ];
        for field in fields {
            let contexts: Vec<_> = field
                .iter()
                .map(|name| {
                    KeyContext::parse(name).unwrap_or_else(|error| panic!("{name}: {error}"))
                })
                .collect();
            for key in ["secondary-a", "secondary-c", "secondary-x", "secondary-v"] {
                let typed = Keystroke::parse(key).unwrap_or_else(|error| panic!("{key}: {error}"));
                let (bound, _) = keymap.bindings_for_input(&[typed], &contexts);
                // A renaming field's own edit actions are fine; anything else takes the key.
                let others: Vec<_> = bound
                    .iter()
                    .filter(|b| !b.action().name().starts_with("host_ops::Edit"))
                    .collect();
                assert!(others.is_empty(), "{key} in {field:?}: {others:?}");
            }
        }
    }
}
