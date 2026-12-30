//! Model files: found and downloaded from Hugging Face, checked, unpacked.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

use sha2::{Digest, Sha256};
use tinyasr::{Models, Vad, lid};

use crate::{Res, config::{Config, models_dir}};

const REPO: &str = "https://huggingface.co";
const NAME: &str = "TelegramMessenger/TinyASR";
/// The language packs, for the settings menu; downloads go by the live list.
#[rustfmt::skip]
pub const PACKS: [&str; 38] = [
    "am", "ar", "be", "bg-sr-hr-bs-sl-mk", "bn", "el", "en-es-it-pt", "en-fa", "en-km", "en-ru-uk", "fa", "fr-de", "gu-bn-pa-si-or-as", "he", "hi-mr-ur", "hu-fi-et", "id-ms", "ja", "ka-hy", "kk-ky", "ko", "ku", "lt-lv", "mn", "my", "nl-sv-no-da-is-af", "pl-cs-sk", "ro-sq", "ta-te-kn-ml", "tg", "th-lo", "tk", "tr-az", "tt-ba", "uz", "vi", "yue", "zh",
];
const VAD: &str = "silero_vad.onnx";
const LID: &str = "tinylid.bin";

pub struct Engine {
    pub models: Models,
    pub vad: Vad,
    pub lid: Option<lid::Model>,
    pub cfg: Config,
}

/// Whether a language pack such as "en-ru-uk" has all the languages.
pub fn covers(pack: &str, langs: &[String]) -> bool {
    langs.iter().all(|l| {
        let base = l.split(['-', '_']).next().unwrap_or(l);
        pack.split('-').any(|p| p.eq_ignore_ascii_case(base))
    })
}

fn installed_pack(dir: &Path, langs: &[String]) -> Option<PathBuf> {
    let mut packs: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    packs.retain(|p| p.extension().is_some_and(|e| e == "tzf") && covers(&p.file_stem().unwrap_or_default().to_string_lossy(), langs));
    packs.sort();
    packs.into_iter().next()
}

impl Engine {
    pub fn load(cfg: Config) -> Res<Engine> {
        let dir = models_dir();
        let missing = || format!("no model for {}: run `tiny-input setup`", cfg.langs.join(","));
        let pack = installed_pack(&dir, &cfg.langs).ok_or_else(missing)?;
        let vad_file = dir.join(VAD);
        let vad_bytes = fs::read(&vad_file).map_err(|_| missing())?;
        let mut models = Models::load_file(&pack, &vad_file).map_err(|e| format!("{}: {e}", pack.display()))?;
        models.set_threads(cfg.threads);
        let lid = if cfg.langs.len() > 1 {
            let bytes = fs::read(dir.join(LID)).map_err(|_| missing())?;
            let mut m = lid::Model::from_bytes(&bytes)?;
            m.set_vad(&vad_bytes)?;
            m.set_threads(cfg.threads);
            Some(m)
        } else {
            None
        };
        Ok(Engine { models, vad: Vad::from_onnx(&vad_bytes)?, lid, cfg })
    }
}

fn curl(url: &str, extra: &[&str]) -> Command {
    let mut c = Command::new("curl");
    c.args(["-fL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--connect-timeout", "15"]).args(extra).arg(url);
    c
}

struct Remote {
    file: String, // "en-ru-uk.tzf.gz"
    sha256: String,
    size: u64,
}

fn remote_files() -> Res<Vec<Remote>> {
    let out = curl(&format!("{REPO}/api/models/{NAME}/tree/main/models"), &["-sS"])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("cannot list models: {}", String::from_utf8_lossy(&out.stderr).trim()).into());
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let files = json.as_array().ok_or("unexpected answer from Hugging Face")?;
    Ok(files
        .iter()
        .filter_map(|f| {
            let file = f["path"].as_str()?.strip_prefix("models/")?;
            let sha256 = f["lfs"]["oid"].as_str()?;
            // the name becomes a local path
            let safe = file.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !file.starts_with('.');
            safe.then(|| Remote { file: file.into(), sha256: sha256.into(), size: f["size"].as_u64().unwrap_or(0) })
        })
        .collect())
}

fn sha256(path: &Path) -> Res<String> {
    let (mut f, mut h, mut buf) = (fs::File::open(path)?, Sha256::new(), vec![0; 1 << 16]);
    loop {
        match f.read(&mut buf)? {
            0 => break,
            n => h.update(&buf[..n]),
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads the files the settings need that are missing or outdated. A new file replaces the old one only after its
/// checksum matched and the library could read it. Returns whether anything changed.
pub fn sync(cfg: &Config) -> Res<bool> {
    let dir = models_dir();
    fs::create_dir_all(&dir)?;
    let remote = remote_files()?;
    let pack = remote
        .iter()
        .filter(|r| r.file.strip_suffix(".tzf.gz").is_some_and(|p| covers(p, &cfg.langs)))
        .min_by_key(|r| &r.file)
        .ok_or_else(|| {
            let packs: Vec<&str> = remote.iter().filter_map(|r| r.file.strip_suffix(".tzf.gz")).collect();
            format!("no single language pack has {}; packs: {}", cfg.langs.join(","), packs.join(", "))
        })?;
    let find = |name: &str| remote.iter().find(|r| r.file == format!("{name}.gz")).ok_or_else(|| format!("{name} is not in the model repository"));
    let mut wanted = vec![find(VAD)?, pack];
    if cfg.langs.len() > 1 {
        wanted.push(find(LID)?);
    }
    let mut changed = false;
    for r in wanted {
        let name = r.file.trim_end_matches(".gz");
        let (target, stamp) = (dir.join(name), dir.join(format!("{name}.sha256")));
        if target.exists() && fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == r.sha256) {
            println!("{name}: up to date");
            continue;
        }
        println!("{name}: downloading {:.1} MB", r.size as f64 / 1e6);
        let (gz, new) = (dir.join(format!("{name}.gz.part")), dir.join(format!("{name}.part")));
        let result = fetch(r, &gz, &new).and_then(|()| check(name, &new, &dir));
        let _ = fs::remove_file(&gz);
        if let Err(e) = result {
            let _ = fs::remove_file(&new);
            return Err(format!("{name}: {e}").into());
        }
        fs::rename(&new, &target)?;
        fs::write(&stamp, &r.sha256)?;
        changed = true;
    }
    Ok(changed)
}

fn fetch(r: &Remote, gz: &Path, out: &Path) -> Res<()> {
    let url = format!("{REPO}/{NAME}/resolve/main/models/{}", r.file);
    let ok = curl(&url, &["--progress-bar"]).arg("-o").arg(gz).status().map_err(|e| format!("curl: {e}"))?;
    if !ok.success() {
        return Err("download failed".into());
    }
    if sha256(gz)? != r.sha256 {
        return Err("checksum mismatch".into());
    }
    let mut w = std::io::BufWriter::new(fs::File::create(out)?);
    std::io::copy(&mut flate2::read::GzDecoder::new(fs::File::open(gz)?), &mut w)?;
    Ok(w.flush()?)
}

/// This build of the library must be able to read the file.
fn check(name: &str, new: &Path, dir: &Path) -> Res<()> {
    let hint = |e: &str| format!("this version of tiny-input cannot read it ({e}); the old file is kept");
    match name {
        VAD => drop(Vad::from_onnx(&fs::read(new)?).map_err(hint)?),
        LID => drop(lid::Model::from_bytes(&fs::read(new)?).map_err(hint)?),
        _ => drop(Models::load_file(new, dir.join(VAD)).map_err(hint)?),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::covers;

    #[test]
    fn packs() {
        let l = |s: &str| s.split(',').map(String::from).collect::<Vec<_>>();
        assert!(covers("en-ru-uk", &l("ru,en")));
        assert!(!covers("en-ru-uk", &l("ru,de")));
        assert!(covers("uz", &l("uz-Cyrl")));
        assert!(!covers("silero_vad", &l("si")));
    }
}
