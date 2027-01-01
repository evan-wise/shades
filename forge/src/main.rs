//! shades-forge: has a coding agent write a wallpaper when something happens.
//!
//! A recipe (see `recipe.rs` and `forge.example.toml`) says when, what to tell
//! the agent, and which agent. Everything in between is the same for all: gather
//! the context, ask, test what comes back, ask again with the errors, install the
//! shader and have the running wallpaper load it. The agent only ever reads a
//! prompt and prints a shader, so any command that does that will do, and it
//! needs no tools or access to anything.

mod audio;
mod forge;
mod process;
mod recipe;
mod trigger;

use std::path::PathBuf;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: shades-forge COMMAND  [--config FILE]
  watch               wait for the recipes' triggers, and run them
  run RECIPE [EVENT]  run one now; EVENT is added to its prompt
  prompt RECIPE [EVENT]  print what the agent would be told, and ask nobody
  list                the recipes and their triggers
  keep RECIPE NAME    keep a recipe's latest shader under another name
  listen [SECONDS]    describe the sound that is playing, for use as context
Recipes are in ~/.config/shades/forge.toml.";

fn main() {
    if let Err(e) = start() {
        eprintln!("shades-forge: {e}");
        std::process::exit(1);
    }
}

fn start() -> Result<()> {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    let mut file = recipe::default_file()?;
    if let Some(i) = words.iter().position(|w| w == "--config") {
        if i + 1 >= words.len() {
            return Err("--config needs a file".into());
        }
        file = PathBuf::from(words.remove(i + 1));
        words.remove(i);
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let book = || recipe::Book::read(&file);
    match words.as_slice() {
        ["watch"] => trigger::watch(&book()?),
        ["run", name] => forge::run(&book()?, name, ""),
        ["run", name, event] => forge::run(&book()?, name, event),
        ["prompt", name, rest @ ..] if rest.len() < 2 => {
            let book = book()?;
            println!("{}", forge::prompt(book.get(name)?, rest.first().unwrap_or(&""))?);
            Ok(())
        }
        ["list"] => {
            for (name, recipe) in &book()?.recipes {
                println!("{name:<16}{:<28}{}", recipe.trigger.to_string(), recipe.harness_name);
            }
            Ok(())
        }
        ["keep", name, new] => forge::keep(name, new),
        ["listen"] => audio::describe(8.0).map(|text| println!("{text}")),
        ["listen", seconds] => audio::describe(seconds.parse()?).map(|text| println!("{text}")),
        ["-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}
