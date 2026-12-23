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

Run as a service controlled by JSON lines (this is how noir-shell uses it):

```sh
noir-wallpaper serve
```

Commands go to stdin, one JSON object per line:

| Command | Effect |
|---|---|
| `{"cmd":"set","path":"/p/a.jpg","fit":"fill","background":"#0B0B0C","fade_ms":400}` | Show the image. `fit` defaults to `fill`, `background` to `#0B0B0C`, `fade_ms` to `0` (instant, capped at 5000). |
| `{"cmd":"color","background":"#202020","fade_ms":300}` | Show one color on every output. |
| `{"cmd":"hide"}` | Destroy the surfaces. |
| `{"cmd":"show"}` | Recreate the surfaces with the last image. |
| `{"cmd":"quit"}` | Exit with code 0. |

Events come out on stdout, one JSON object per line:

| Event | Meaning |
|---|---|
| `{"event":"error","message":"..."}` | A command failed. A bad `set` keeps the previous wallpaper. |
| `{"event":"context_menu","output":"DP-1","x":120,"y":80}` | Right click, in logical pixels on that output. |

Closing stdin also stops the daemon within a second. Diagnostics go to stderr; set `NOIR_WALLPAPER_DEBUG=1` to log how long each `set` takes. Set `fade_ms` to `0` when the compositor lacks the protocols above.

## How it works

- The root surface always holds the final image at the output's pixel size (logical size times scale), because some compositors mirror only the root surface of a layer surface (Umbriel's overview does).
- A fade puts the old image in a temporary subsurface above the root and steps its `wp_alpha_modifier_v1` factor from opaque to transparent, then destroys the subsurface.
- Buffers are written to an anonymous memory file. The daemon keeps no mapping or file descriptor after the compositor takes the buffer, and it destroys the buffer on release.
- Outputs with the same pixel size share one `wl_buffer`: the image is decoded, fitted and uploaded once and attached to each of them, and the buffer is destroyed when the last output releases it. A solid color is a 1x1 buffer stretched by the compositor.
- A file is decoded once per change and scaled with SIMD convolution (`fast_image_resize`, Catmull-Rom), about 40 ms per output size for a 4K photo. The decoded source is dropped once every output has its buffer.
- glibc is told to map big allocations and to trim the heap after each repaint, so the freed pixels go back to the system.
- The parsing, fitting and geometry code is plain Rust with tests that need no compositor.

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

## License

MIT
