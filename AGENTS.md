# AGENTS.md

Stick-itt: tiny native sticky notes for Windows and macOS. One Rust binary, no web view and no
GUI toolkit: every window is a winit window painted by hand into a pixel buffer with
softbuffer + tiny-skia + cosmic-text. Notes live in SQLite; settings live in a generated INI file.

User-facing behavior, every setting key and the shortcut list live in [README.md](README.md).
Read it before changing anything users can see; do not copy its tables here.

Supported targets: Windows x64 and macOS 11+. CI builds and tests only those two; platform
fallbacks elsewhere keep the code compiling but are not a supported runtime. MSRV is 1.85,
edition 2021.

## Commands

```sh
cargo run --release                  # start the app against real user data
cargo test --locked                  # unit tests (CI)
cargo clippy --all-targets --locked -- -D warnings   # CI treats warnings as errors
cargo fmt --all --check              # CI; `cargo fmt --all` fixes
cargo test --locked config::         # narrow a test run by module, e.g. markdown::, reminder::
```

- Debug builds deliberately use `opt-level = 1` (and 2 for dependencies); per-pixel loops are
  unusably slow unoptimized. Judge startup, CPU and memory in `--release`.
- Development entry points, all documented in the README's "Building from source":
  - `cargo run --release -- --bench 30 [--big]`: sample notes, in-memory store, no single-instance
    guard; for performance work.
  - `cargo run --release -- --shots docs/images`: renders the README screenshots from demo notes,
    light and dark, then exits. Edit `src/app/shots.rs`, not the PNGs.
  - `--db PATH` / `--config PATH`: isolate a run from real data.
  - `STICKIT_DEBUG=1`: pointer and window event tracing; `STICKIT_TRACE=FILE`: paint timings.
- Packaging: `pwsh scripts/package-windows.ps1` (Inno Setup 6 for the installer) and
  `bash scripts/package-macos.sh` (universal, needs both Rust targets).

## Code map

Paths are under `crates/stickit/`.

| File | Responsibility |
|---|---|
| `src/main.rs` | CLI parsing, data-dir migration (`Stick-it` → `Stick-itt`), panic log, SQLite/config/instance bootstrap, winit event loop and OS event proxies. |
| `src/app.rs` | Event-loop glue and the only owner of state: notes, dock, tray, toast, profiles, visibility, hotkeys, save debounce, config reload. Dispatches every `Cmd`, `DockCmd`, `TrayCmd` and global action. |
| `src/app/shots.rs` | `--shots` scene staging and frame capture. |
| `src/note.rs` | A note window: tab strip and per-tab documents, markdown-aware text layout, caret/selection, hit testing, menus/popovers, compact view, reminders ringing, painting. Largest module; keep layout and paint separate from `handle`. |
| `src/dock.rs` | The edge dock window: tab/trigger geometry, cards in compact/detailed/icon views, magnification, search, context menu, profiles/lists/trash UI. |
| `src/editor.rs` | Plain-text document model (`Doc`): UTF-8 byte offsets on char boundaries, selection, undo/redo coalescing, IME. |
| `src/markdown.rs` | Source-preserving markdown styling to per-byte bit flags and merged runs; line info; table cell/pipe parsing. |
| `src/table.rs` | Table grid geometry and cell navigation/edits; notes stay plain markdown. |
| `src/reminder.rs` | Inline `@` reminder parsing, next-due calculation and repeat handling. |
| `src/store.rs` | SQLite schema, migrations, notes/lists/profiles/trash/settings queries, batched save transaction. |
| `src/config.rs` | `Config` structs, the `SETTINGS` table that drives parsing and rendering, shortcuts, validation/clamping, legacy-file migration. |
| `src/surface.rs` | Window pixel surfaces: layered `UpdateLayeredWindow` on Windows, Core Animation layer on macOS, opaque softbuffer elsewhere. Handles alpha, click-through and z-order. |
| `src/gfx.rs` | Drawing primitives and text helpers over premultiplied BGRA buffers. |
| `src/theme.rs` | Notion-like palette, light/dark appearance, note colors and custom hues. |
| `src/motion.rs` | Analytic spring animations; frame-rate independent presets. |
| `src/input.rs`, `src/desktops.rs`, `src/instance.rs`, `src/tray.rs`, `src/toast.rs`, `src/popover.rs`, `src/chime.rs` | OS input state, virtual desktops/Spaces, single instance per DB, tray menu, undo toast, emoji/block pickers, reminder sound. |

## Execution model

- One winit `ApplicationHandler` (`App`). Each note, the dock and the toast are separate native
  windows; each widget handles its own `WindowEvent` and returns a command enum to the app.
  New cross-window behavior belongs in the enum plus `App`'s dispatcher, not in a widget reaching
  into another window.
- `about_to_wait` does all timer work: reminders, animations, deferred saves, config polling,
  screenshot scenes and repaint pacing. `Note::tick` / `Dock::tick` return the next `Instant`
  they need (`Option<Instant>`), and the loop sleeps in `ControlFlow::WaitUntil` until the
  earliest one. Animations are springs ticked by the loop; add no threads, sleeps or async
  runtime for UI timing.
- Painting is on demand. State changes set `needs_paint = true`; the app paints at most once per
  display frame. Setting a note's persistent fields (text, color, mode, list, icon, reminder,
  view, size) also sets `dirty = true` so the 400 ms debounced save runs.
- When idle, `trim_idle` frees pixel buffers and trims text caches. Keep the idle path free of
  wakeups unless a reminder, caret blink or animation needs one.

## Rendering invariants

- The Windows/macOS painting buffers are **premultiplied B,G,R,A** bytes. `gfx` swaps red and blue
  when handing colors to tiny-skia (which writes R,G,B,A) so rendering happens in place; use
  `gfx` helpers and `theme::Rgb`, and leave channel order alone. Transparent pixels are
  click-through on Windows.
- `surface::ALPHA` is true only on Windows/macOS. Where alpha composites, notes draw their own
  soft shadow and reserve `MARGIN` inside the window; elsewhere the buffer is opaque. A layout
  change that assumes margins must respect this split.
- Sizes in `stickit.ini` and note records are logical pixels; window positions from winit are
  physical pixels. Multiply/divide by the window scale factor at the boundary, as `Note` does;
  never store a physical value in a logical field.
- Paint through `Surface::paint(width, height, opacity, |data| …)`. Paint once before showing a
  window so it never flashes. Do not allocate per glyph or per frame in paint loops; use the
  measured-layout and cell-width caches already present.

## Persistence

- App data lives in `%APPDATA%\Stick-itt\` (Windows) or
  `~/Library/Application Support/Stick-itt/` (macOS): `stickit.db`, `stickit.ini`, `stickit.log`.
- SQLite is the source of truth for notes. `SCHEMA_VERSION` is currently 6; migrations are
  append-only `if version < N` blocks in `Store::init`. Each note's texts live in the `tabs` table
  (`note_id`, `position`, `body`); `notes.body` and `notes.active_tab` mirror the active tab so an
  older build can still open the note. Update the `SELECT`, `save_all` parameters, `NoteRecord`,
  `Note::record` and `Note::open` together.
- `Config` is generated from the `SETTINGS` table. Parsing, rendering, clamping, comments,
  defaults and legacy migration all read that table, so add a setting as one table row (plus a
  struct field) rather than hand-writing INI parsing. Unknown/invalid values keep the default.
- Saves are debounced; `App::flush` writes dirty notes in one transaction, and `exiting` flushes
  once more. Keep the DB `desktop` column's `COALESCE` semantics: an invisible window must not
  erase its last known desktop.

## Recipes

**Add a setting**
1. Add the field to the relevant struct in `config.rs` and to that struct's `Default` impl.
2. Add a `Setting` row to `SETTINGS` (or a `num_setting!` row) with section, key, `doc`, getter
   and setter. Rows render in table order within a section. Add the section to `SECTIONS` if new.
3. If the setting is a new named enum/choice, accept tolerant spellings in the setter and use
   the existing `*::from_name`/`*::name` pattern.
4. Update the matching table in README.md.
5. Verify round-trip with `cargo test --locked config::`; the generated-file and legacy-layout
   tests catch missing table/section entries.

**Add a persisted note field**
1. Bump `SCHEMA_VERSION` and add an `if version < N { ALTER TABLE … }` block in `Store::init`.
2. Extend `NoteRecord`, the `SELECT` in `Store::notes_where`, `Store::insert` if it is set on
   creation, and `Store::save_all`'s statement and params.
3. Read it in `Note::open`, write it in `Note::record`, and set `dirty` from the code that
   mutates it.
4. Add a store round-trip test.

**Add a note or dock command**
1. Add a variant to `note::Cmd` or `dock::DockCmd`.
2. Return it from the widget's event handler (or `tick`/`pending` for deferred work).
3. Handle it in `App::run` or `App::run_dock`. Set `dirty`, `needs_paint`, `dock_stale` or
   `tray_stale` as the change requires; hidden notes are still alive in `App::notes`.

**Add a shortcut**
1. Add a line to `actions!(GlobalAction { … })` or `actions!(NoteAction { … })` in `config.rs`
   (key, default binding, description); parsing and the generated INI pick it up automatically.
2. Dispatch the new action in `App::run_global` or in `Note`'s `NoteAction` match.
3. Update the shortcut table in README.md if the default changes.

**Change platform behavior**
Implement it in the `cfg` module with a no-op fallback for other targets (`input`, `desktops`,
`instance`, `surface`, `chime` follow this pattern). Keep `unsafe` confined to those thin
platform shims; CI does not compile them on Linux.

## Conventions

- `rustfmt.toml`: max width 120, `use_small_heuristics = "Max"`. Run `cargo fmt --all`; CI fails
  on formatting.
- Module-level `//!` docs explain the module's role and important invariants. Comments explain
  *why* (platform quirks, geometric constraints, product tradeoffs), not what the next line does.
- Runtime resource failures (no tray, no hotkey, no clipboard, bad config value) degrade
  gracefully with `eprintln!("stickit: …")` and leave the app running. `panic = "abort"` in
  release, so panics are not a control-flow tool.
- Markdown is edited as source: characters are dimmed/styled, never hidden. Keep offsets as
  UTF-8 byte indices and maintain the "always on a char boundary" invariant in `editor`/`note`.
- Tests are inline `#[cfg(test)] mod tests` at the bottom of the module, mostly pure logic:
  markdown flags, reminder parsing, undo, config round-trips, table grids, store
  round-trips against `Store::in_memory()`. There is no GUI test harness; verify rendering and
  interaction by running the app or the relevant `--shots` scene.
- Add dependencies sparingly; the app's selling point is a tiny, instant native binary.
- Every user-visible change (feature, shortcut, setting, default) needs its README table or
  prose updated. Screenshot changes are regenerated with `--shots`, never hand-edited.

## Before finishing

Run, after the last edit:

```sh
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

For compute/rendering changes, also measure with `--bench` and check idle CPU with
`scripts/measure.ps1` (Windows) or `scripts/measure.sh` (macOS). For UI changes, run the
release build and exercise the changed surface; `--shots` is the only non-interactive visual
check.

Releasing: bump the workspace `version` in the root `Cargo.toml`, commit, then push a matching
`v<version>` tag. The Release workflow runs CI, builds the macOS universal `.dmg`/`.zip` and the
Windows installer/portable `.exe`, publishes checksums, and updates the Homebrew cask.
