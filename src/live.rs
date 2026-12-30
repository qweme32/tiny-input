//! Keeps the text in the focused window equal to what the recognizer currently believes was said.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use tinyasr::{Event, Word};

use crate::{Res, keyboard::Keyboard};

/// Final sentences plus the draft of the current one.
#[derive(Default)]
pub struct Transcript {
    done: String,
    draft: String,
}

fn append(s: &mut String, words: &[Word]) {
    for w in words {
        if !w.join && !s.is_empty() && !s.ends_with(' ') {
            s.push(' ');
        }
        s.push_str(&w.text.replace('\n', " "));
    }
}

impl Transcript {
    pub fn apply(&mut self, events: Vec<Event>) {
        for e in events {
            match e {
                Event::Commit(words) => {
                    append(&mut self.done, &words);
                    self.draft.clear();
                }
                Event::Replace(words) => {
                    self.done.clear();
                    append(&mut self.done, &words);
                }
                Event::Partial { open, tail } => {
                    // joined onto the final text, so that words written without a space stay together
                    let mut all = self.done.clone();
                    append(&mut all, &open);
                    append(&mut all, &tail);
                    // "..." only marks a pause; it would come and go
                    let cut = all.trim_end_matches(['.', '…']).len();
                    if all[cut..].contains("..") || all[cut..].contains('…') {
                        all.truncate(cut.max(self.done.len()));
                    }
                    self.draft = all.split_off(self.done.len());
                }
                Event::Eou { .. } => {}
            }
        }
    }

    pub fn text(&self) -> String {
        format!("{}{}", self.done, self.draft)
    }
}

/// What turns `old` into `new`: characters to erase at the end, then text to type.
pub fn diff<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let same: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    (old[same..].chars().count(), &new[same..])
}

/// X11 programs may ignore the keymap of a virtual keyboard and read keys by the system layout, which has no such marks.
fn plain(text: &str) -> String {
    text.replace(['«', '»', '“', '”', '„'], "\"").replace(['‘', '’'], "'").replace(['—', '–'], "-").replace('…', "...")
}

#[derive(PartialEq)]
struct Window {
    address: String,
    x11: bool,
}

/// The focused window, where the compositor can tell (Hyprland).
fn focused() -> Option<Window> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let mut s = UnixStream::connect(std::path::Path::new(&dir).join("hypr").join(sig).join(".socket.sock")).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
    s.write_all(b"activewindow").ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    // "Window 55cd1a606bd0 -> title: ..."
    let out = String::from_utf8_lossy(&out);
    Some(Window {
        address: out.split_whitespace().nth(1).unwrap_or_default().into(),
        x11: out.lines().any(|l| l.trim() == "xwayland: 1"),
    })
}

/// Words sometimes vanish for one step and come back; wait this long before erasing without a replacement.
const SHRINK_DELAY: Duration = Duration::from_millis(400);

pub struct Field {
    keyboard: Keyboard,
    window: Option<Window>,
    typed: String,
    shrink: Option<Instant>,
}

impl Field {
    pub fn open() -> Res<Field> {
        Ok(Field { keyboard: Keyboard::open()?, window: focused(), typed: String::new(), shrink: None })
    }

    /// Edits the field to say `text`. Does nothing while another window has the focus; returns whether the field is up
    /// to date.
    pub fn show(&mut self, text: &str, last: bool) -> Res<bool> {
        let plain = self.window.as_ref().is_some_and(|w| w.x11).then(|| plain(text));
        let text = plain.as_deref().unwrap_or(text);
        if text == self.typed {
            self.shrink = None;
            return Ok(true);
        }
        if !last && self.typed.starts_with(text) {
            if self.shrink.get_or_insert_with(Instant::now).elapsed() < SHRINK_DELAY {
                return Ok(false);
            }
        }
        self.shrink = None;
        if focused() != self.window {
            return Ok(false);
        }
        let (back, add) = diff(&self.typed, text);
        self.keyboard.edit(back, add)?;
        self.typed = text.into();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<Word> {
        s.split(' ').map(|w| Word { text: w.into(), start: 0.0, end: 0.0, join: false }).collect()
    }

    #[test]
    fn plain_marks() {
        assert_eq!(plain("«Да» — „нет“…"), "\"Да\" - \"нет\"...");
    }

    #[test]
    fn minimal_edits() {
        assert_eq!(diff("", "Привет"), (0, "Привет"));
        assert_eq!(diff("Привет мар", "Привет, мир"), (4, ", мир"));
        assert_eq!(diff("Привет мир", "Привет"), (4, ""));
        assert_eq!(diff("да", "да"), (0, ""));
    }

    #[test]
    fn drafts_are_replaced_and_commits_stay() {
        let mut t = Transcript::default();
        t.apply(vec![Event::Partial { open: words("Привет"), tail: words("мар") }]);
        assert_eq!(t.text(), "Привет мар");
        t.apply(vec![Event::Commit(words("Привет, мир.")), Event::Partial { open: vec![], tail: words("Как") }]);
        assert_eq!(t.text(), "Привет, мир. Как");
        t.apply(vec![Event::Partial { open: words("Как дела..."), tail: vec![] }]);
        assert_eq!(t.text(), "Привет, мир. Как дела");
        t.apply(vec![Event::Partial { open: vec![], tail: vec![] }]);
        assert_eq!(t.text(), "Привет, мир.");
    }
}
