//! shades-deck: a full-screen overlay of cards over the desktop.
//!
//! One process stays running, so that the overlay opens at once and the clipboard
//! has a history. While closed it does nothing but note new clipboard text.
//! `shades-deck toggle` (bound to a key) talks to it over a socket.
//!
//! A card (`card.rs`) draws itself when the deck opens and hands over its `Item`s,
//! the things that can be selected. Moving among them goes by where they are on
//! screen, and is the same everywhere, as is searching (`deck.rs`). `stage.rs`
//! moves the cards and `glass.rs` draws what is behind them.

mod capture;
mod card;
mod clipboard;
mod clock;
mod config;
mod deck;
mod digits;
mod flight;
mod glass;
mod hypr;
mod net;
mod news;
mod query;
mod settings;
mod socket;
mod stage;
mod windows;

use gtk4::glib;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: shades-deck [COMMAND]
  (none)   run in the background
  toggle   open or close the deck, starting it if need be
  open     open it
  close    close it
Settings are in ~/.config/shades/deck.toml, styles in ~/.config/shades/deck.css.";

fn main() -> glib::ExitCode {
    let word = std::env::args().nth(1).unwrap_or_default();
    let open = match word.as_str() {
        "" => false,
        // Sent by the clipboard watcher, which starts it for every copy.
        "clip" => return done(clipboard::forward()),
        "toggle" | "open" | "close" => {
            if socket::send(word.as_bytes()).is_ok() {
                return glib::ExitCode::SUCCESS;
            }
            if word == "close" {
                return glib::ExitCode::SUCCESS;
            }
            true
        }
        "-h" | "--help" => {
            println!("{USAGE}");
            return glib::ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return glib::ExitCode::from(2);
        }
    };
    done(run(open))
}

fn done(result: Result<()>) -> glib::ExitCode {
    match result {
        Ok(()) => glib::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("shades-deck: {e}");
            glib::ExitCode::FAILURE
        }
    }
}

fn run(open: bool) -> Result<()> {
    let listener = socket::listen()?;
    // The glass is drawn with OpenGL, which GTK's default, Vulkan, has to import.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "gl");
    }
    gtk4::init()?;
    if !gtk4_layer_shell::is_supported() {
        return Err("the compositor lacks wlr-layer-shell".into());
    }
    let config = config::Config::read()?;
    let deck = deck::Deck::build(&config)?;
    socket::serve(listener, {
        let deck = deck.clone();
        move |message| match message {
            socket::Message::Toggle => deck.toggle(),
            socket::Message::Open => deck.open(),
            socket::Message::Close => deck.close(),
            socket::Message::Clip(text) => deck.clip(text),
        }
    });
    let _watcher = clipboard::Watcher::start();
    if open {
        deck.open();
    }
    let main = glib::MainLoop::new(None, false);
    for signal in [2, 15] {
        let main = main.clone();
        glib_unix::unix_signal_add_local(signal, move || {
            main.quit();
            glib::ControlFlow::Break
        });
    }
    main.run();
    socket::remove();
    Ok(())
}
