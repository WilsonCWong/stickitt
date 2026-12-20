# Settings

Stick-itt keeps every setting in one commented file, `stickit.ini`, next to your notes:

| | Folder |
|---|---|
| Windows | `%APPDATA%\Stick-itt\` |
| Windows, portable | `data\`, next to `Stick-itt.exe` |
| macOS | `~/Library/Application Support/Stick-itt/` |

Open it with **Settings…** in the dock's right-click menu or the tray menu, or with
<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>,</kbd>. Saved changes apply within a second. Sizes are in
pixels at 100% display scaling. A value that can't be read keeps its default, and new settings
are added to the file when you update Stick-itt (the old file is kept as `stickit.ini.bak`).

- [General](#general) · [Notes](#notes) · [Compact view](#compact-view) · [Fading](#fading)
- [Audio](#audio) · [Dock](#dock) · [Reminders](#reminders) · [Desktops](#desktops) · [AI agents](#ai-agents)
- [Shortcuts](#shortcuts)

## General

`[general]`

| Setting | Default | |
|---|---|---|
| `theme` | `auto` | `auto` follows the system; `light` or `dark` |
| `tray_icon` | `true` | An icon in the notification area (menu bar) with a quick menu |
| `hide_taskbar` | `false` | Windows: keep notes out of the taskbar; they then show on every virtual desktop |
| `confirm_delete` | `true` | **Delete note** asks for a second click |
| `paste_paths_as_links` | `true` | Pasting a file or folder path turns it into a link to it |
| `file_manager` | `default` | Windows: app folder links open in: `default` (File Explorer) or `onecommander` |
| `trash_days` | `30` | Days a deleted note stays in the trash |
| `undo_seconds` | `6` | How long the "Note deleted · Undo" toast stays |
| `history` | `5` | Earlier versions kept per note, `0`–`20`; `0` keeps none. A version is kept at most every five minutes of editing, the oldest go first, and lowering this drops the extras. Delete one from the History menu with its bin button. |
| `hide_from_screen_share` | `false` | Keep notes and the dock out of screen shares, recordings and screenshots; you still see them. Windows 10 2004 or later (older versions show them black). On macOS, apps using the newest capture APIs may still see them. |
| `export_folder` | `default` | Where exports go; `default` is `Documents/Stick-itt`, or `exports` next to a portable copy |

## Notes

`[notes]`

| Setting | Default | |
|---|---|---|
| `default_color` | `cycle` | Colour of new notes: `cycle`, `random`, a colour name, or a hue `0`–`359` |
| `font_family` | `auto` | Any installed family (`Segoe UI`, `Helvetica Neue`, `Inter`…); `auto` follows the system UI font |
| `font_size` | `14.5` | |
| `line_height` | `1.5` | A multiple of the font size |
| `icon_position` | `bar` | `bar`: small, in the top strip; `page`: large, above the text |
| `icon_size` | `18` | |
| `top_bar` | `38` | Height of the top strip (icon, reminder, controls) |
| `tab_bar_gap` | `0` | Extra space between the tab bar and the note (or its page icon) |
| `always_show_controls` | `false` | Keep the icon, reminder and controls along the top visible when not hovered |
| `show_tab_title` | `false` | Show the active tab's title after the icon; long titles scroll between the icon and the controls |
| `title_gap` | `10` | Space between that title and the icon or controls on either side |
| `gap` | `2` | Space between the top strip and the text |
| `padding` | `20` | Space left and right of the text |
| `bottom_padding` | `16` | |
| `radius` | `18` | Corner radius |
| `shadow` | `1` | `0` none, `2` strong |
| `cover` | `1` | The colour fading in from the top: `0` plain, `1` full |
| `opacity` | `1` | How see-through every note is, `0.05`–`1` |
| `appear_scale` | `0.97` | Size a note grows from as it appears; `1` fades only |
| `table_buttons` | `false` | **+** buttons on a table's edges to add a row or a column |
| `tab_undo` | `true` | Show the "Tab closed · Undo" toast when a tab is closed |

Colour names: yellow, pink, blue, green, purple, gray, orange, red, brown, teal, sky, indigo,
violet, rose, amber, lime, mint, slate, cobalt, grape, aqua, lavender.

## Compact view

`[notes.compact]`: a note folded to one line (⋯ → **Compact view**, or
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>).

| Setting | Default | |
|---|---|---|
| `height` | `36` | |
| `min_width` / `max_width` | `120` / `240` | Longer titles end in … |
| `font_size` / `icon_size` | `13.5` / `15` | |
| `padding` | `12` | Space at either end |
| `radius` | `12` | Capped at a full pill |
| `tint` | `0.55` | How much of the note's colour shows; `0` plain |
| `show_progress` | `true` | Show `2/5` for notes with to-dos |
| `collapse_on_blur` | `true` | An opened compact note folds back when you click elsewhere |

## Fading

`[notes.fade]`: notes you aren't using turn see-through, and come back when you point at them.
Notes you're typing in, notes with a menu open and ringing reminders never fade.

| Setting | Default | |
|---|---|---|
| `enabled` | `false` | |
| `after` | `30` | Seconds without focus or the pointer before a note fades |
| `opacity` | `0.35` | How visible a faded note stays, `0.05`–`1` |
| `which` | `on_top` | `on_top`: only always-on-top notes; `all`: every note |
| `compact` | `true` | Compact notes fade too |

## Audio

`[audio]`: inline audio players (`![Episode](song.mp3)`).

| Setting | Default | |
|---|---|---|
| `volume` | `1` | Playback volume, `0` silent to `1` full; the speaker slider in a player saves it |

## Dock

`[dock]`: where the dock sits and when it opens.

| Setting | Default | |
|---|---|---|
| `side` | `right` | `left` or `right`; dragging the dock sets it too |
| `position` | `0.5` | Along the edge: `0` top, `1` bottom; dragging the tab sets it too |
| `open_delay_ms` | `150` | How long the pointer rests on the edge before the dock opens |
| `edge_gap` | `10` | Distance from the screen edge |

`[dock.list]`: the compact and detailed list views.

| Setting | Default | |
|---|---|---|
| `width` | `264` | Card width (also <kbd>Ctrl</kbd>+scroll over the dock) |
| `card_gap` / `row_padding` | `6` / `6` | Space between cards, and inside them |
| `font_size` / `icon_size` | `13.5` / `16` | |
| `radius` | `16` | |
| `opacity` | `0.96` | `0.5`–`1` |
| `hover_push` | `26` | How far a hovered card slides out; `0` off |
| `list_headers` | `pill` | How lists are labelled when the dock shows more than one: `pill`, `card` (a note-sized card), `caption` (quiet text), `line` (the name and a rule) or `none` |

`[dock.icons]`: the icon view.

| Setting | Default | |
|---|---|---|
| `tile_size` | `34` | Also <kbd>Ctrl</kbd>+scroll over the dock |
| `tile_padding` / `tile_gap` | `10` / `8` | Space around and between tiles |
| `magnify` | `1.6` | Magnification under the pointer; `1` off |

`[dock.tab]`: the tab that peeks out while the dock is tucked away.

| Setting | Default | |
|---|---|---|
| `tab_color` | `auto` | `auto` follows light/dark, or a colour like `#4F8EF7` |
| `tab_width` / `tab_height` | `4` / `56` | |
| `tab_opacity` | `0.75` | `0` hides the tab |
| `trigger_width` / `trigger_height` | `3` / `140` | The strip on the edge that opens the dock |

## Reminders

`[reminders]`

| Setting | Default | |
|---|---|---|
| `times` | `9am, 12pm, 3pm, 6pm, 9pm` | Times offered under the reminder calendar (up to 6) |
| `soon` | `20m, 1h, 3h` | The "in …" choices (up to 4) |
| `minute_step` | `5` | Minutes the − and + buttons move the time by (`1`–`60`) |
| `sound` | `true` | A short chime when a reminder rings |

## Desktops

`[desktops]`: virtual desktops (Windows) and Spaces (macOS).

| Setting | Default | |
|---|---|---|
| `per_desktop` | `true` | Notes stay on their own desktop; `false` shows them on all |
| `dock_shows_other_desktops` | `false` | The dock also lists notes from other desktops |
| `profile_per_desktop` | `true` | Each desktop remembers its own profile |

## AI agents

`[mcp]`: what agents may do through `stickit mcp` ([setup](../README.md#ai-agents-mcp)).

| Setting | Default | |
|---|---|---|
| `read_only` | `false` | Agents can read notes but not change them |

## Shortcuts

`[shortcuts.global]` work in any app; `[shortcuts.note]` work inside a note. Write a shortcut
like `CmdOrCtrl+Alt+N` (<kbd>Ctrl</kbd> on Windows, <kbd>⌘</kbd> on macOS), or leave it empty to
turn it off.

Modifiers: `Ctrl`, `Shift`, `Alt`, `Cmd`/`Super`, `CmdOrCtrl`. Keys: `A`–`Z`, `0`–`9`,
`F1`–`F24`, `Enter`, `Tab`, `Space`, `Escape`, `Backspace`, `Delete`, `ArrowUp`/`Down`/`Left`/`Right`,
`Equal`, `Minus`, `Comma`, `Period`, `Slash`, `Backquote`, `BracketLeft`/`Right`.

| Anywhere | Default | |
|---|---|---|
| `new_note` | `CmdOrCtrl+Alt+N` | New note |
| `paste_as_note` | `CmdOrCtrl+Alt+V` | Turn the clipboard into a note |
| `toggle_notes` | `CmdOrCtrl+Alt+H` | Hide or show every note |
| `open_dock` | `CmdOrCtrl+Alt+D` | Open or tuck away the dock |
| `next_profile` | `CmdOrCtrl+Alt+P` | Next profile |
| `open_settings` | `CmdOrCtrl+Alt+Comma` | Open the settings |

| In a note | Default | |
|---|---|---|
| `new_note` | `CmdOrCtrl+N` | New note |
| `close_note` | `CmdOrCtrl+W` | Hide the note (reopen it from the dock) |
| `delete_note` | `CmdOrCtrl+D` | Move the note to the trash |
| `quit` | `CmdOrCtrl+Q` | Quit Stick-itt |
| `cycle_mode` | `CmdOrCtrl+T` | Window: normal, always on top, on the desktop |
| `pick_color` / `next_color` | `CmdOrCtrl+Shift+K` / `C` | Choose a colour / the next one |
| `pick_icon` | `CmdOrCtrl+Shift+I` | Choose an icon |
| `move_to_list` | `CmdOrCtrl+Shift+L` | Open the note menu |
| `toggle_compact` | `CmdOrCtrl+Shift+M` | Compact view |
| `toggle_todo` | `CmdOrCtrl+Enter` | Tick the to-do on this line (or make one) |
| `bold` / `italic` / `inline_code` | `CmdOrCtrl+B` / `I` / `E` | |
| `strikethrough` | `CmdOrCtrl+Shift+X` | |
| `highlight` | `CmdOrCtrl+Shift+H` | Highlight (`==text==`) |
| `add_reminder` / `clear_reminder` | `CmdOrCtrl+R` / `Shift+R` | |
| `zoom_in` / `zoom_out` / `zoom_reset` | `CmdOrCtrl+Equal` / `Minus` / `0` | Text size |
| `open_settings` | `CmdOrCtrl+Comma` | Open the settings |
