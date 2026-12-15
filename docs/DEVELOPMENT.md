# Development

## Building

Requires [Rust](https://rustup.rs) 1.89 or later.

```sh
cargo run --release          # build and start
cargo test                   # tests
cargo clippy --all-targets   # lints (CI treats warnings as errors)
cargo fmt --all              # formatting (CI checks it)
```

`--db <file>` and `--config <file>` run a copy on its own notes and settings, beside your real
ones (each database gets its own running copy).

## Packaging

As the release workflow builds them:

```sh
bash scripts/package-macos.sh       # dist/Stick-itt-<version>-macos.dmg and .zip (universal)
pwsh scripts/package-windows.ps1    # dist/Stick-itt-<version>-windows-setup.exe, -portable.zip and -portable.exe
bash scripts/package-linux.sh       # dist/Stick-itt-<version>-linux-<arch>.tar.gz and checksum
```

The portable `.zip` is the app with `portable.txt` next to it, which makes it keep its notes and
settings in `data` beside itself. The Windows installer needs [Inno Setup 6](https://jrsoftware.org/isinfo.php). To test packaging
without publishing, run the **Release** workflow by hand from the Actions tab; it keeps the files
as workflow artifacts.

## Linux desktop checks

`python3 scripts/test-linux.py` starts a disposable nested KWin/XWayland desktop and a private
D-Bus session. It exercises editing, persistence/relaunch, actual exported GTK tray menus,
window modes, transparent input regions, clipboard, workspaces, themes and reminder sound
fallback. It also checks that headless MCP edits reach the running GUI through the instance
socket, including when the database is addressed by a symlink. The permission portal is
simulated; its real permission dialog still belongs to your desktop. Dependencies:
`kwin_wayland`, `dbus-run-session`, `xdotool`, `wl-copy`, `wl-paste` and Python
GObject/Xlib (Pillow additionally saves a picture of the test note). Logs, a test database and
the verification result are kept in the printed temporary directory. It never edits your own
notes or workspaces and never plays audio on your speakers.

`python3 scripts/test-linux-package.py` checks installation, reinstalling and launching the
desktop entry from a temporary prefix containing spaces and special characters. It needs
Python GObject and `desktop-file-validate`. Neither test installs into your normal user prefix.

## Pictures and icons

The README's pictures are rendered by the app from demo notes, in light and dark:

```sh
cargo run --release -- --shots docs/images                                  # all of them (~30 s)
STICKIT_SHOTS=note-menu,dock cargo run --release -- --shots docs/images     # just these scenes
```

Windows appear while it runs, then it quits; your own notes aren't touched. Icons for every
platform are generated from `assets/icon.png` (1024×1024) with `python scripts/make-icons.py`.

## Performance

`stickit --bench 30 [--big]` opens sample notes in memory. `scripts/measure.ps1` (Windows) and
`scripts/measure.sh` (macOS) report startup time, memory and idle CPU with it.

## Debugging

- `STICKIT_DEBUG=1` prints the dock's and notes' pointer and window events.
- A crash appends its message to `stickit.log` in the data folder.
- `stickit mcp` speaks JSON-RPC on stdin/stdout, one message per line, so it can be tried by hand:
  send `{"jsonrpc":"2.0","id":1,"method":"tools/list"}` after an `initialize` request.

## Releasing

1. Update `version` in `Cargo.toml` and commit.
2. Tag and push: `git tag v0.1.2 && git push origin v0.1.2`.

The release workflow runs CI, builds the macOS app and the Windows installer and portable
builds, publishes a GitHub release with checksums, and updates the cask in
[shiv122/homebrew-tap](https://github.com/shiv122/homebrew-tap). The cask update needs a
`HOMEBREW_TAP_TOKEN` repository secret with write access to the tap.
