//! One dictation: microphone in, text in the focused window out.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::Relaxed},
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};

use tinyasr::{DEFAULT_CONTEXT_SCORE, Options, Session, VadState};

use crate::{
    Res,
    audio::Mic,
    live::{Field, Transcript},
    models::Engine,
};

pub const RUN: u8 = 0;
pub const STOP: u8 = 1;
pub const CANCEL: u8 = 2;

const RATE: f32 = tinyasr::SAMPLE_RATE as f32;
/// Samples per voice activity decision.
const VAD_CHUNK: usize = 512;
/// Audio still taken after `stop`, for the end of the last word.
const TAIL: Duration = Duration::from_millis(200);
/// A microphone left on by mistake is turned off after this much silence (s): long enough to think.
const FORGOTTEN: f32 = 300.0;
/// An `--auto` dictation gives up when nothing is said for this long (s).
const NOTHING_SAID: f32 = 8.0;
/// Seconds of speech after which the language is checked, and how sure the detector must be to change it.
const LANG_CHECKS: [(f32, f32); 2] = [(1.5, 0.8), (4.0, 0.7)];

fn session<'m>(e: &'m Engine, lang: &str) -> Res<Session<'m>> {
    let mut s = Session::new(&e.models, lang, Options::default())?;
    if !e.cfg.words.is_empty() {
        let words: Vec<&str> = e.cfg.words.iter().map(String::as_str).collect();
        s.set_context_phrases(&words, DEFAULT_CONTEXT_SCORE);
    }
    Ok(s)
}

/// Runs until stopped; returns the text.
pub fn run(e: &Engine, ctl: &Arc<AtomicU8>, auto: bool) -> Res<String> {
    let mut field = Field::open()?;
    let mic = Mic::open(&e.cfg.device)?;
    let mut lang = e.cfg.langs[0].clone();
    let mut asr = session(e, &lang)?;
    let mut text = Transcript::default();

    let (mut vad, mut vad_buf) = (VadState::new(), Vec::new());
    let (mut spoken, mut silent) = (0.0f32, 0.0f32);
    let mut heard: Vec<f32> = Vec::new(); // kept until the language is settled
    let mut checks = if e.lid.is_some() { &LANG_CHECKS[..] } else { &[] };
    let mut stop_at: Option<Instant> = None;
    let mut got_audio = false;

    loop {
        let state = ctl.load(Relaxed);
        if state == CANCEL {
            field.show("", true)?;
            return Ok(String::new());
        }
        if state == STOP && Instant::now() >= *stop_at.get_or_insert_with(|| Instant::now() + TAIL) {
            break;
        }
        let mut pcm = match mic.rx.recv_timeout(Duration::from_millis(50)) {
            Ok(pcm) => pcm,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) if got_audio => break,
            Err(RecvTimeoutError::Disconnected) => return Err("no audio from the microphone".into()),
        };
        got_audio = true;
        pcm.extend(mic.rx.try_iter().flatten()); // catch up

        vad_buf.extend_from_slice(&pcm);
        let whole = vad_buf.len() / VAD_CHUNK * VAD_CHUNK;
        for c in vad_buf.drain(..whole).collect::<Vec<f32>>().chunks_exact(VAD_CHUNK) {
            let dt = VAD_CHUNK as f32 / RATE;
            if e.vad.chunk(&mut vad, c) > 0.5 {
                spoken += dt;
                silent = 0.0;
            } else {
                silent += dt;
            }
        }
        if !checks.is_empty() {
            heard.extend_from_slice(&pcm);
        }

        text.apply(asr.push(&pcm));

        if let Some(&(_, sure)) = checks.first().filter(|c| spoken >= c.0) {
            checks = &checks[1..];
            if let Some(new) = other_language(e, &heard, &lang, sure) {
                // say it all again in the right language; the field is corrected like any other mistake
                lang = new;
                asr = session(e, &lang)?;
                text = Transcript::default();
                text.apply(asr.push(&heard));
            }
            if checks.is_empty() {
                heard = Vec::new();
            }
        }
        field.show(&text.text(), false)?;

        let said = spoken >= 0.2;
        let limit = match (auto, said) {
            (true, true) => e.cfg.silence,
            (true, false) => NOTHING_SAID,
            (false, _) => FORGOTTEN,
        };
        if silent >= limit {
            break;
        }
    }
    drop(mic);

    // too short for the checks above
    if checks.len() == LANG_CHECKS.len()
        && let Some(new) = other_language(e, &heard, &lang, 0.85)
    {
        asr = session(e, &new)?;
        text = Transcript::default();
        text.apply(asr.push(&heard));
    }
    text.apply(asr.finish());
    let mut out = text.text();
    if e.cfg.space && !out.is_empty() {
        out.push(' ');
    }
    if !field.show(&out, true)? {
        eprintln!("the window lost focus: the text there may be incomplete, see `tiny-input last`");
    }
    Ok(out.trim_end().into())
}

fn other_language(e: &Engine, pcm: &[f32], now: &str, sure: f32) -> Option<String> {
    let langs: Vec<&str> = e.cfg.langs.iter().map(String::as_str).collect();
    let (lang, p) = e.lid.as_ref()?.detect(pcm, &langs)?;
    (lang != now && p >= sure).then_some(lang)
}
