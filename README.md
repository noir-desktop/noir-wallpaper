# noir-wallpaper

A small Wayland wallpaper daemon that paints into shared memory instead of a GPU window.

## Why

A Qt or QML shell that draws its own wallpaper needs one window per output, and every window carries a render context and swapchain buffers. On a three-monitor desktop that is memory spent on a picture that rarely changes.

noir-wallpaper is that separate process. It decodes the image once, writes the pixels into a `wl_shm` buffer, hands the buffer to the compositor and frees its own copy. Idle, the daemon holds about 4 MB of RSS (measured with one JPEG on three outputs). While it decodes a large image it peaks for a moment, then returns the memory to the system.

**Status:** alpha. Built and tested on Umbriel; any compositor with `wlr-layer-shell` should work.

## Features

- One `zwlr_layer_surface_v1` per output in the Background layer, anchored to all edges, namespace `noir-shell-wallpaper`.
- Fit modes `fill`, `fit`, `center` and `tile`, with a background color for the padding.
- JPEG, PNG, WebP and BMP. Images with alpha flatten over the background color. SVG is not supported.
- Cross-fade between images in the compositor through `wp_alpha_modifier_v1`.
- Fractional scale through `wp_fractional_scale_v1` and `wp_viewporter`.
- Output hotplug without restarting.
- A solid color wallpaper that costs 4 bytes per output: a 1x1 buffer the compositor stretches with `wp_viewporter`.
- `hide` and `show` commands that destroy and recreate the surfaces.
- Right click on the wallpaper reported as an event, so the shell can open its own menu.

Optional protocols degrade by themselves. Without `wp_alpha_modifier_v1` or `wl_subcompositor` a change is instant. Without `wp_viewporter` or `wp_fractional_scale_v1` the daemon uses the integer output scale. Without `wl_seat` there is no context menu event. Each missing protocol logs one line on stderr.

## Install

```sh
cargo install --git https://github.com/noir-desktop/noir-wallpaper
```

The binary lands in `~/.cargo/bin/noir-wallpaper`. Rust 1.85 or newer is required (edition 2024).

## Usage

Show one image on every output until you press Ctrl+C:

```sh
noir-wallpaper show --image photo.jpg --fit fill --background '#0B0B0C'
```

Run it as a service controlled by JSON lines on stdin, which is how noir-shell uses it:

```sh
noir-wallpaper serve
```

```json
{"cmd":"set","path":"photo.jpg","fit":"fill","background":"#0B0B0C","fade_ms":400}
```

The commands, the events on stdout and the stdin-close behavior are in [docs/protocol.md](docs/protocol.md). [docs/how-it-works.md](docs/how-it-works.md) explains the shared-memory buffers, the fades and why idle memory stays near 4 MB.

## Security

- The daemon opens no network socket and talks only to the Wayland compositor over the session socket, plus its own stdin and stdout.
- Input is data only: commands are parsed as JSON, every field is validated, and a bad line produces an error event and nothing else.
- It reads the image file the command names, with the permissions of the user that runs it. Pass paths you trust.
- A corrupt or missing image never stops the daemon. It reports once and keeps the previous wallpaper.
- File names appear in no log line.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Live checks (layer surfaces, hotplug, fades, the context menu) need a Wayland session.

## Contributing

Issues and pull requests are welcome. Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` before you open a pull request.

## License

MIT
