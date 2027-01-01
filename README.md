# shades

An animated shader wallpaper renderer for wlroots-style Wayland compositors
(layer-shell + OpenGL ES). Fragment shaders live in `shaders/`, with noise
helpers in `src/common.glsl`.

```sh
cargo build --release
target/release/shades --shader-dir shaders
```

See `shades --help` for the options.

Split out of my dotfiles, which hold the service, key bindings and menu.
