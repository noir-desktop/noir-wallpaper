# How it works

Why the daemon stays small, and how it paints and fades.

- The root surface always holds the final image at the output's pixel size (logical size times scale), because some compositors mirror only the root surface of a layer surface (Umbriel's overview does).
- A fade puts the old image in a temporary subsurface above the root and steps its `wp_alpha_modifier_v1` factor from opaque to transparent, then destroys the subsurface.
- Buffers are written to an anonymous memory file. The daemon keeps no mapping or file descriptor after the compositor takes the buffer, and it destroys the buffer on release.
- Outputs with the same pixel size share one `wl_buffer`: the image is decoded, fitted and uploaded once and attached to each of them, and the buffer is destroyed when the last output releases it. A solid color is a 1x1 buffer stretched by the compositor.
- A file is decoded once per change and scaled with SIMD convolution (`fast_image_resize`, Catmull-Rom), about 40 ms per output size for a 4K photo. The decoded source is dropped once every output has its buffer.
- glibc is told to map big allocations and to trim the heap after each repaint, so the freed pixels go back to the system.
- The parsing, fitting and geometry code is plain Rust with tests that need no compositor.
