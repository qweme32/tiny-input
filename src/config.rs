use std::{env, fs, path::PathBuf};

use crate::Res;

pub const KEYS: &str = "langs, words, silence, threads, device, space, notify";

/// Settings, stored as `key = value` lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Languages in order of priority; with several, the spoken one is detected.
    pub langs: Vec<String>,
    /// Names and terms the recognizer should prefer.
    pub words: Vec<String>,
    /// Seconds of silence that end an `--auto` dictation.
    pub silence: f32,
    pub threads: usize,
    /// PipeWire source name; empty: the default microphone.
    pub device: String,
    /// Type a space after the finished text.
    pub space: bool,
    pub notify: bool,
}

impl Default for Config {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Config {
            langs: vec!["ru".into()],
            words: Vec::new(),
            silence: 1.5,
            threads: (cores / 2).clamp(1, 4),
            device: String::new(),
            space: true,
            notify: true,
        }
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match env::var_os(var).filter(|v| !v.is_empty()) {
        Some(dir) => dir.into(),
        None => PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback),
    }
}

pub fn path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("tiny-input/config")
}

pub fn models_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("tiny-input")
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

fn flag(v: &str) -> Res<bool> {
    match v {
        "true" | "yes" | "on" | "1" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        _ => Err(format!("expected true or false, got {v:?}").into()),
    }
}

impl Config {
    pub fn load() -> Res<Config> {
        match fs::read_to_string(path()) {
            Ok(text) => Config::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", path().display()).into()),
        }
    }

    fn parse(text: &str) -> Res<Config> {
        let mut c = Config::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (k, v) = line.split_once('=').ok_or_else(|| format!("config: expected key = value: {line:?}"))?;
            c.set(k.trim(), v.trim())?;
        }
        Ok(c)
    }

    pub fn set(&mut self, key: &str, v: &str) -> Res<()> {
        match key {
            "langs" => {
                let langs = list(v);
                if langs.is_empty() {
                    return Err("langs: at least one language is needed".into());
                }
                self.langs = langs;
            }
            "words" => self.words = list(v),
            "silence" => {
                let s: f32 = v.parse().map_err(|_| "silence: expected seconds")?;
                if !(0.3..=60.0).contains(&s) {
                    return Err("silence: expected 0.3 to 60 seconds".into());
                }
                self.silence = s;
            }
            "threads" => {
                let n: usize = v.parse().map_err(|_| "threads: expected a number")?;
                self.threads = n.clamp(1, 64);
            }
            "device" => self.device = v.into(),
            "space" => self.space = flag(v)?,
            "notify" => self.notify = flag(v)?,
            _ => return Err(format!("unknown setting {key:?}; known: {KEYS}").into()),
        }
        Ok(())
    }

    pub fn save(&self) -> Res<()> {
        let p = path();
        fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, self.to_string())?;
        Ok(fs::rename(tmp, p)?)
    }
}

impl std::fmt::Display for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        writeln!(f, "langs = {}", self.langs.join(","))?;
        writeln!(f, "words = {}", self.words.join(","))?;
        writeln!(f, "silence = {}", self.silence)?;
        writeln!(f, "threads = {}", self.threads)?;
        writeln!(f, "device = {}", self.device)?;
        writeln!(f, "space = {}", self.space)?;
        writeln!(f, "notify = {}", self.notify)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.set("langs", "ru, en").unwrap();
        c.set("words", "Hyprland,CLI").unwrap();
        c.set("silence", "2.5").unwrap();
        c.set("space", "off").unwrap();
        assert_eq!(Config::parse(&c.to_string()).unwrap(), c);
        assert_eq!(c.langs, ["ru", "en"]);
        assert!(c.set("langs", " ").is_err());
        assert!(c.set("nope", "1").is_err());
    }
}
