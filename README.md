# tiny-input

[Русский](README_ru.md)

Offline voice typing for Linux. Press a key, talk, and the words appear in whatever field has the focus. When the recognizer changes its mind, the wrong words are erased and retyped.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/qweme32/tiny-input/main/install.sh | sh
```

It asks for your language and microphone, downloads the model (about 33 MB) and starts a user service. Run it again to update.

Then bind a key. Hyprland:

```lua
hl.bind("SUPER + R", hl.dsp.exec_cmd("~/.local/bin/tiny-input toggle"))
```

Press once to talk, again to stop. `toggle --auto` also stops by itself when you go quiet.

Requires x86_64, PipeWire and a Wayland compositor with the virtual keyboard protocol (Hyprland, Sway, niri). GNOME and KDE do not have it.

## Settings

```sh
tiny-input config   # menu: microphone, languages, special words
tiny-input update   # get a newer model
tiny-input help     # everything else
```

Several languages work together only if one model covers them: English + Russian + Ukrainian do, Russian + German do not.

## How it works

- [TinyASR](https://github.com/dkaraush/tinyasr), Telegram's small speech model, runs on the CPU. Nothing you say leaves the computer.
- A daemon keeps the model in memory, about 65 MB. The microphone is on only while you dictate.
- Text is typed through a Wayland virtual keyboard, so the clipboard is not touched.

Do not type or move the cursor in the field while dictating: corrections erase what is right before the cursor. If you switch windows on Hyprland, typing pauses; `tiny-input last` prints the whole text.

## Build

```sh
cargo build --release
./install.sh target/release/tiny-input
```

## License

Apache-2.0. The bundled TinyASR source is Apache-2.0 too.
