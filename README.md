<p align="center">
  <img src="assets/icon.png" alt="Stick-itt" width="112" height="112">
</p>

<h1 align="center">Stick-itt</h1>

<p align="center">
  <b>Tiny, intuitive sticky notes for Linux, Windows and macOS.</b><br>
  Native, fast, and local only: no account, no cloud.
</p>

<p align="center">
  <a href="https://github.com/shiv122/stickitt/releases/latest"><b>Download</b></a> ·
  <a href="#using-stick-itt">Guide</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#ai-agents-mcp">AI agents</a> ·
  <a href="docs/SETTINGS.md">Settings</a>
</p>

<p align="center">
  <a href="https://github.com/shiv122/stickitt/actions/workflows/ci.yml"><img src="https://github.com/shiv122/stickitt/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/shiv122/stickitt/releases"><img src="https://img.shields.io/github/v/release/shiv122/stickitt" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
</p>

https://github.com/user-attachments/assets/bf5d8cbe-f5dd-40eb-b00d-9b7fa28c3267

Every note is a native window drawn in Rust, with no browser engine inside. It starts
instantly, idles at 0% CPU and uses a few megabytes of memory.

- **Write in Markdown** that formats as you type, with to-dos, tables, colours, callouts, images and audio.
- **Tabs** in every note: add one with **+** under the top bar, close one with its ×, and scroll
  the wheel over the bar when the titles overflow.
- **Keep it in view**: always on top, pinned to the desktop, or folded to one line.
- **Find it fast** in a slim dock on the screen edge, with lists, profiles and search.
- **Reminders** to the minute that chime and glow until you deal with them.
- **Link notes** to each other, go back to **earlier versions**, **export** to Markdown.
- **Private**: notes stay on your computer, and can be hidden from screen shares.
- **AI agents** like Claude can read and edit your notes through MCP.

## Download

| | |
|---|---|
| **Windows** 10 or 11 | [Installer](https://github.com/shiv122/stickitt/releases/latest) (`-windows-setup.exe`, no admin needed), or `-windows-portable.zip`: unzip and run, and everything stays in its folder |
| **macOS** 11 or later | `brew install --cask shiv122/tap/stick-itt`, or the [`.dmg`](https://github.com/shiv122/stickitt/releases/latest) |
| **Linux** (X11, or Wayland with XWayland) | [`-linux-x86_64.tar.gz`](https://github.com/shiv122/stickitt/releases/latest): unpack it and run `python3 install.py` (installs for your user), or run `./stickit` right there |

<details>
<summary>The first launch asks for confirmation</summary>

Releases aren't code-signed with a paid certificate yet. On Windows, SmartScreen may ask you to
confirm. On macOS, the Homebrew cask takes care of it; from the `.dmg`, open
**System Settings → Privacy & Security** and click **Open Anyway** (or run
`xattr -dr com.apple.quarantine /Applications/Stick-itt.app`).

</details>

<details>
<summary>Notes on Linux desktops</summary>

Notes are X11 windows, so a Wayland desktop needs XWayland (most have it on). Nothing else has to
be installed: no GTK, no Qt.

- **Shortcuts from anywhere.** KDE and GNOME ask you to allow them the first time. On Hyprland,
  sway, niri and others, bind keys to these commands in the desktop's own settings: `stickit
  new_note`, `paste_as_note`, `toggle_notes`, `open_dock`, `next_profile`, `open_settings`. In
  Hyprland, for example:
  ```lua
  hl.bind("CTRL + ALT + N", hl.dsp.exec_cmd("stickit new_note"))
  ```
- **Hyprland** floats notes without borders and keeps each on its workspace by itself when its
  config is in Lua. It has no "always on top" or "behind windows": notes float over tiled windows.
  With an older `hyprland.conf`, add `float` and `noborder` rules for the
  class `dev.stickitt.Stickitt.*`.
- **The tray icon** needs a panel that shows them; on GNOME, that is the AppIndicator extension.
- **Reminder sounds** play through `canberra-gtk-play`, `pw-play`, `paplay` or `aplay`.
- **Hiding from screen shares** isn't available.

</details>

## Using Stick-itt

Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd> anywhere for a new note. On macOS, use
<kbd>⌘</kbd> wherever this guide says <kbd>Ctrl</kbd>.

### Writing

Notes are Markdown, formatted as you type. Type <kbd>/</kbd> for a menu of blocks, or
select text for a formatting toolbar with bold, italic, code, links and colours.

| Type | To get |
|---|---|
| `# Title`, `## Heading` | Headings |
| `- [ ] Task` | A to-do; click its box or press <kbd>Ctrl</kbd>+<kbd>Enter</kbd> |
| `- item`, `1. item` | Lists |
| `> quote`, `> 💡 tip` | A quote, or a callout box |
| `` `code` ``, ```` ``` ```` | Code |
| `==green:On track==` | A coloured badge |
| `{red: overdue}` | Coloured text |
| `[[Note title]]` | A link to another note |
| `@fri 9am` | A reminder |
| `:fire:` | 🔥 |

Every note has a tab bar under its top strip. Click **+** at the right end to add a tab; each
tab is its own Markdown document, titled by its first line. Right-click a tab and choose
**Set title…** to name it yourself; **Use first line** clears that, and a custom title also
labels the note in compact view and the dock. Click a tab to switch to it, and its
× to close it — the × is hidden while the note has only one tab. Closing a tab shows a short
**Undo** toast; turn that off with `tab_undo = false` in `[notes]`. When the tabs don't fit, put
the pointer over the bar and use the scroll wheel to move them horizontally; the **+** button
stays at the end.

Select text and a toolbar appears over it: **B**old, *I*talic, ~~S~~trikethrough, `</>` code,
🔗 link, and a colour menu with two rows, as in Notion: the text's **colour** and its
**background** (gray, brown, orange, yellow, green, blue, purple, pink, red). Each button
toggles, so it also undoes itself. It is all plain Markdown underneath: `==green:On track==` is a
background, `{red: overdue}` a text colour, and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd>
highlights the selection. Click a link to open it (<kbd>Ctrl</kbd>+click or <kbd>⌘</kbd>+click also
opens it, including while the raw Markdown is shown for editing). Pasting a link over a
selection makes it a link: `[selection](link)`. Links to files and folders work too, as
`file:///C:/path/to/file` (the Windows backslash form is accepted as well). Pasting a plain
path makes it a link automatically (`paste_paths_as_links`, on by default). A folder link opens
in File Explorer, or in OneCommander when `file_manager` says `onecommander`; a file link
opens in its default app.

Embed a picture with the usual Markdown image syntax, on a line of its own:

```
![Sunset](https://placehold.co/600x400/EEE/31343C)
![Photo](file:///C:/Users/me/Pictures/Example.png)
```

Remote `http(s)` images and local `file://` paths both work, and spaces in a Windows path can
stay unencoded. PNG, JPEG, GIF, BMP, WebP and SVG are supported, including the SVG that
`placehold.co` serves by default. A picture scales down to the note's width with its aspect
ratio intact; at 100% zoom a small picture keeps its size, and several on one line sit
side by side. The alt text is used for the tab and dock title. While an image loads its space
shows a soft placeholder, and one that fails shows a crossed-out picture. Click the line to
edit its Markdown; ordinary `[text](url)` links in the same note still open as before.

Embed audio with the same syntax, on a line of its own; an address ending in `.wav`, `.ogg`
(Vorbis), `.flac` or `.mp3` becomes a small player:

```
![Episode](https://example.com/episode.mp3)
![Song](file:///C:/Users/me/Music/Song.flac)
```

Remote `http(s)` files and local `file://` paths both work. Click the play button to start or
pause, and click or drag the progress bar to seek. The speaker icon mutes and restores the last
volume; the slider beside it sets the player volume, applies to every note and is saved globally
in `[audio] volume`. The alt text names the track and titles the tab or dock entry. Click the line
itself to edit its Markdown; ordinary `[text](url)` links, including links to audio files, still
open as before.

A quote that starts with an emoji is a callout, a soft box like Notion's: `> 💡 Ship on Friday`
(or **Callout** in the `/` menu).

**Tables** are grids you edit in place: <kbd>Tab</kbd> moves between cells, and the handles on
a row or column insert, move, align and delete. Pick **Table** in the <kbd>/</kbd> menu to
start one. `table_buttons = true` in `[notes]` adds **+** buttons on a table's bottom and right
edges for a new row or column.

**Links**: type `[[` (or choose **Link to note** in the <kbd>/</kbd> menu) and pick a note.
<kbd>Ctrl</kbd>+click a link to open that note; if none has that title yet, a new one starts.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/note-dark.png">
    <img src="docs/images/note-light.png" alt="A note with to-dos and a reminder" width="300">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/note-link-dark.png">
    <img src="docs/images/note-link-light.png" alt="Picking a note to link to" width="300">
  </picture>
</p>

### The note's controls

Hover a note to see its controls along the top.

| | |
|---|---|
| **Icon** | An emoji for the note, shown in the dock and in compact view |
| **Bell** | A reminder: pick a day on the calendar and a time (or type one), choose a repeat, then **Set** |
| **Colour** | 22 colours or any hue; new notes take turns |
| **Window** | Normal, always on top, or on the desktop behind your windows |
| **⋯** | Move to a list or desktop, compact view, **History**, **Export as Markdown**, delete |
| **×** | Hide the note; it stays in the dock |

**History** lists the note's last five versions (`history` in the settings); click one to go
back, or its bin to delete it. Going back can itself be undone with <kbd>Ctrl</kbd>+<kbd>Z</kbd>.
**Compact view** folds a note to a single line with its icon, title and to-do count. Deleted
notes go to the trash, with an **Undo** button for a few seconds.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/note-menu-dark.png">
    <img src="docs/images/note-menu-light.png" alt="The note menu" width="260">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/note-history-dark.png">
    <img src="docs/images/note-history-light.png" alt="A note's history" width="260">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/note-reminder-dark.png">
    <img src="docs/images/note-reminder-light.png" alt="The reminder menu" width="260">
  </picture>
</p>

### Reminders

Set one from the bell, with <kbd>Ctrl</kbd>+<kbd>R</kbd>, or by typing it in the note:
`@3pm`, `@in 45m`, `@tomorrow at 2pm`, `@daily 8am`, `@every mon 10am`. When it's due, the
note comes to the front with a chime and glows until you snooze it or mark it done.

### The dock

Rest the pointer on the right edge of the screen (or press
<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>D</kbd>) and every note slides out. Click one to bring it
up, or start typing to search. A note with more than one tab shows its tab count as a badge at
the end of its card. Drag the dock to either edge; <kbd>Ctrl</kbd>+scroll resizes it.

Right-click it for **profiles** (sets of lists, such as Work and Home), **lists**, the
**trash**, **Export all notes**, the view (compact, detailed or icons) and **Settings**.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dock-dark.png">
    <img src="docs/images/dock-light.png" alt="The dock" width="260">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dock-menu-dark.png">
    <img src="docs/images/dock-menu-light.png" alt="The dock's menu" width="260">
  </picture>
</p>

### Virtual desktops

Each note stays on the virtual desktop (Linux/Windows) or Space (macOS) it was made on, and the dock
is on every desktop. Pick a note from another desktop in the dock to bring it here, or send a
note elsewhere with ⋯ → **Move to desktop**.

## Shortcuts

| Anywhere | | In a note | |
|---|---|---|---|
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd> | New note | <kbd>Ctrl</kbd>+<kbd>N</kbd> | New note |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> | Clipboard to a note | <kbd>Ctrl</kbd>+<kbd>R</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> | Set / clear reminder |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>D</kbd> | Open the dock | <kbd>Ctrl</kbd>+<kbd>T</kbd> | Window mode |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>H</kbd> | Hide or show notes | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> | Compact view |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd> | Next profile | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd> | Note menu |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>,</kbd> | Settings | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> / <kbd>C</kbd> | Pick / next colour |
| | | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> | Pick an icon |
| | | <kbd>Ctrl</kbd>+<kbd>B</kbd> <kbd>I</kbd> <kbd>E</kbd>, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>X</kbd> | Bold, italic, code, strikethrough |
| | | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd> | Highlight |
| | | <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Tick a to-do |
| | | <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>Ctrl</kbd>+<kbd>D</kbd> | Hide / delete |

Every shortcut can be changed or turned off; [all of them](docs/SETTINGS.md#shortcuts).

## AI agents (MCP)

AI agents such as Claude, Cursor or Claude Code can list, search, read, create and edit your
notes through the [Model Context Protocol](https://modelcontextprotocol.io). They can also list,
read, create, update and delete the tabs inside a note. An open note updates in front of you, its
earlier text goes to its History, and <kbd>Ctrl</kbd>+<kbd>Z</kbd> undoes the change.

Add `stickit mcp` to your agent:

```sh
# Claude Code (Windows, installed with the installer)
claude mcp add stickit -- "%LOCALAPPDATA%\Programs\Stick-itt\Stick-itt.exe" mcp
# Claude Code (macOS)
claude mcp add stickit -- /Applications/Stick-itt.app/Contents/MacOS/stickit mcp
```

Other apps take the same command and `mcp` argument in their MCP settings. The agent starts it
only while it needs your notes; Stick-itt itself runs no server. To let agents read but not
change anything, set `read_only = true` under `[mcp]` in the settings.

## Settings

Everything lives in one commented file, `stickit.ini`: open it with **Settings…** in the dock
or tray menu. Changes apply as soon as you save. For example, a dock on the left with bigger
text and blue notes:

```ini
[notes]
font_size     = 16
default_color = cobalt

[dock]
side          = left
```

See [every setting](docs/SETTINGS.md). Some worth knowing: `font_family` picks any installed
font for notes, `show_tab_title` shows the active tab's title in the top strip,
`hide_from_screen_share` keeps notes out of screen shares and screenshots, `[notes.fade]` fades
notes you aren't using, and `list_headers` changes how lists look in the dock.

## Privacy

Stick-itt has no account or cloud service, and your notes are one SQLite file,
`stickit.db`, next to the settings: in `%APPDATA%\Stick-itt` on Windows,
`~/Library/Application Support/Stick-itt` on macOS and `~/.local/share/Stick-itt` on Linux.
The portable version keeps them in `data`, next to the app. Copy that folder to back them up.
Remote images and audio you embed in a note are fetched from their URLs when the note opens;
nothing else leaves your computer.

## Development

Building, testing, packaging and releasing: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## License

[MIT](LICENSE)
