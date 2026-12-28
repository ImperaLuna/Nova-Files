use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use nova_files_api::Mode;
use nova_files_disk::config_watch::ConfigWatch;
use nova_files_disk::hand_edited::lock;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use serde_json::{Value, json};

use super::file::{self, Overrides};

const FOLDER: &str = "nova";
const SOCKET: &str = "novad.sock";
const PROTOCOL: u64 = 2;
const THEME: &str = "theme";
const COLORS: &str = "colors";
const DARK: &str = "dark";
const LIGHT: &str = "light";
const THREAD_NAME: &str = "nova-files-nova";
const LINE_MAX_BYTES: u64 = 64 * 1024;
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const RESTART_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub answer: Duration,
    pub grace: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            answer: ANSWER_WAIT,
            grace: RESTART_GRACE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NovaTheme {
    pub mode: Mode,
    pub colors: Overrides,
}

pub struct NovaLink {
    line: Arc<Mutex<Line>>,
    wake: Sender<()>,
    _watch: Option<ConfigWatch>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Line {
    stream: Option<UnixStream>,
    closed: bool,
}

impl NovaLink {
    pub fn start(
        runtime: &Path,
        waits: Waits,
        on_theme: impl Fn(Option<NovaTheme>) + Send + 'static,
    ) -> io::Result<Self> {
        let folder = runtime.join(FOLDER);
        let (wake, woken) = mpsc::channel();
        let on_socket = wake.clone();
        let watch = ConfigWatch::start(folder.clone(), &[SOCKET], move |changed| {
            if changed.touches(SOCKET) {
                on_socket.send(()).ok();
            }
        })
        .map_err(|error| log::warn!("a later start of Nova won't be seen: {error}"))
        .ok();
        let line = Arc::new(Mutex::new(Line::default()));
        let follower = Follower {
            socket: folder.join(SOCKET),
            line: Arc::clone(&line),
            woken,
            waits,
            on_theme,
        };
        let thread = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || follower.run())?;
        Ok(Self {
            line,
            wake,
            _watch: watch,
            thread: Some(thread),
        })
    }
}

impl Drop for NovaLink {
    fn drop(&mut self) {
        {
            let mut line = lock(&self.line);
            line.closed = true;
            if let Some(stream) = line.stream.take() {
                stream.shutdown(Shutdown::Both).ok();
            }
        }
        self.wake.send(()).ok();
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

struct Follower<F> {
    socket: PathBuf,
    line: Arc<Mutex<Line>>,
    woken: Receiver<()>,
    waits: Waits,
    on_theme: F,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    AfterTheme,
    Unanswered,
    Apart,
}

impl<F: Fn(Option<NovaTheme>)> Follower<F> {
    fn run(&self) {
        let mut following = false;
        let mut grace_over = false;
        loop {
            let ended = self
                .connect()
                .map_or(Ended::Apart, |stream| self.hear(stream));
            if lock(&self.line).closed {
                return;
            }
            if ended == Ended::AfterTheme {
                following = true;
            } else if following && grace_over {
                (self.on_theme)(None);
                following = false;
            }
            let woken = if following || ended == Ended::Unanswered {
                self.woken.recv_timeout(self.waits.grace)
            } else {
                self.woken
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected)
            };
            grace_over = match woken {
                Ok(()) => false,
                Err(RecvTimeoutError::Timeout) => true,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
    }

    fn connect(&self) -> Option<UnixStream> {
        let stream = match connect(&self.socket) {
            Ok(stream) => stream,
            Err(error) => {
                if !matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) {
                    log::warn!("can't reach {}: {error}", self.socket.display());
                }
                return None;
            }
        };
        let mut line = lock(&self.line);
        if line.closed {
            return None;
        }
        line.stream = Some(stream.try_clone().ok()?);
        drop(line);
        Some(stream)
    }

    fn hear(&self, stream: UnixStream) -> Ended {
        let mut heard = false;
        let ended = self.listen(stream, &mut heard);
        let mut line = lock(&self.line);
        line.stream = None;
        let closed = line.closed;
        drop(line);
        match ended {
            Ok(()) if heard => Ended::AfterTheme,
            Err(error) if heard => {
                log::warn!("lost Nova's theme: {error}");
                Ended::AfterTheme
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ended::Unanswered,
            Err(error) if !closed => {
                log::warn!("can't follow Nova's theme: {error}");
                Ended::Apart
            }
            _ => Ended::Apart,
        }
    }

    fn listen(&self, mut stream: UnixStream, heard: &mut bool) -> io::Result<()> {
        stream.set_read_timeout(Some(self.waits.answer))?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        stream.write_all(subscribe().as_bytes())?;
        let mut reader = BufReader::new(stream);
        let mut text = Vec::new();
        loop {
            text.clear();
            reader
                .by_ref()
                .take(LINE_MAX_BYTES)
                .read_until(b'\n', &mut text)?;
            if text.is_empty() {
                return Ok(());
            }
            if text.last() != Some(&b'\n') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("a line was cut off or over {LINE_MAX_BYTES} bytes"),
                ));
            }
            let Some(theme) = theme_in(&text)
                .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?
            else {
                continue;
            };
            if !*heard {
                reader.get_ref().set_read_timeout(None)?;
                *heard = true;
            }
            (self.on_theme)(Some(theme));
        }
    }
}

fn subscribe() -> String {
    let request = json!({"v": PROTOCOL, "id": 1, "cmd": "subscribe", "args": {"topics": [THEME]}});
    format!("{request}\n")
}

fn connect(socket: &Path) -> io::Result<UnixStream> {
    let address = SocketAddrUnix::new(socket)?;
    let socket = rustix::net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    rustix::net::connect(&socket, &address)?;
    let stream = UnixStream::from(socket);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

fn theme_in(line: &[u8]) -> Result<Option<NovaTheme>, String> {
    let message: Value = serde_json::from_slice(line).map_err(|error| error.to_string())?;
    let version = message.get("v").and_then(Value::as_u64);
    if version != Some(PROTOCOL) {
        return Err(format!("it doesn't speak protocol {PROTOCOL}"));
    }
    if message.get("event").and_then(Value::as_str) != Some(THEME) {
        return Ok(None);
    }
    let theme = message.get("data").ok_or("a theme without data")?;
    let mode = match theme.get("mode").and_then(Value::as_str) {
        Some(DARK) => Mode::Dark,
        Some(LIGHT) => Mode::Light,
        _ => return Err("a theme that is neither dark nor light".to_owned()),
    };
    let colors = theme
        .get(COLORS)
        .and_then(Value::as_object)
        .ok_or("a theme without colors")?;
    let mut problems = Vec::new();
    let colors = file::read_colors(
        COLORS,
        colors
            .iter()
            .map(|(key, color)| (key.as_str(), color.as_str())),
        &mut problems,
    );
    for problem in problems {
        log::warn!("Nova's theme: {problem}");
    }
    Ok(Some(NovaTheme { mode, colors }))
}

#[cfg(test)]
mod tests;
