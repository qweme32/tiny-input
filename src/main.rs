mod audio;
mod config;
mod daemon;
mod dictation;
mod keyboard;
mod live;
mod menu;
mod models;

use config::Config;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "\
tiny-input: offline live voice typing for Wayland

  setup                  choose language and microphone (first time), download the model
  update                 download a newer model, if any
  daemon                 keep the model in memory and wait for commands

  toggle                 start dictation, or stop it
  toggle --auto          the same, and stop by itself after a silence
  start [--auto], stop   the two halves of toggle
  cancel                 stop and erase the text
  status                 \"listening\" or \"idle\"
  last                   print the last dictated text

  config                 settings menu (arrow keys)
  config show            print the settings
  config KEY VALUE       change one: langs, words, silence, threads, device, space, notify
  mics                   list the microphones
";

fn main() {
    if let Err(e) = run() {
        eprintln!("tiny-input: {e}");
        std::process::exit(1);
    }
}

/// Saves changed settings, with the model they need, and hands them to the daemon.
fn apply(old: &Config, new: &Config) -> Res<()> {
    if new == old {
        return Ok(());
    }
    // first the model: without it the settings would not work
    if new.langs != old.langs {
        models::sync(new)?;
    }
    new.save()?;
    if let Err(e) = daemon::send("reload") {
        println!("saved, but the daemon still uses the old settings: {e}");
    }
    Ok(())
}

fn run() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] | ["help" | "-h" | "--help"] => print!("{HELP}"),
        ["-V" | "--version"] => println!("tiny-input {}", env!("CARGO_PKG_VERSION")),
        ["daemon"] => daemon::serve()?,
        ["setup"] => {
            let mut c = Config::load()?;
            if !config::path().exists() {
                if menu::available() {
                    menu::first_run(&mut c)?;
                }
                c.save()?;
            }
            models::sync(&c)?;
            daemon::send("reload")?;
        }
        ["update"] => {
            if models::sync(&Config::load()?)? {
                daemon::send("reload")?;
            }
        }
        ["config"] if menu::available() => {
            let old = Config::load()?;
            let mut new = old.clone();
            menu::settings(&mut new)?;
            apply(&old, &new)?;
        }
        ["config"] | ["config", "show"] => print!("{}", Config::load()?),
        ["config", key, ref value @ ..] if !value.is_empty() => {
            let old = Config::load()?;
            let mut new = old.clone();
            new.set(key, &value.join(" "))?;
            apply(&old, &new)?;
        }
        ["mics"] => {
            for m in audio::list()? {
                println!("{} {}\n    {}", if m.default { "*" } else { " " }, m.title, m.name);
            }
        }
        ["start" | "stop" | "toggle" | "cancel" | "status" | "last"] | ["start" | "toggle", "--auto"] => {
            match daemon::send(&args.join(" "))? {
                Some(answer) => print!("{answer}"),
                None => return Err("the daemon is not running: `systemctl --user start tiny-input`".into()),
            }
        }
        _ => return Err("unknown command, see `tiny-input help`".into()),
    }
    Ok(())
}
