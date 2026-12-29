#![expect(
    clippy::unreadable_literal,
    reason = "colors are written as 0xRRGGBB, as in a theme file"
)]

use std::fs;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use nova_files_api::{Color, DesktopLook, Envelope, Palette, PaletteKey};
use nova_files_settings_api::{SettingChange, Settings};
use nova_files_settings_core::Store as SettingsStore;
use nova_files_test_folder::TestFolder;

use super::*;

const SETTINGS_LISTENER: ClientId = ClientId(u64::MAX);

const WAIT: Duration = Duration::from_secs(5);
const LONG_COMMENT: usize = 4096;

fn temp(name: &str) -> (TestFolder, PathBuf) {
    let folder = TestFolder::new(&format!("theme-{name}"));
    let path = folder.path().to_path_buf();
    fs::create_dir_all(config_watch::folder(&path)).unwrap();
    (folder, path)
}

struct Inbox(Mutex<Sender<Event>>);

impl EventSink for Inbox {
    fn deliver_envelope(&self, envelope: Envelope) -> Result<(), ClientGone> {
        let event = envelope.open::<Event>().map_err(|_| ClientGone)?;
        lock(&self.0).send(event).map_err(|_| ClientGone)
    }
}

fn inbox() -> (Arc<dyn EventSink>, Receiver<Event>) {
    let (sender, events) = mpsc::channel();
    (Arc::new(Inbox(Mutex::new(sender))), events)
}

fn next(events: &Receiver<Event>) -> Arc<Theme> {
    let Event::Theme(theme) = events.recv_timeout(WAIT).unwrap();
    theme
}

fn carbonfox(mode: Mode) -> Theme {
    Theme {
        mode,
        palette: Palette::carbonfox(mode),
    }
}

#[test]
fn without_a_file_the_theme_is_dark_carbonfox() {
    let (_config_folder, config) = temp("none");
    let store = Store::open(Some(&config));
    let (events, received) = inbox();
    store.listen(ClientId(0), &events);
    assert_eq!(*next(&received), carbonfox(Mode::Dark));
    drop(store);
    let store = Store::open(None);
    store.listen(ClientId(0), &events);
    assert_eq!(*next(&received), carbonfox(Mode::Dark));
}

#[test]
fn the_file_sets_its_colors_over_carbonfox() {
    let (_config_folder, config) = temp("file");
    let path = config_watch::folder(&config).join(FILE);
    fs::write(&path, "[dark]\nprimary = \"#123456\"\n").unwrap();
    let store = Store::open(Some(&config));
    let (events, received) = inbox();
    store.listen(ClientId(0), &events);
    let theme = next(&received);
    assert_eq!(theme.palette.primary, Color(0x123456));
    assert_eq!(theme.palette.bg, carbonfox(Mode::Dark).palette.bg);
    fs::write(&path, "[dark]\nprimary = \"#654321\"\n").unwrap();
    assert_eq!(next(&received).palette.primary, Color(0x654321));
}

#[test]
fn the_appearance_setting_picks_dark_or_light() {
    let (_config_folder, config) = temp("appearance");
    fs::write(
        config_watch::folder(&config).join(FILE),
        "[light]\nprimary = \"#ABCDEF\"\n",
    )
    .unwrap();
    let store = Store::open(Some(&config));
    let settings = SettingsStore::open(Some(&config));
    settings.listen(SETTINGS_LISTENER, &store.follower());
    let (events, received) = inbox();
    store.listen(ClientId(0), &events);
    assert_eq!(next(&received).mode, Mode::Dark);

    settings.change(SettingChange::Appearance(Appearance::Light));
    let light = next(&received);
    assert_eq!(light.mode, Mode::Light);
    let expected = Palette {
        primary: Color(0xABCDEF),
        ..Palette::carbonfox(Mode::Light)
    };
    assert_eq!(light.palette, expected);

    settings.change(SettingChange::Thumbnails(
        nova_files_settings_api::Thumbnails::Hidden,
    ));
    settings.change(SettingChange::Appearance(Appearance::System));
    assert_eq!(next(&received).mode, Mode::Dark);
    assert!(received.recv_timeout(config_watch::QUIET * 3).is_err());
    drop(settings);
}

#[test]
fn system_follows_the_desktop_and_its_accent_is_primary_unless_the_file_sets_one() {
    let (_config_folder, config) = temp("desktop");
    fs::write(
        config_watch::folder(&config).join(FILE),
        "[dark]\nprimary = \"#ABCDEF\"\n",
    )
    .unwrap();
    let store = Store::open(Some(&config));
    let settings = SettingsStore::open(Some(&config));
    settings.listen(SETTINGS_LISTENER, &store.follower());
    let (events, received) = inbox();
    store.listen(ClientId(0), &events);
    next(&received);
    settings.change(SettingChange::Appearance(Appearance::System));
    let accent = Color(0x3584E4);
    store.follow_desktop(DesktopLook {
        mode: Some(Mode::Light),
        accent: Some(accent),
    });
    let light = next(&received);
    assert_eq!(light.mode, Mode::Light);
    let expected = Palette {
        primary: accent,
        ..Palette::carbonfox(Mode::Light)
    };
    assert_eq!(light.palette, expected);

    store.follow_desktop(DesktopLook {
        mode: Some(Mode::Dark),
        accent: Some(accent),
    });
    let dark = next(&received);
    assert_eq!(dark.mode, Mode::Dark);
    assert_eq!(dark.palette.primary, Color(0xABCDEF));

    settings.change(SettingChange::Appearance(Appearance::Light));
    assert_eq!(next(&received).mode, Mode::Light);
    store.follow_desktop(DesktopLook {
        mode: Some(Mode::Dark),
        accent: Some(accent),
    });
    assert!(received.recv_timeout(config_watch::QUIET * 3).is_err());
    drop(settings);
}

#[test]
fn a_client_that_left_hears_nothing_and_a_gone_store_stops_following() {
    let (_config_folder, config) = temp("left");
    let store = Store::open(Some(&config));
    let (events, received) = inbox();
    store.listen(ClientId(0), &events);
    next(&received);
    store.forget(ClientId(0));
    fs::write(
        config_watch::folder(&config).join(FILE),
        "[dark]\nbg = \"#000001\"\n",
    )
    .unwrap();
    assert!(received.recv_timeout(config_watch::QUIET * 5).is_err());

    let follower = Follower(Arc::downgrade(&store.shared));
    drop(store);
    let settings = Settings::default().with(SettingChange::Appearance(Appearance::Light));
    assert!(
        follower
            .deliver_envelope(Envelope::new(settings_api::Event::Settings(Arc::new(
                settings
            ))))
            .is_err()
    );
}

#[test]
fn a_read_older_than_the_theme_is_done_again() {
    let (_config_folder, config) = temp("stale");
    let store = Store::open(Some(&config));
    let mut locked = lock(&store.shared);
    let version = locked.version;
    assert!(!locked.take(ThemeFile::default(), version));
    assert!(locked.take(ThemeFile::default(), version));
    drop(locked);
    drop(store);
}

#[test]
fn an_unreadable_or_oversized_file_reads_as_carbonfox() {
    let (_config_folder, config) = temp("unreadable");
    let path = config_watch::folder(&config).join(FILE);
    let comment = format!("# {}\n", "x".repeat(LONG_COMMENT));
    fs::write(&path, comment + "[dark]\nbg = \"#000001\"\n").unwrap();
    assert_eq!(read(&path).dark.colors.len(), 1);
    fs::write(&path, " ".repeat(MAX_BYTES + 1)).unwrap();
    assert_eq!(read(&path), ThemeFile::default());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(read(&path), ThemeFile::default());
}

#[test]
fn nova_s_colors_sit_between_the_file_and_the_desktop_s_accent() {
    let accent = Color(0x3584E4);
    let desktop = DesktopLook {
        mode: Some(Mode::Light),
        accent: Some(accent),
    };
    let mut nova = NovaTheme {
        mode: Mode::Dark,
        colors: file::Overrides::default(),
    };
    nova.colors.colors.insert(PaletteKey::Bg, Color(0x000001));
    nova.colors.colors.insert(PaletteKey::Fg, Color(0x000002));
    let mut file = ThemeFile::default();
    file.dark.colors.insert(PaletteKey::Fg, Color(0x000003));

    let system = resolve(&file, Some(&nova), Appearance::System, desktop);
    let expected = Palette {
        bg: Color(0x000001),
        fg: Color(0x000003),
        ..Palette::carbonfox(Mode::Dark)
    };
    assert_eq!((system.mode, system.palette), (Mode::Dark, expected));

    let light = resolve(&file, Some(&nova), Appearance::Light, desktop);
    let expected = Palette {
        primary: accent,
        ..Palette::carbonfox(Mode::Light)
    };
    assert_eq!((light.mode, light.palette), (Mode::Light, expected));
}
