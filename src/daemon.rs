//! Keeps the model in memory and takes commands on a Unix socket.

use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
    },
    thread::JoinHandle,
    time::Duration,
};

use crate::{
    Res,
    config::Config,
    dictation::{self, CANCEL, RUN, STOP},
    models::Engine,
};

fn socket() -> Res<PathBuf> {
    Ok(PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?).join("tiny-input.sock"))
}

/// Sends a command to the daemon; `None` when it is not running.
pub fn send(cmd: &str) -> Res<Option<String>> {
    let Ok(mut s) = UnixStream::connect(socket()?) else { return Ok(None) };
    writeln!(s, "{cmd}")?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    match out.strip_prefix("error: ") {
        Some(e) => Err(e.trim().into()),
        None => Ok(Some(out)),
    }
}

struct Job {
    ctl: Arc<AtomicU8>,
    done: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

struct Daemon {
    engine: Arc<Engine>,
    job: Option<Job>,
    last: Arc<Mutex<String>>,
}

fn notify(on: bool, text: &str, ms: u32) {
    if on {
        let child = Command::new("notify-send")
            .args(["-a", "tiny-input", "-e", "-t", &ms.to_string(), "tiny-input", text])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut c) = child {
            std::thread::spawn(move || c.wait());
        }
    }
}

impl Daemon {
    fn listening(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.done.load(Relaxed) && j.ctl.load(Relaxed) == RUN)
    }

    fn end(&mut self, how: u8) {
        if let Some(j) = &self.job {
            j.ctl.store(how, Relaxed);
        }
    }

    /// Waits for a stopped dictation to finish typing.
    fn join(&mut self) {
        if let Some(j) = self.job.take() {
            let _ = j.thread.join();
        }
    }

    fn start(&mut self, auto: bool) {
        self.join();
        let (ctl, done) = (Arc::new(AtomicU8::new(RUN)), Arc::new(AtomicBool::new(false)));
        let (e, c, d, last) = (self.engine.clone(), ctl.clone(), done.clone(), self.last.clone());
        let thread = std::thread::spawn(move || {
            notify(e.cfg.notify, "Listening…", 1200);
            match dictation::run(&e, &c, auto) {
                Ok(text) if text.is_empty() => {}
                Ok(text) => *last.lock().unwrap() = text,
                Err(err) => {
                    eprintln!("error: {err}");
                    notify(e.cfg.notify, &err.to_string(), 5000);
                }
            }
            d.store(true, Relaxed);
        });
        self.job = Some(Job { ctl, done, thread });
    }

    fn command(&mut self, cmd: &str) -> Res<String> {
        let auto = cmd.ends_with(" --auto");
        match cmd.trim_end_matches(" --auto") {
            "start" if self.listening() => {}
            "toggle" if self.listening() => self.end(STOP),
            "start" | "toggle" => self.start(auto),
            "stop" if self.listening() => self.end(STOP),
            "cancel" => self.end(CANCEL),
            "stop" => {}
            "status" => return Ok(if self.listening() { "listening\n" } else { "idle\n" }.into()),
            "last" => return Ok(format!("{}\n", self.last.lock().unwrap())),
            "reload" => {
                let new = Engine::load(Config::load()?)?;
                self.end(STOP);
                self.join();
                self.engine = Arc::new(new);
            }
            _ => return Err(format!("unknown command {cmd:?}").into()),
        }
        Ok(String::new())
    }
}

pub fn serve() -> Res<()> {
    let path = socket()?;
    if UnixStream::connect(&path).is_ok() {
        return Err("the daemon is already running".into());
    }
    let engine = Arc::new(Engine::load(Config::load()?)?);
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    eprintln!("ready: {}", engine.cfg.langs.join(","));
    let mut d = Daemon { engine, job: None, last: Default::default() };
    for s in listener.incoming() {
        let Ok(mut s) = s else { continue };
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut line = String::new();
        if BufReader::new((&s).take(256)).read_line(&mut line).is_err() || line.is_empty() {
            continue;
        }
        let answer = d.command(line.trim()).unwrap_or_else(|e| format!("error: {e}\n"));
        let _ = s.write_all(answer.as_bytes());
    }
    Ok(())
}
