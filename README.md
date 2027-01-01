# shades

An animated shader wallpaper renderer for wlroots-style Wayland compositors
(layer-shell + OpenGL ES). Fragment shaders live in `shaders/`, with noise
helpers in `src/common.glsl`.

```sh
cargo build --release
target/release/shades --shader-dir shaders
```

See `shades --help` for the options. A running one takes requests on a socket
(`src/control.rs`): switch or load a shader, pause,
rest while something covers it, night colors, a red screen.

Two more programs live here. Neither is built by a plain `cargo build`.

## shades-forge: wallpapers written for the occasion

Has a coding agent write a shader when something happens: in the morning from
your day's plans, as the music changes, or when you ask.

```sh
cargo build --release -p shades-forge
mkdir -p ~/.config/shades && cp forge/forge.example.toml ~/.config/shades/forge.toml
shades-forge prompt today           # see exactly what would be sent, and send nothing
shades-forge run idea "tide pools at dusk"
shades-forge watch                  # wait for the triggers
```

A recipe is a trigger (a time, an interval, or each line some command prints),
commands whose output is the context, a prompt, and an agent, which is any command
that reads a prompt and prints a shader. What comes back has to pass
`shades --check`: it compiles, is not blank, moves, and is cheap enough. If not,
the agent gets the error and another try. New shaders go to
`~/.local/share/shades/shaders` and straight to the running wallpaper.

What the context commands print is sent to the agent's provider. Give the agent no
tools, as the example does, since that text can come from strangers.

## shades-deck: a glassy overlay

Clock and weather, a control panel for overshades (night colors, a red screen) and
shadepapers (the wallpapers), open windows by workspace, clipboard history with an
editor, and news, with vim's keys. Shadepapers stand still while it is open. Needs GTK 4 and
`gtk4-layer-shell`; also uses `wl-clipboard` and `curl`. The windows card needs
Hyprland 0.53 or later.

```sh
cargo build --release -p shades-deck
shades-deck            # in the background, from your session
shades-deck toggle     # from a key binding
```

`deck/deck.example.toml` has the settings, such as feeds, place and layout. Colors
come from a file of GTK `@define-color` lines, and `~/.config/shades/deck.css`
overrides anything in `deck/src/style.css`. For the glass, let Hyprland blur it:

```lua
hl.layer_rule({ name = "deck", match = { namespace = "^shades-deck$" }, blur = true, ignore_alpha = 0.6, no_anim = true })
```

`no_anim` leaves the cards to fly in by themselves, without a fade over it.

`h j k l`, `Tab`, the number keys and the pointer move the focus. `/` searches the
card in focus, loosely: letters in order, words in any order. `Enter` keeps what was
found, `n` and `N` go through it, and `Esc` drops it. A card is a type that
implements `Card` (`deck/src/card.rs`), which is also where it takes part in search.

News has a column for each feed, three to a page; `[` and `]` turn pages. `Enter`
shows what the feed says of a story, with its picture, and again opens its page.
`f` and `b` scroll it.

It fetches the feeds (by default Bing's listings of Reuters and AP) and the weather (from
open-meteo.com, for `place`, or else your time zone's main city) when opened, and
at most every 10 to 15 minutes. A story's picture comes from wherever its feed
says, once you look at the story. Clipboard history stays in memory, and what password
managers mark as sensitive is left out.

Split out of my dotfiles, which hold the service, key bindings and menu.
