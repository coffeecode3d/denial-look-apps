# Denial Look Apps

Apps for Linux phones drawn with Denial's own UI toolkit -
[GPUI](https://github.com/denialwm/gpui) plus
[`denial-look` / `denial-look-gpui`](https://github.com/denialwm/denial-apps) -
so they share the shell's mobile materials: islands, glass groups, chips and
the same icons, motion and typography.

| App | Icon | What it does |
| --- | --- | --- |
| [`audio-share`](apps/audio-share) | <img src="docs/icons/audio-share.png" width="48" alt="Audio Share icon"> | Client for [Audio Share](https://github.com/mkckr0/audio-share): listens to a server's audio over the network, with MPRIS so Denial's media card and lock screen control it. |
| [`calculator`](apps/calculator) | <img src="docs/icons/calculator.png" width="48" alt="Calculator icon"> | Exact scientific calculator with real and complex arithmetic, symbolic results, standard and scientific keypads, scrollable precision and persistent history. |
| [`clockwork`](apps/clockwork) | <img src="docs/icons/clockwork.png" width="48" alt="Clockwork icon"> | Clocks, alarms with a background daemon, timer and stopwatch. |
| [`files`](apps/files) | <img src="docs/icons/files.png" width="48" alt="Files icon"> | File manager for local folders, network shares and the trash, with thumbnails and a destination picker. |
| [`gallery`](apps/gallery) | <img src="docs/icons/gallery.png" width="48" alt="Gallery icon"> | Photo gallery for the pictures in `~/Pictures`: albums, favorites, a full-screen viewer with pinch zoom and swipes, and a built-in editor with marker, pen, shapes, crop, rotate and copies. |
| [`text-editor`](apps/text-editor) | <img src="docs/icons/text-editor.png" width="48" alt="Text Editor icon"> | Code editor with syntax highlighting for 18 languages, line numbers, IME input, undo/redo and a built-in file browser. |
| [`video-player`](apps/video-player) | <img src="docs/icons/video.png" width="48" alt="Video icon"> | Video player with a libmpv backend and a GPUI frontend: local files and network URLs, touch controls, scrubbing and preferences. |

## Screenshots

| Launcher | Audio Share | Clockwork |
| --- | --- | --- |
| <img src="docs/screenshots/launcher.png" width="220" alt="Launcher icons"> | <img src="docs/screenshots/audio-share.png" width="220" alt="Audio Share"> | <img src="docs/screenshots/clockwork.png" width="220" alt="Clockwork"> |

| Files | Gallery | Gallery editor |
| --- | --- | --- |
| <img src="docs/screenshots/files.png" width="220" alt="Files"> | <img src="docs/screenshots/gallery.png" width="220" alt="Gallery"> | <img src="docs/screenshots/gallery-editor.png" width="220" alt="Gallery editor"> |

| Calculator | Text Editor |
| --- | --- |
| <img src="docs/screenshots/calculator.png" width="220" alt="Calculator"> | <img src="docs/screenshots/text-editor.png" width="220" alt="Text Editor"> |

| Video |
| --- |
| <img src="docs/screenshots/video.png" width="220" alt="Video"> |

## Install on Arch Linux ARM

Prebuilt aarch64 packages for the phones are published as a pacman
repository at `https://coffeecode3d.github.io/denial-look-apps/$arch`.

Add it to `/etc/pacman.conf`:

```ini
[denial-look]
Server = https://coffeecode3d.github.io/denial-look-apps/$arch
SigLevel = Optional TrustAll
```

Then install the collection or any individual app:

```sh
sudo pacman -Syu denial-look-apps
# or: audio-share-gpui, calculator-gpui, clockwork, files-gpui, gallery-gpui, text-editor-gpui, video-player-gpui
```

If an app was previously installed by hand, its old unowned files are in the
way once; pass `--overwrite` on the first repository install:

```sh
sudo pacman -Syu --overwrite '/usr/lib/*' \
  --overwrite '/usr/share/applications/io.github.*' \
  --overwrite '/usr/share/icons/hicolor/512x512/apps/io.github.*' \
  denial-look-apps
```

The packages are built from the workspace binaries with
`packaging/arch/build-repo.sh` (see `packaging/arch/`); the `gh-pages` branch
holds the published repository.

## Building

The toolkit is not on crates.io, so GPUI comes from a sibling checkout with
our small patches applied:

```sh
git clone https://github.com/coffeecode3d/denial-look-apps
git clone https://github.com/denialwm/gpui gpui-ashare
cd gpui-ashare
git apply ../denial-look-apps/patches/gpui-subsurface.patch
git apply ../denial-look-apps/patches/gpui-text-input-panel.patch
git apply ../denial-look-apps/patches/gpui-touch-pinch.patch
cd ..

cargo build --release -p audio-share-gpui
cargo build --release -p calculator-gpui
cargo build --release -p clockwork
cargo build --release -p files-gpui
cargo build --release -p gallery-gpui
cargo build --release -p text-editor-gpui
cargo build --release -p video-player-gpui
```

`vendor/` carries the `denial-look` and `denial-look-gpui` libraries from
[denial-apps](https://github.com/denialwm/denial-apps), pointed at the same
GPUI checkout. The subsurface patch only *adds* API (it exposes the window's
Wayland surface and lets an app create a subsurface), so a patched GPUI still
works for every other GPUI app. The text-input panel patch binds
text-input-v3 at version 2 and sends `show_input_panel`/`hide_input_panel`
on request, which Denial's phone compositor needs before it raises the
on-screen keyboard for a tapped text field. The touch pinch patch teaches
GPUI's touch recognizer two-finger pinch: a second finger landing during a
single-finger gesture cancels it and reports the pair's spreading as
`PinchEvent`s, so `.on_pinch` works on a touchscreen like it does on a
trackpad.

Rust 1.100 or newer, a Wayland session, `alsa-lib` (Audio Share links
libasound) and `mpv` (Video links libmpv) are required. The workspace
`Cargo.toml` assumes the `gpui-ashare` checkout is a sibling of this repo;
adjust the path if yours is elsewhere.

## Releases

GitHub releases carry aarch64 Linux builds (the architecture of the Denial
phones these are made for), with the desktop entries, icons and service units.

## License

Each app keeps its own license:

- Audio Share: Apache-2.0 (it speaks the protocol of the Apache-2.0
  [Audio Share](https://github.com/mkckr0/audio-share) project)
- Calculator: GPL-3.0-or-later (it links Denial's GPL toolkit)
- Clockwork: GPL-3.0-or-later (it links Denial's GPL toolkit)
- Files: GPL-3.0-or-later (it links Denial's GPL toolkit)
- Gallery: GPL-3.0-or-later (it links Denial's GPL toolkit)
- Text Editor: GPL-3.0-or-later (it links Denial's GPL toolkit)
