//! Types text through the Wayland virtual keyboard protocol.
//!
//! The keymap looks like an ordinary one: characters sit on the printable keys of a real keyboard, US layout in group
//! 1, Russian letters and everything else in group 2. Some programs (Chromium) look at the physical key as well as at
//! its symbol, so a letter on, say, the Enter key would act as Enter. Only two groups: X11 programs lose a third.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::{fd::AsFd, unix::fs::OpenOptionsExt},
    time::Instant,
};

use wayland_client::{
    Connection, EventQueue, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Vk,
};

use crate::Res;

/// Linux key codes of the printable keys, in the order of the layouts below.
const KEYS: [u32; 47] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41,
    43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53,
];
const US: [&str; 2] = ["1234567890-=qwertyuiop[]asdfghjkl;'`\\zxcvbnm,./", "!@#$%^&*()_+QWERTYUIOP{}ASDFGHJKL:\"~|ZXCVBNM<>?"];
const RU: [&str; 2] = ["1234567890-=йцукенгшщзхъфывапролджэё\\ячсмитьбю.", "!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЁ/ЯЧСМИТЬБЮ,"];
const MORE: &str = "іІїЇєЄґҐ—–…«»“”„‘’€°";
const BACKSPACE: u32 = 14;
const SPACE: u32 = 57;
const SHIFT: u32 = 42;

/// Where a character is: key code, shift, group.
type Place = (u32, bool, u32);

struct Layout {
    us: Vec<char>,            // group 1: the plain level, then the shifted one
    other: Vec<Option<char>>, // group 2, the same way
}

impl Layout {
    fn new() -> Layout {
        let us: Vec<char> = US.concat().chars().collect();
        // Russian letters on their usual keys; what the US group has too leaves room for more
        let other = RU.concat().chars().map(|c| (!us.contains(&c)).then_some(c)).collect();
        let mut l = Layout { us, other };
        l.add(&MORE.chars().collect::<Vec<_>>());
        l
    }

    fn find(&self, c: char, group: u32) -> Option<Place> {
        if c == ' ' {
            return Some((SPACE, false, group));
        }
        let place = |i: usize, g| (KEYS[i % KEYS.len()], i >= KEYS.len(), g);
        let us = self.us.iter().position(|x| *x == c).map(|i| place(i, 0));
        us.or_else(|| self.other.iter().position(|x| *x == Some(c)).map(|i| place(i, 1)))
    }

    /// Gives places to the characters that have none; whether the keymap changed.
    fn add(&mut self, text: &[char]) -> bool {
        let missing = |l: &Layout| {
            let mut new: Vec<char> = text.iter().copied().filter(|&c| l.find(c, 0).is_none()).collect();
            new.sort();
            new.dedup();
            new
        };
        let mut new = missing(self);
        if new.is_empty() {
            return false;
        }
        if new.len() > self.other.iter().filter(|c| c.is_none()).count() {
            // full: start over with what this text needs
            self.other.fill(None);
            new = missing(self);
        }
        for (slot, c) in self.other.iter_mut().filter(|c| c.is_none()).zip(new) {
            *slot = Some(c);
        }
        true
    }

    fn keymap(&self) -> String {
        let sym = |c: Option<char>| c.map_or("NoSymbol".into(), |c| format!("U{:04X}", c as u32));
        let (mut codes, mut syms) = (String::new(), String::new());
        for (i, k) in KEYS.iter().enumerate() {
            codes += &format!("<K{k}> = {};\n", k + 8);
            syms += &format!("key <K{k}> {{ type = \"TWO_LEVEL\"");
            let j = i + KEYS.len();
            syms += &format!(", symbols[Group1] = [{}, {}]", sym(Some(self.us[i])), sym(Some(self.us[j])));
            syms += &format!(", symbols[Group2] = [{}, {}]", sym(self.other[i]), sym(self.other[j]));
            syms += " };\n";
        }
        for (k, s) in [(BACKSPACE, "BackSpace"), (SPACE, "space"), (SHIFT, "Shift_L")] {
            codes += &format!("<K{k}> = {};\n", k + 8);
            syms += &format!("key <K{k}> {{ [{s}] }};\n");
        }
        format!(
            "xkb_keymap {{\nxkb_keycodes \"tiny-input\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
             xkb_types \"tiny-input\" {{ include \"complete\" }};\nxkb_compatibility \"tiny-input\" {{ include \"complete\" }};\n\
             xkb_symbols \"tiny-input\" {{\nname[Group1] = \"tiny-input\";\n{syms}modifier_map Shift {{ <K{SHIFT}> }};\n}};\n}};\n"
        )
    }
}

struct State;
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: Manager);
delegate_noop!(State: Vk);
impl wayland_client::Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

pub struct Keyboard {
    queue: EventQueue<State>,
    vk: Vk,
    layout: Layout,
    mods: (bool, u32),
    t0: Instant,
}

impl Keyboard {
    pub fn open() -> Res<Keyboard> {
        let conn = Connection::connect_to_env().map_err(|e| format!("Wayland: {e}"))?;
        let (globals, queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
        let manager: Manager =
            globals.bind(&qh, 1..=1, ()).map_err(|_| "this compositor has no virtual keyboard protocol (works on Hyprland, Sway, niri...)")?;
        let vk = manager.create_virtual_keyboard(&seat, &qh, ());
        let mut k = Keyboard { queue, vk, layout: Layout::new(), mods: (false, 0), t0: Instant::now() };
        k.send_keymap()?;
        Ok(k)
    }

    fn sync(&mut self) -> Res<()> {
        self.queue.roundtrip(&mut State)?;
        Ok(())
    }

    fn send_keymap(&mut self) -> Res<()> {
        let mut text = self.layout.keymap().into_bytes();
        text.push(0);
        let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
        let path = std::path::Path::new(&dir).join(format!("tiny-input-keymap-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut f = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
        fs::remove_file(&path)?;
        f.write_all(&text)?;
        self.vk.keymap(1, f.as_fd(), text.len() as u32); // 1: XKB_V1
        self.vk.modifiers(0, 0, 0, 0);
        self.mods = (false, 0);
        self.sync()
    }

    fn tap(&mut self, (key, shift, group): Place) {
        if self.mods != (shift, group) {
            self.vk.modifiers(shift as u32, 0, 0, group);
            self.mods = (shift, group);
        }
        let t = self.t0.elapsed().as_millis() as u32;
        self.vk.key(t, key, 1);
        self.vk.key(t, key, 0);
    }

    /// Erases `back` characters before the cursor, then types `text`.
    pub fn edit(&mut self, back: usize, text: &str) -> Res<()> {
        // never a control character: Enter would send a message
        let text: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
        if self.layout.add(&text) {
            self.send_keymap()?;
        }
        for i in 0..back {
            self.tap((BACKSPACE, false, 0));
            if i % 32 == 31 {
                self.sync()?;
            }
        }
        for (i, c) in text.into_iter().enumerate() {
            if let Some(p) = self.layout.find(c, self.mods.1) {
                self.tap(p);
            }
            if i % 32 == 31 {
                self.sync()?;
            }
        }
        if self.mods.0 {
            self.vk.modifiers(0, 0, 0, self.mods.1);
            self.mods.0 = false;
        }
        self.sync()
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.vk.modifiers(0, 0, 0, 0);
        self.vk.destroy();
        let _ = self.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_fit_the_keys() {
        for l in US.iter().chain(&RU) {
            assert_eq!(l.chars().count(), KEYS.len(), "{l}");
        }
        let l = Layout::new();
        assert_eq!(l.find('a', 0), Some((30, false, 0)));
        assert_eq!(l.find('Ф', 0), Some((30, true, 1)));
        assert_eq!(l.find('.', 1), Some((52, false, 0)));
        assert!(MORE.chars().all(|c| l.find(c, 0).is_some()));
    }

    #[test]
    fn new_characters_get_places() {
        let mut l = Layout::new();
        assert!(!l.add(&['a', 'ж', '—']));
        assert!(l.add(&['ß', 'ß']));
        assert!(l.find('ß', 0).is_some());
        let many: Vec<char> = (0x4e00..0x4e00 + 90).filter_map(char::from_u32).collect();
        assert!(l.add(&many));
        assert!(many.iter().all(|c| l.find(*c, 0).is_some()));
    }

    /// Types into whatever window has the focus; run it by hand in a nested compositor.
    #[test]
    #[ignore]
    fn types_into_the_focused_window() {
        let mut k = Keyboard::open().unwrap();
        k.edit(0, "Привет мар Hello").unwrap();
        k.edit(9, "").unwrap();
        k.edit(0, "мир! ЁЖ, Hyprland: «тест» — їжак ß 100% (да/нет)?").unwrap();
    }
}
