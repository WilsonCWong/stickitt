# Development

## Building

Requires [Rust](https://rustup.rs) 1.85 or later.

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

## Linux

Building needs Rust, a C compiler, and on Linux the ALSA development headers
(`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora) for inline audio; the X11
libraries are loaded at run time. The platform code is in `linux.rs` and `linux/`:

- `bus.rs` is a small D-Bus client, and `session.rs` the one thread that waits on it, for the
  tray (`tray.rs`), shortcuts and dark mode (`portal.rs`) and KDE's desktops (`kwin.rs`).
- `hypr.rs` talks to Hyprland's socket, and `keys.rs` grabs shortcuts on X11.

To keep the app small, nothing there polls, and toolkits and async runtimes stay out.

`python3 scripts/test-linux.py` runs the app in a nested, disposable KWin session with a private
D-Bus: editing, MCP edits, the tray menu, clipboard, window modes, desktops, theme and reminder
sounds. It needs `kwin_wayland`, `dbus-run-session`, `xdotool`, `wl-copy` and Python's GObject
and Xlib modules, and never touches your own notes. `python3 scripts/test-linux-package.py`
checks the installer in a temporary folder.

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
`scripts/measure.sh` (macOS, Linux) report startup time, memory and idle CPU with it.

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
