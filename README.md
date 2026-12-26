# Rustrome

A desktop web browser written in Rust. It looks and behaves like Chrome, but shares no code with it: pages are rendered by [Servo](https://servo.org), and everything around them is a native interface built with [egui](https://github.com/emilk/egui) and [winit](https://github.com/rust-windowing/winit).

![Rustrome showing crates.io](docs/screenshot.png)

Servo is not Chromium. Many sites work, but some have layout problems or do not work at all. See [Limitations](#limitations) before you make this your only browser.

## Build and run

You need [Rust](https://rustup.rs) 1.92 or newer, about 10 GB of disk space, and some patience: the first build compiles all of Servo, which can take an hour on a slow computer. Later builds take seconds.

On Debian or Ubuntu, install the build tools first:

```sh
sudo apt install build-essential clang cmake m4 python3 pkg-config \
  libfontconfig-dev libegl-dev libgl-dev libudev-dev libdbus-1-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
```

Then:

```sh
cargo run --release
```

File dialogs use the desktop portal, or `zenity` where there is none.

### Audio and video

Playback needs GStreamer, so it is an optional feature:

```sh
sudo apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libgstreamer-plugins-bad1.0-dev gstreamer1.0-plugins-base \
  gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-gl
cargo run --release --features media
```

### Other systems

Rustrome has only been built and tested on Linux with X11. The code has no known obstacles on Wayland, macOS and Windows, but nobody has tried it there. Servo's own requirements are in the [Servo book](https://book.servo.org).

## What it does

- **Tabs**: drag to reorder, pin, duplicate, reopen closed ones, several windows.
- **Address bar**: searches with your choice of engine, and suggests pages from history and bookmarks.
- **History, bookmarks and downloads**, each with a page of its own.
- **Incognito windows**, which run as a separate process and leave no history, cookies or site data behind.
- **Sessions**: continue where you left off.
- **Find in page, zoom per site, full screen, screenshots, view source**, and a JavaScript console.
- **Permissions** that are asked for and remembered per site, and that you can take back in Settings.
- **Light and dark themes**, which pages can follow.
- **Clear warnings** for unencrypted sites and rejected certificates.

### Keyboard shortcuts

They are the same as in Chrome. On a Mac, use Command in place of Ctrl.

| Keys | Action |
| --- | --- |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | Open, close, reopen a tab |
| Ctrl+N, Ctrl+Shift+N | New window, new incognito window |
| Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1 to Ctrl+9 | Switch tabs |
| Ctrl+L, Alt+D, F6 | Go to the address bar |
| Alt+Left, Alt+Right, Ctrl+R | Back, forward, reload |
| Ctrl+F, Ctrl+G, Ctrl+Shift+G | Find, next, previous |
| Ctrl+Plus, Ctrl+Minus, Ctrl+0 | Zoom |
| Ctrl+D, Ctrl+Shift+B, Ctrl+Shift+O | Add a bookmark, show the bar, manage bookmarks |
| Ctrl+H, Ctrl+J, Ctrl+Shift+Delete | History, downloads, clear browsing data |
| Ctrl+U, F12, F11 | View source, console, full screen |

### Command line

Run `rustrome --help` for all options. Two examples:

```sh
rustrome --incognito example.com
rustrome --headless --screenshot page.png https://example.com
```

To visit a site with a certificate of your own, such as a development server, pass it with `--certificate-file cert.pem`.

## How it is put together

| Crate | Contents |
| --- | --- |
| `crates/core` | Everything that needs neither a window nor an engine: history (SQLite), bookmarks, settings, sessions, downloads, and what the address bar makes of its input. |
| `crates/shell` | The `rustrome` program: windows, the interface, and the connection to Servo. |

In the shell, Servo's callbacks only put an `EngineEvent` in a queue, and the interface only returns a list of `Command`s. `App` (`app.rs`) handles both, so all changes of state are in one place. The tabs of a window share one off-screen surface. Servo paints the active page on it, and egui draws the interface over it.

`rustrome://` pages such as `rustrome://settings` are drawn by the interface, not by Servo, and web pages cannot open them.

Servo has no API for some of what a browser needs. Small scripts in `crates/shell/src/scripts` fill the gaps, for example for find in page.

```sh
cargo test --workspace                          # unit tests
cargo clippy --workspace --all-targets
```

## Limitations

These come from Servo 0.9:

- Some CSS is missing or incomplete, such as masks. Icons on some sites show up as squares.
- No extensions, printing, built-in PDF viewer or protected video (DRM).
- "View source" shows the page as it is now, not what the server sent.
- A site with a rejected certificate cannot be visited by clicking through the warning.
- Pages are not isolated in sandboxed processes, as they are in Chrome. Do not rely on Rustrome for sites you do not trust.

And these are not written yet:

- Saved passwords, autofill and sync.
- Full developer tools. There is a console, and Settings has a switch that lets Firefox's tools connect.
- Installers and automatic updates.
