#![expect(
    clippy::unreadable_literal,
    reason = "colors are written as 0xRRGGBB, as in a theme file"
)]

use std::fs;
use std::os::unix::net::UnixListener;

use nova_files_api::{Color, PaletteKey};
use nova_files_test_folder::TestFolder;

use super::*;

const WAIT: Duration = Duration::from_secs(10);
const PATIENT: Waits = Waits {
    answer: WAIT,
    grace: WAIT,
};
const HASTY: Waits = Waits {
    answer: Duration::from_secs(1),
    grace: Duration::from_millis(50),
};
const HELLO: &str = r#"{"v":2,"event":"hello","data":{"daemon":"0.1.0"}}"#;
const SUBSCRIBED: &str = r#"{"v":2,"id":1,"result":null}"#;

fn theme_line(mode: &str, primary: &str) -> String {
    format!(
        r##"{{"v":2,"event":"theme","data":{{"id":"carbonfox","name":"Carbonfox","mode":"{mode}","colors":{{"glassTint":"#0A0807","primary":"{primary}","swatch8":"#9C7C02"}}}}}}"##
    )
}

struct Nova {
    listener: UnixListener,
}

impl Nova {
    fn start(runtime: &Path) -> Self {
        let folder = runtime.join(FOLDER);
        fs::create_dir_all(&folder).unwrap();
        fs::remove_file(folder.join(SOCKET)).ok();
        Self {
            listener: UnixListener::bind(folder.join(SOCKET)).unwrap(),
        }
    }

    fn greet(&self) -> UnixStream {
        let (mut client, _) = self.listener.accept().unwrap();
        say(&mut client, HELLO);
        let mut asked = String::new();
        BufReader::new(client.try_clone().unwrap())
            .read_line(&mut asked)
            .unwrap();
        assert_eq!(asked, subscribe());
        say(&mut client, SUBSCRIBED);
        client
    }
}

fn say(client: &mut UnixStream, line: &str) {
    client.write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn follow(runtime: &Path, waits: Waits) -> (NovaLink, Receiver<Option<NovaTheme>>) {
    let (sender, themes) = mpsc::channel();
    let link = NovaLink::start(runtime, waits, move |theme| {
        sender.send(theme).ok();
    })
    .unwrap();
    (link, themes)
}

fn next_primary(themes: &Receiver<Option<NovaTheme>>) -> Option<(Mode, Color)> {
    let theme = themes.recv_timeout(WAIT).unwrap()?;
    Some((theme.mode, theme.colors.colors[&PaletteKey::Primary]))
}

#[test]
fn a_running_nova_s_theme_is_followed_as_it_changes() {
    let runtime = TestFolder::new("nova-running");
    let nova = Nova::start(runtime.path());
    let (link, themes) = follow(runtime.path(), PATIENT);
    let mut client = nova.greet();
    say(&mut client, &theme_line("dark", "#123456"));
    assert_eq!(next_primary(&themes), Some((Mode::Dark, Color(0x123456))));
    say(&mut client, &theme_line("light", "#654321"));
    assert_eq!(next_primary(&themes), Some((Mode::Light, Color(0x654321))));
    drop(link);
    assert!(themes.recv().is_err());
}

#[test]
fn a_nova_that_starts_later_is_found() {
    let runtime = TestFolder::new("nova-later");
    let (_link, themes) = follow(runtime.path(), PATIENT);
    let nova = Nova::start(runtime.path());
    let mut client = nova.greet();
    say(&mut client, &theme_line("dark", "#123456"));
    assert_eq!(next_primary(&themes), Some((Mode::Dark, Color(0x123456))));
}

#[test]
fn a_restart_goes_from_theme_to_theme() {
    let runtime = TestFolder::new("nova-restart");
    let nova = Nova::start(runtime.path());
    let (_link, themes) = follow(runtime.path(), PATIENT);
    let mut client = nova.greet();
    say(&mut client, &theme_line("dark", "#123456"));
    next_primary(&themes);
    drop((client, nova));
    let mut client = Nova::start(runtime.path()).greet();
    say(&mut client, &theme_line("dark", "#654321"));
    assert_eq!(next_primary(&themes), Some((Mode::Dark, Color(0x654321))));
}

#[test]
fn a_nova_that_stays_away_gives_its_theme_up() {
    let runtime = TestFolder::new("nova-gone");
    let nova = Nova::start(runtime.path());
    let (_link, themes) = follow(runtime.path(), HASTY);
    let mut client = nova.greet();
    say(&mut client, &theme_line("dark", "#123456"));
    next_primary(&themes);
    drop((client, nova));
    assert_eq!(next_primary(&themes), None);
}

#[test]
fn a_nova_too_slow_to_answer_is_asked_again() {
    let runtime = TestFolder::new("nova-slow");
    let nova = Nova::start(runtime.path());
    let (_link, themes) = follow(runtime.path(), HASTY);
    let (_unanswered, _) = nova.listener.accept().unwrap();
    let mut client = nova.greet();
    say(&mut client, &theme_line("dark", "#123456"));
    assert_eq!(next_primary(&themes), Some((Mode::Dark, Color(0x123456))));
}

#[test]
fn only_a_theme_in_a_known_protocol_is_read() {
    let read = |line: &str| theme_in(line.as_bytes());
    assert_eq!(read(HELLO), Ok(None));
    assert_eq!(read(SUBSCRIBED), Ok(None));
    let theme = read(&theme_line("light", "#123456")).unwrap().unwrap();
    assert_eq!(theme.mode, Mode::Light);
    assert_eq!(theme.colors.swatches[7], Some(Color(0x9C7C02)));
    let odd = read(&theme_line("dark", "orange")).unwrap().unwrap();
    assert!(odd.colors.colors.is_empty());
    for bad in [
        "not JSON",
        r#"{"v":3,"event":"theme","data":{"mode":"dark","colors":{}}}"#,
        r#"{"v":2,"event":"theme"}"#,
        r#"{"v":2,"event":"theme","data":{"mode":"dim","colors":{}}}"#,
        r#"{"v":2,"event":"theme","data":{"mode":"dark"}}"#,
    ] {
        assert!(read(bad).is_err(), "{bad}");
    }
}
