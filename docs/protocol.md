# Service protocol

Drive `noir-wallpaper serve` with JSON lines on stdin and read events on stdout.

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
