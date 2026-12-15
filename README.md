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

Every note is a native window drawn in Rust, with no browser engine inside. The event loop
sleeps when idle.

- **Write in Markdown** that formats as you type, with to-dos, tables, colours and callouts.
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

### Linux

**Linux** (X11, or a Wayland desktop with XWayland): build and package locally using the
instructions below. Extract `Stick-itt-<version>-linux-<arch>.tar.gz`, then run
`python3 install.py` inside it. This installs into `~/.local` and adds a desktop-menu entry;
`./stickit` also runs directly from the extracted folder. Installation does not enable autostart.

The note windows use X11/XWayland because the current window model needs absolute placement,
hiding and stacking. **This is not a pure Wayland client.** On Wayland, global shortcuts go
through the desktop's GlobalShortcuts portal, which may ask you to approve them. The desktop's
choice takes precedence over suggested INI bindings. If the portal is missing, X11 shortcuts
are attempted with an explicit warning; a desktop can limit their reach outside X11 apps.
The clipboard prefers native Wayland data-control when supported, otherwise X11/XWayland.
Screen-share exclusion is currently available only on Windows and macOS.
Per-desktop notes, moving notes between desktops and the dock on every desktop use EWMH.
On KDE/Wayland a temporary KWin script supplies the real workspace IDs (current KWin no
longer exposes them through XWayland). It handles only windows with this application's PID
and class, uses change signals rather than polling, and unloads when Stick-itt quits.
The notification area needs an AppIndicator/StatusNotifier host; the dock remains available
on desktops without one. Linux reminder sounds use the desktop theme through
`canberra-gtk-play`, with a bundled chime as fallback through `pw-play`, `paplay` or `aplay`.

For development on **Arch/CachyOS**:

```sh
sudo pacman -S --needed base-devel pkgconf gtk3 libayatana-appindicator libxkbcommon libx11 xorg-xwayland libcanberra
# On KDE/Wayland, also use xdg-desktop-portal and xdg-desktop-portal-kde.
cargo run --release
```

On **Debian/Ubuntu**, the build dependencies are `build-essential pkg-config libgtk-3-dev
libayatana-appindicator3-dev libx11-dev libxkbcommon-dev`; use `xwayland`, your desktop's portal
backend and `libcanberra-gtk3-module`/`libcanberra-gtk3-0` for desktop integration. A local
binary requires compatible glibc/system libraries: build on the oldest distribution you intend
to support. A package built on a rolling distribution is not a universal Linux binary.

<details>
<summary>The first launch asks for confirmation</summary>

Releases aren't code-signed with a paid certificate yet. On Windows, SmartScreen may ask you to
confirm. On macOS, the Homebrew cask takes care of it; from the `.dmg`, open
**System Settings → Privacy & Security** and click **Open Anyway** (or run
`xattr -dr com.apple.quarantine /Applications/Stick-itt.app`).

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

**Tables** are grids you edit in place: <kbd>Tab</kbd> moves between cells, and the handles on
a row or column insert, move, align and delete. Pick **Table** in the <kbd>/</kbd> menu to
start one.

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
back, or its bin to delete it. Going back can itself be undone with <kbd>Ctrl</kbd>+<kbd>Z</kbd>. **Compact view** folds a note to a single line with
its icon, title and to-do count. Deleted notes go to the trash, with an **Undo** button for a
few seconds.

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
up, or start typing to search. Drag the dock to either edge; <kbd>Ctrl</kbd>+scroll resizes it.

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
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd> | New note | <kbd>Ctrl</kbd>+<kbd>R</kbd> | Reminder |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> | Clipboard to a note | <kbd>Ctrl</kbd>+<kbd>T</kbd> | Window mode |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>D</kbd> | Open the dock | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> | Compact view |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>H</kbd> | Hide or show notes | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd> | Highlight |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd> | Next profile | <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Tick a to-do |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>,</kbd> | Settings | <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>D</kbd> | Hide / delete |

Every shortcut can be changed or turned off; [all of them](docs/SETTINGS.md#shortcuts).

## AI agents (MCP)

AI agents such as Claude, Cursor or Claude Code can list, search, read, create and edit your
notes through the [Model Context Protocol](https://modelcontextprotocol.io). An open note
updates in front of you, its earlier text goes to its History, and <kbd>Ctrl</kbd>+<kbd>Z</kbd>
undoes the change.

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

See [every setting](docs/SETTINGS.md). Some worth knowing: `hide_from_screen_share` keeps notes
out of screen shares and screenshots, `[notes.fade]` fades notes you aren't using, and
`list_headers` changes how lists look in the dock.

## Privacy

Stick-itt makes no network connections and has no account. Your notes are one SQLite file,
`stickit.db`, next to the settings: in `%APPDATA%\Stick-itt` on Windows and
`~/Library/Application Support/Stick-itt` on macOS and
`~/.local/share/Stick-itt` on Linux. The portable version keeps them in `data`,
next to the app. Copy that folder to back them up.

## Development

Building, testing, packaging and releasing: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## License

[MIT](LICENSE)
