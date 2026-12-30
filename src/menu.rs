//! Settings in the terminal, driven with the arrow keys.

use std::{
    collections::VecDeque,
    io::{IsTerminal, Read, Write, stdin, stdout},
};

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};

use crate::{Res, audio, config::Config, models};

const LANGS: [(&str, &str); 73] = [
    ("ru", "Русский"), ("en", "English"), ("uk", "Українська"), ("be", "Беларуская"), ("kk", "Қазақша"), ("de", "Deutsch"),
    ("fr", "Français"), ("es", "Español"), ("it", "Italiano"), ("pt", "Português"), ("pl", "Polski"), ("cs", "Čeština"),
    ("sk", "Slovenčina"), ("nl", "Nederlands"), ("sv", "Svenska"), ("no", "Norsk"), ("da", "Dansk"), ("is", "Íslenska"),
    ("af", "Afrikaans"), ("fi", "Suomi"), ("et", "Eesti"), ("lt", "Lietuvių"), ("lv", "Latviešu"), ("hu", "Magyar"),
    ("ro", "Română"), ("sq", "Shqip"), ("bg", "Български"), ("sr", "Српски"), ("hr", "Hrvatski"), ("bs", "Bosanski"),
    ("sl", "Slovenščina"), ("mk", "Македонски"), ("el", "Ελληνικά"), ("tr", "Türkçe"), ("az", "Azərbaycanca"), ("tt", "Татарча"),
    ("ba", "Башҡортса"), ("ky", "Кыргызча"), ("uz", "Oʻzbekcha"), ("tk", "Türkmençe"), ("tg", "Тоҷикӣ"), ("mn", "Монгол"),
    ("ka", "Georgian"), ("hy", "Armenian"), ("he", "Hebrew"), ("ar", "Arabic"), ("fa", "Persian"), ("ku", "Kurdish"), ("ur", "Urdu"),
    ("hi", "Hindi"), ("mr", "Marathi"), ("bn", "Bengali"), ("gu", "Gujarati"), ("pa", "Punjabi"), ("si", "Sinhala"), ("or", "Odia"),
    ("as", "Assamese"), ("ta", "Tamil"), ("te", "Telugu"), ("kn", "Kannada"), ("ml", "Malayalam"), ("th", "Thai"), ("lo", "Lao"),
    ("km", "Khmer"), ("my", "Burmese"), ("vi", "Tiếng Việt"), ("id", "Indonesia"), ("ms", "Melayu"), ("zh", "Chinese"),
    ("yue", "Cantonese"), ("ja", "Japanese"), ("ko", "Korean"), ("am", "Amharic"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Back,
}

fn keys(b: &[u8]) -> Vec<Key> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if b[i] == 0x1b && i + 2 < b.len() && matches!(b[i + 1], b'[' | b'O') {
            match b[i + 2] {
                b'A' => out.push(Key::Up),
                b'B' => out.push(Key::Down),
                b'C' => out.push(Key::Right),
                b'D' => out.push(Key::Left),
                _ => {}
            }
            // to the end of the sequence
            i += 2;
            while i < b.len() && !(0x40..=0x7e).contains(&b[i]) {
                i += 1;
            }
        } else {
            match b[i] {
                b'k' => out.push(Key::Up),
                b'j' => out.push(Key::Down),
                b'\r' | b'\n' => out.push(Key::Enter),
                b' ' => out.push(Key::Space),
                0x1b | b'q' | 3 | 4 => out.push(Key::Back),
                _ => {}
            }
        }
        i += 1;
    }
    out
}

struct Screen {
    old: Termios,
    queue: VecDeque<Key>,
}

impl Screen {
    fn open() -> Res<Screen> {
        let s = Screen { old: tcgetattr(stdin())?, queue: VecDeque::new() };
        s.raw()?;
        print!("\x1b[?1049h");
        Ok(s)
    }

    fn raw(&self) -> Res<()> {
        let mut t = self.old.clone();
        t.make_raw();
        Ok(tcsetattr(stdin(), OptionalActions::Now, &t)?)
    }

    /// Shows the rows and moves over them with up and down; returns any other key.
    fn choose(&mut self, title: &str, rows: &[String], pos: &mut usize, hint: &str) -> Res<Key> {
        loop {
            let size = tcgetwinsize(stdout())?;
            let (w, h) = (if size.ws_col == 0 { 80 } else { size.ws_col as usize }, if size.ws_row == 0 { 24 } else { size.ws_row as usize });
            let seen = h.saturating_sub(5).max(1);
            let from = pos.saturating_sub(seen / 2).min(rows.len().saturating_sub(seen));
            let cut = |s: &str| s.chars().take(w.saturating_sub(4)).collect::<String>();
            let mut out = format!("\x1b[?25l\x1b[H\x1b[2J \x1b[1m{}\x1b[0m\r\n\r\n", cut(title));
            for (i, r) in rows.iter().enumerate().skip(from).take(seen) {
                out += &if i == *pos { format!(" \x1b[36m› {}\x1b[0m\r\n", cut(r)) } else { format!("   {}\r\n", cut(r)) };
            }
            out += &format!("\r\n \x1b[2m{}\x1b[0m", cut(hint));
            print!("{out}");
            stdout().flush()?;
            while self.queue.is_empty() {
                let mut buf = [0; 64];
                let n = stdin().read(&mut buf)?;
                if n == 0 {
                    return Ok(Key::Back);
                }
                self.queue.extend(keys(&buf[..n]));
            }
            match self.queue.pop_front().unwrap() {
                Key::Up => *pos = pos.checked_sub(1).unwrap_or(rows.len() - 1),
                Key::Down => *pos = (*pos + 1) % rows.len(),
                key => return Ok(key),
            }
        }
    }

    fn ask(&mut self, question: &str) -> Res<String> {
        tcsetattr(stdin(), OptionalActions::Now, &self.old)?;
        print!("\x1b[?25h\x1b[H\x1b[2J {question}\n\n > ");
        stdout().flush()?;
        let mut line = String::new();
        let read = stdin().read_line(&mut line);
        self.raw()?;
        read?;
        Ok(line.trim().into())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = tcsetattr(stdin(), OptionalActions::Now, &self.old);
        print!("\x1b[?25h\x1b[?1049l");
        let _ = stdout().flush();
    }
}

fn pick_mic(s: &mut Screen, c: &mut Config) -> Res<()> {
    let mics = audio::list()?;
    let mut rows = vec!["System default".to_string()];
    rows.extend(mics.iter().map(|m| if m.default { format!("{} (default now)", m.title) } else { m.title.clone() }));
    let mut pos = mics.iter().position(|m| m.name == c.device).map_or(0, |i| i + 1);
    loop {
        match s.choose("Microphone", &rows, &mut pos, "↑↓ move   enter choose   esc back")? {
            Key::Enter | Key::Space => {
                c.device = if pos == 0 { String::new() } else { mics[pos - 1].name.clone() };
                return Ok(());
            }
            Key::Back | Key::Left => return Ok(()),
            _ => {}
        }
    }
}

/// Adds or removes a language; false if no single model has it together with the others.
fn toggle(langs: &mut Vec<String>, code: &str) -> bool {
    if let Some(i) = langs.iter().position(|l| l == code) {
        langs.remove(i);
        return true;
    }
    langs.push(code.into());
    let ok = models::PACKS.iter().any(|p| models::covers(p, langs));
    if !ok {
        langs.pop();
    }
    ok
}

fn pick_langs(s: &mut Screen, c: &mut Config) -> Res<()> {
    const HINT: &str = "↑↓ move   space select (1 = main)   enter done   esc cancel";
    let mut langs = c.langs.clone();
    let mut pos = LANGS.iter().position(|l| langs.first().is_some_and(|f| f == l.0)).unwrap_or(0);
    let mut hint = HINT.to_string();
    loop {
        let rows: Vec<String> = LANGS
            .iter()
            .map(|(code, name)| {
                let mark = langs.iter().position(|l| l == code).map_or(" ".into(), |i| (i + 1).to_string());
                format!("[{mark}] {name} ({code})")
            })
            .collect();
        let key = s.choose("Languages", &rows, &mut pos, &hint)?;
        hint = HINT.into();
        let code = LANGS[pos].0;
        match key {
            Key::Space => {
                if !toggle(&mut langs, code) {
                    hint = format!("{}: no shared model, unselect the others first", [&langs[..], &[code.into()]].concat().join(" + "));
                }
            }
            Key::Enter => {
                // Enter alone is enough to pick one language
                if langs.is_empty() {
                    langs.push(code.into());
                }
                c.langs = langs;
                return Ok(());
            }
            Key::Back => return Ok(()),
            _ => {}
        }
    }
}

pub fn available() -> bool {
    stdin().is_terminal() && stdout().is_terminal()
}

/// The first questions: language and microphone.
pub fn first_run(c: &mut Config) -> Res<()> {
    let mut s = Screen::open()?;
    pick_langs(&mut s, c)?;
    pick_mic(&mut s, c)
}

/// All settings.
pub fn settings(c: &mut Config) -> Res<()> {
    let mut s = Screen::open()?;
    let mut pos = 0;
    let mut hint = String::new();
    loop {
        let mic = match audio::list().unwrap_or_default().into_iter().find(|m| m.name == c.device) {
            Some(m) => m.title,
            None if c.device.is_empty() => "System default".into(),
            None => format!("{} (not connected)", c.device),
        };
        let on = |b| if b { "on" } else { "off" };
        let words = if c.words.is_empty() { "none".into() } else { c.words.join(", ") };
        let rows = [
            format!("Microphone           {mic}"),
            format!("Languages            {}", c.langs.join(", ")),
            format!("Special words        {words}"),
            format!("Silence for --auto   {} s", c.silence),
            format!("Space after text     {}", on(c.space)),
            format!("Notifications        {}", on(c.notify)),
        ];
        let shown = if hint.is_empty() { "↑↓ move   enter change   ←→ adjust   esc save and exit" } else { &hint };
        let key = s.choose("tiny-input", &rows, &mut pos, shown)?;
        hint.clear();
        let change = matches!(key, Key::Enter | Key::Space);
        match (key, pos) {
            (Key::Back, _) => return Ok(()),
            (_, 0) if change => {
                if let Err(e) = pick_mic(&mut s, c) {
                    hint = e.to_string();
                }
            }
            (_, 1) if change => pick_langs(&mut s, c)?,
            (_, 2) if change => match &*s.ask("Names and terms, separated by commas. Empty: keep, \"-\": clear.")? {
                "" => {}
                "-" => c.words.clear(),
                list => c.set("words", list)?,
            },
            (Key::Left, 3) => c.silence = (c.silence - 0.5).max(0.5),
            (Key::Right, 3) => c.silence = (c.silence + 0.5).min(60.0),
            (_, 4) => c.space = !c.space,
            (_, 5) => c.notify = !c.notify,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys() {
        assert_eq!(keys(b"\x1b[A\x1b[B \r"), [Key::Up, Key::Down, Key::Space, Key::Enter]);
        assert_eq!(keys(b"\x1b[1;5C\x1bOD"), [Key::Left]);
        assert_eq!(keys(b"\x1b"), [Key::Back]);
        assert_eq!(keys(b"\x1b[3~q"), [Key::Back]);
    }

    #[test]
    fn every_language_has_a_model() {
        for (code, _) in LANGS {
            assert!(toggle(&mut Vec::new(), code), "{code}");
        }
        for code in models::PACKS.iter().flat_map(|p| p.split('-')) {
            assert!(LANGS.iter().any(|l| l.0 == code), "{code}");
        }
    }

    #[test]
    fn languages_of_one_model_only() {
        let mut l = vec!["ru".to_string()];
        assert!(toggle(&mut l, "en"));
        assert!(!toggle(&mut l, "de"));
        assert_eq!(l, ["ru", "en"]);
        assert!(toggle(&mut l, "ru"));
        assert_eq!(l, ["en"]);
    }
}
