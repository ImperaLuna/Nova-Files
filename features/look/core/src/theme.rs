mod file;
mod nova;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use file::ThemeFile;
use nova::{NovaLink, NovaTheme};
use nova_files_api::{
    ClientGone, ClientId, DesktopLook, Envelope, EventSink, Mode, Palette, Theme,
};
use nova_files_disk::config_watch::{self, ConfigWatch};
use nova_files_disk::hand_edited::{self, Reread, lock};
use nova_files_look_api::Event;
use nova_files_settings_api::{self as settings_api, Appearance};

const FILE: &str = "theme.toml";
const MAX_BYTES: usize = 64 * 1024;

pub struct Store {
    shared: Arc<Mutex<Shared>>,
    _watch: Option<ConfigWatch>,
    _nova: Option<NovaLink>,
}

struct Shared {
    theme: Arc<Theme>,
    file: ThemeFile,
    nova: Option<NovaTheme>,
    appearance: Appearance,
    desktop: DesktopLook,
    listeners: BTreeMap<ClientId, Arc<dyn EventSink>>,
    path: Option<PathBuf>,
    version: u64,
}

impl Store {
    pub fn open(config: Option<&Path>) -> Self {
        let folder = config.map(config_watch::folder);
        let path = folder.as_ref().map(|folder| folder.join(FILE));
        let shared = Arc::new(Mutex::new(Shared {
            theme: Arc::new(resolve(
                &ThemeFile::default(),
                None,
                Appearance::default(),
                DesktopLook::default(),
            )),
            file: ThemeFile::default(),
            nova: None,
            appearance: Appearance::default(),
            desktop: DesktopLook::default(),
            listeners: BTreeMap::new(),
            path,
            version: 0,
        }));
        let watch = folder.and_then(|folder| {
            let weak = Arc::downgrade(&shared);
            let started = ConfigWatch::start(folder, &[FILE], move |changed| {
                if changed.touches(FILE) {
                    reload(&weak);
                }
            });
            started
                .map_err(|error| log::warn!("theme changes on disk won't be seen: {error}"))
                .ok()
        });
        reload(&Arc::downgrade(&shared));
        Self {
            shared,
            _watch: watch,
            _nova: None,
        }
    }

    #[must_use]
    pub fn following_nova(self, runtime: &Path) -> Self {
        let weak = Arc::downgrade(&self.shared);
        let link = NovaLink::start(runtime, nova::Waits::default(), move |theme| {
            if let Some(shared) = weak.upgrade() {
                let mut shared = lock(&shared);
                shared.nova = theme;
                shared.update();
            }
        });
        Self {
            _nova: link
                .map_err(|error| log::warn!("can't follow Nova's theme: {error}"))
                .ok(),
            ..self
        }
    }

    pub fn follower(&self) -> Arc<dyn EventSink> {
        Arc::new(Follower(Arc::downgrade(&self.shared)))
    }

    pub fn follow_desktop(&self, look: DesktopLook) {
        let mut shared = lock(&self.shared);
        shared.desktop = look;
        shared.update();
    }

    pub fn listen(&self, client: ClientId, events: &Arc<dyn EventSink>) {
        let mut shared = lock(&self.shared);
        if events
            .deliver(Event::Theme(Arc::clone(&shared.theme)))
            .is_ok()
        {
            shared.listeners.insert(client, Arc::clone(events));
        }
    }

    pub fn forget(&self, client: ClientId) {
        lock(&self.shared).listeners.remove(&client);
    }
}

impl Shared {
    fn update(&mut self) {
        let theme = resolve(
            &self.file,
            self.nova.as_ref(),
            self.appearance,
            self.desktop,
        );
        if theme == *self.theme {
            return;
        }
        self.theme = Arc::new(theme);
        let theme = &self.theme;
        self.listeners
            .retain(|_, events| events.deliver(Event::Theme(Arc::clone(theme))).is_ok());
    }
}

struct Follower(Weak<Mutex<Shared>>);

impl EventSink for Follower {
    fn deliver_envelope(&self, envelope: Envelope) -> Result<(), ClientGone> {
        let Some(settings_api::Event::Settings(settings)) =
            envelope.taken_as::<settings_api::Event>()
        else {
            return Ok(());
        };
        let shared = self.0.upgrade().ok_or(ClientGone)?;
        let mut locked = lock(&shared);
        locked.appearance = settings.appearance;
        locked.update();
        drop(locked);
        Ok(())
    }
}

fn resolve(
    file: &ThemeFile,
    nova: Option<&NovaTheme>,
    appearance: Appearance,
    desktop: DesktopLook,
) -> Theme {
    let mode = match appearance {
        Appearance::Light => Mode::Light,
        Appearance::Dark => Mode::Dark,
        Appearance::System => nova
            .map(|nova| nova.mode)
            .or(desktop.mode)
            .unwrap_or(Mode::Dark),
    };
    let mut palette = Palette::carbonfox(mode);
    if let Some(nova) = nova.filter(|nova| nova.mode == mode) {
        palette = nova.colors.over(palette);
    } else if let Some(accent) = desktop.accent {
        palette.primary = accent;
    }
    Theme {
        mode,
        palette: file.for_mode(mode).over(palette),
    }
}

impl Reread for Shared {
    type Read = ThemeFile;

    fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn take(&mut self, file: ThemeFile, version: u64) -> bool {
        if self.version != version {
            return true;
        }
        self.version += 1;
        self.file = file;
        self.update();
        false
    }
}

fn reload(weak: &Weak<Mutex<Shared>>) {
    hand_edited::reload(weak, read);
}

fn read(path: &Path) -> ThemeFile {
    let Some(text) = hand_edited::read_text(path, MAX_BYTES) else {
        return ThemeFile::default();
    };
    let (file, problems) = file::read(&text);
    for problem in problems {
        log::warn!("{}: {problem}", path.display());
    }
    file
}

#[cfg(test)]
mod tests;
