//! Microphone audio (16 kHz mono f32) from `pw-record`.

use std::{
    fs::File,
    io::Read,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use crate::Res;

pub struct Mic {
    child: Option<Child>,
    pub rx: Receiver<Vec<f32>>,
}

/// Bytes of 20 ms.
const BLOCK: usize = 320 * 4;

impl Mic {
    pub fn open(device: &str) -> Res<Mic> {
        // for tests: a raw f32 file played in real time instead of the microphone
        if let Some(path) = std::env::var_os("TINY_INPUT_AUDIO") {
            return Ok(Mic { child: None, rx: pump(File::open(path)?, true) });
        }
        let mut c = Command::new("pw-record");
        c.args(["--raw", "--format=f32", "--rate=16000", "--channels=1", "--latency=20ms", "--media-role=Communication"]);
        if !device.is_empty() {
            c.args(["--target", device]);
        }
        let mut child = c.arg("-").stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|e| format!("pw-record: {e}"))?;
        let out = child.stdout.take().unwrap();
        Ok(Mic { child: Some(child), rx: pump(out, false) })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[derive(Debug)]
pub struct Source {
    /// The PipeWire node name: what the `device` setting holds.
    pub name: String,
    pub title: String,
    pub default: bool,
}

/// The microphones PipeWire has now.
pub fn list() -> Res<Vec<Source>> {
    let out = Command::new("pw-dump").output().map_err(|e| format!("pw-dump: {e}"))?;
    parse(&serde_json::from_slice(&out.stdout)?)
}

fn parse(dump: &serde_json::Value) -> Res<Vec<Source>> {
    let all = dump.as_array().ok_or("unexpected answer from pw-dump")?;
    let default = all
        .iter()
        .filter(|o| o["props"]["metadata.name"] == "default")
        .flat_map(|o| o["metadata"].as_array().into_iter().flatten())
        .find(|m| m["key"] == "default.audio.source")
        .and_then(|m| m["value"]["name"].as_str());
    let mut found: Vec<Source> = all
        .iter()
        .map(|o| &o["info"]["props"])
        .filter(|p| matches!(p["media.class"].as_str(), Some("Audio/Source" | "Audio/Source/Virtual")))
        .filter_map(|p| {
            let name = p["node.name"].as_str()?;
            let title = p["node.description"].as_str().unwrap_or(name);
            Some(Source { name: name.into(), title: title.into(), default: Some(name) == default })
        })
        .collect();
    found.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(found)
}

fn pump(mut src: impl Read + Send + 'static, paced: bool) -> Receiver<Vec<f32>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; BLOCK];
        while src.read_exact(&mut buf).is_ok() {
            let pcm = buf.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            if tx.send(pcm).is_err() {
                break;
            }
            if paced {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_microphones() {
        let dump = serde_json::json!([
            {"info": {"props": {"media.class": "Audio/Source", "node.name": "usb", "node.description": "USB Mic"}}},
            {"info": {"props": {"media.class": "Audio/Source/Internal", "node.name": "raw"}}},
            {"info": {"props": {"media.class": "Audio/Sink", "node.name": "out"}}},
            {"info": null},
            {"props": {"metadata.name": "default"}, "metadata": [{"key": "default.audio.source", "value": {"name": "usb"}}]}
        ]);
        let l = super::parse(&dump).unwrap();
        assert_eq!(l.len(), 1);
        assert!(l[0].name == "usb" && l[0].title == "USB Mic" && l[0].default);
    }
}
