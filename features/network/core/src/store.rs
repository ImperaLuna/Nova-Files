use std::collections::BTreeMap;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use nova_files_api::{ClientGone, ClientId, JobId, Operation};
use nova_files_disk::timed;
use nova_files_network_api::{
    AskLogin, ConnectId, Connected, Event, Login, LoginAnswer, LoginAsked, NetworkFailure,
    NetworkList, NetworkService, Opened, Server, Share, Target,
};

use crate::attempt::{Asking, Attempt, Events, Next, Tried};
use crate::kept::Kept;
use nova_files_transfer_api::items_in;

const CONNECT_THREAD: &str = "nova-files-network-connect";
const DISCONNECT_THREAD: &str = "nova-files-network-disconnect";
const CHECK_THREAD: &str = "nova-files-network-check";
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Store {
    pub(crate) shared: Arc<Mutex<Shared>>,
}

pub struct Shared {
    pub service: Option<Arc<dyn NetworkService>>,
    following: bool,
    connected: Vec<Connected>,
    kept: Kept,
    listeners: BTreeMap<ClientId, Events>,
    logins: Vec<(Server, Login)>,
    attempts: Vec<Attempt>,
}

impl Store {
    pub fn open(state_home: Option<&Path>) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                service: None,
                following: false,
                connected: Vec::new(),
                kept: Kept::open(state_home),
                listeners: BTreeMap::new(),
                logins: Vec::new(),
                attempts: Vec::new(),
            })),
        }
    }

    pub fn offer(&self, service: Arc<dyn NetworkService>) {
        {
            let mut shared = lock(&self.shared);
            if shared.service.is_some() {
                return;
            }
            shared.service = Some(service);
        }
        self.follow();
    }

    pub fn listen(&self, client: ClientId, events: &Events) -> Result<(), ClientGone> {
        {
            let mut shared = lock(&self.shared);
            events.deliver(Event::Network(shared.list()))?;
            shared.listeners.insert(client, Arc::clone(events));
        }
        self.follow();
        Ok(())
    }

    fn follow(&self) {
        let service = {
            let mut shared = lock(&self.shared);
            if shared.following || shared.listeners.is_empty() {
                return;
            }
            shared.following = shared.service.is_some();
            shared.service.clone()
        };
        if let Some(service) = service {
            let shared = Arc::downgrade(&self.shared);
            service.follow(Box::new(move |connected| seen(&shared, connected)));
        }
    }

    pub fn connect(&self, asking: Asking, events: &Events, to: &Target) -> Result<(), ClientGone> {
        let (_, id) = asking;
        let service = {
            let mut shared = lock(&self.shared);
            if let Target::Share(share) = to
                && let Some(folder) = shared.folder_of(share)
            {
                return answer(events, id, Ok(Opened::Folder(folder)));
            }
            let Some(service) = shared.service.clone() else {
                return answer(events, id, Err(NetworkFailure::NoService));
            };
            if let Some(attempt) = shared.attempt(to) {
                attempt.join(asking, Arc::clone(events));
                return Ok(());
            }
            let attempt = Attempt::new(to.clone(), asking, Arc::clone(events));
            shared.attempts.push(attempt);
            service
        };
        let connecting = Connecting {
            shared: Arc::downgrade(&self.shared),
            to: to.clone(),
        };
        let spawned = thread::Builder::new()
            .name(CONNECT_THREAD.to_owned())
            .spawn(move || connecting.run(service.as_ref()));
        match spawned {
            Ok(_) => Ok(()),
            Err(error) => {
                lock(&self.shared).end_attempt(to);
                answer(events, id, Err(NetworkFailure::Failed(error.to_string())))
            }
        }
    }

    pub fn login(&self, asking: Asking, login: &Login) {
        for attempt in &mut lock(&self.shared).attempts {
            attempt.answer(asking, login);
        }
    }

    pub fn cancel(&self, asking: Asking) {
        for attempt in &mut lock(&self.shared).attempts {
            attempt.leave(|asker| asker == asking);
        }
    }

    pub fn copies_in(&self, share: &Share, running: &[(JobId, Operation)]) -> Copies {
        let mut copies = Copies::default();
        let folder = lock(&self.shared).folder_of(share);
        if let Some(folder) = folder {
            for (job, operation) in running {
                let items = items_in(operation, &folder);
                if items > 0 {
                    copies.items += items;
                    copies.jobs.push(*job);
                }
            }
        }
        copies
    }

    pub fn disconnect(&self, events: &Events, share: Share) -> Result<(), ClientGone> {
        let Some(service) = lock(&self.shared).service.clone() else {
            let result = Err(NetworkFailure::NoService);
            return events.deliver(Event::Disconnected { share, result });
        };
        let (answers, asked) = (Arc::clone(events), share.clone());
        let spawned = thread::Builder::new()
            .name(DISCONNECT_THREAD.to_owned())
            .spawn(move || {
                let result = service.disconnect(&asked);
                answers
                    .deliver(Event::Disconnected {
                        share: asked,
                        result,
                    })
                    .ok();
            });
        match spawned {
            Ok(_) => Ok(()),
            Err(error) => {
                let result = Err(NetworkFailure::Failed(error.to_string()));
                events.deliver(Event::Disconnected { share, result })
            }
        }
    }

    pub fn keep(&self, share: Share, keep: bool) {
        let mut shared = lock(&self.shared);
        let changed = if keep {
            shared.kept.keep(share)
        } else {
            shared.kept.drop(&share)
        };
        if changed {
            shared.tell();
        }
    }

    pub fn check(&self, events: &Events, share: Share) -> Result<(), ClientGone> {
        let Some(folder) = lock(&self.shared).folder_of(&share) else {
            let answers = false;
            return events.deliver(Event::Checked { share, answers });
        };
        let (told, asked) = (Arc::clone(events), share.clone());
        let spawned = thread::Builder::new()
            .name(CHECK_THREAD.to_owned())
            .spawn(move || {
                let read = move || fs::read_dir(folder).is_ok();
                let answers = timed::within(CHECK_TIMEOUT, CHECK_THREAD, read) == Some(true);
                told.deliver(Event::Checked {
                    share: asked,
                    answers,
                })
                .ok();
            });
        if spawned.is_ok() {
            return Ok(());
        }
        let answers = true;
        events.deliver(Event::Checked { share, answers })
    }

    pub fn forget(&self, client: ClientId) {
        let mut shared = lock(&self.shared);
        shared.listeners.remove(&client);
        for attempt in &mut shared.attempts {
            attempt.leave(|(asker, _)| asker == client);
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copies {
    pub items: usize,
    pub jobs: Vec<JobId>,
}

impl Shared {
    fn attempt(&mut self, to: &Target) -> Option<&mut Attempt> {
        self.attempts.iter_mut().find(|attempt| attempt.to == *to)
    }

    fn end_attempt(&mut self, to: &Target) -> Option<Attempt> {
        let at = self.attempts.iter().position(|attempt| attempt.to == *to)?;
        Some(self.attempts.remove(at))
    }

    fn list(&self) -> Arc<NetworkList> {
        Arc::new(NetworkList {
            connected: self.connected.clone(),
            kept: self.kept.shares().to_vec(),
        })
    }

    fn tell(&mut self) {
        let list = self.list();
        self.listeners
            .retain(|_, events| events.deliver(Event::Network(Arc::clone(&list))).is_ok());
    }

    fn folder_of(&self, share: &Share) -> Option<PathBuf> {
        self.connected
            .iter()
            .find(|connected| connected.share.same_folder(share))
            .map(|connected| connected.folder.clone())
    }

    pub fn login_for(&self, server: &Server) -> Option<Login> {
        self.logins
            .iter()
            .find(|(known, _)| known.same_server(server))
            .map(|(_, login)| login.clone())
    }

    fn know(&mut self, server: Server, login: Login) {
        self.logins.retain(|(known, _)| !known.same_server(&server));
        self.logins.push((server, login));
    }

    fn forget_logins_left(&mut self, before: &[Connected]) {
        let on = |list: &[Connected], server: &Server| {
            list.iter()
                .any(|connected| connected.share.on().same_server(server))
        };
        let (connected, attempts) = (&self.connected, &self.attempts);
        self.logins.retain(|(server, _)| {
            on(connected, server)
                || !on(before, server)
                || attempts
                    .iter()
                    .any(|attempt| attempt.to.server().same_server(server))
        });
    }
}

struct Connecting {
    shared: Weak<Mutex<Shared>>,
    to: Target,
}

type Outcome = Result<Opened, NetworkFailure>;

impl Connecting {
    fn run(self, service: &dyn NetworkService) {
        let this = Arc::new(self);
        loop {
            let tried = Arc::new(Mutex::new(Tried::default()));
            let (asker, trying) = (Arc::clone(&this), Arc::clone(&tried));
            let ask: AskLogin = Arc::new(move |asked| asker.login(&asked, &trying));
            let result = match &this.to {
                Target::Share(share) => service.connect(share, ask).map(Opened::Folder),
                Target::Server(server) => service.shares(server, ask).map(|_| Opened::Shares),
            };
            let typed = lock(&tried).typed.take();
            let Some(shared) = this.shared.upgrade() else {
                return;
            };
            if result == Err(NetworkFailure::Cancelled) && this.starts_over(&shared) {
                continue;
            }
            this.settle(&shared, service, (&result, typed));
            return;
        }
    }

    fn starts_over(&self, shared: &Mutex<Shared>) -> bool {
        lock(shared)
            .attempt(&self.to)
            .is_some_and(Attempt::starts_over)
    }

    fn settle(
        &self,
        shared: &Mutex<Shared>,
        service: &dyn NetworkService,
        (result, typed): (&Outcome, Option<Login>),
    ) {
        let askers = {
            let mut shared = lock(shared);
            let attempt = shared.end_attempt(&self.to);
            let askers = attempt.map(Attempt::into_askers).unwrap_or_default();
            if result.is_ok()
                && !askers.is_empty()
                && let Some(login) = typed
            {
                if login.remember
                    && let Target::Share(share) = &self.to
                    && shared.kept.keep(share.clone())
                {
                    shared.tell();
                }
                shared.know(self.to.server(), login);
            }
            askers
        };
        if askers.is_empty()
            && result.is_ok()
            && let Target::Share(share) = &self.to
            && let Err(failure) = service.disconnect(share)
        {
            log::warn!("a share connected after it was given up stays: {failure:?}");
        }
        for ((_, id), events) in askers {
            answer(&events, id, result.clone()).ok();
        }
    }

    fn login(&self, asked: &LoginAsked, tried: &Mutex<Tried>) -> LoginAnswer {
        let Some(shared) = self.shared.upgrade() else {
            return LoginAnswer::GiveUp;
        };
        let known = lock(&shared).login_for(&self.to.server());
        let next = lock(tried).next(asked, known.as_ref());
        drop(shared);
        match next {
            Next::Guest => LoginAnswer::Guest,
            Next::Known(login) => LoginAnswer::Login(Login {
                remember: false,
                ..login
            }),
            Next::Ask { again } => self.ask(asked, again).map_or(LoginAnswer::GiveUp, |login| {
                lock(tried).typed = Some(login.clone());
                LoginAnswer::Login(login)
            }),
        }
    }

    fn ask(&self, asked: &LoginAsked, again: bool) -> Option<Login> {
        loop {
            let shared = self.shared.upgrade()?;
            let (asking, events, answered) = lock(&shared).attempt(&self.to)?.ask()?;
            drop(shared);
            let needed = Event::LoginNeeded {
                id: asking.1,
                asked: asked.clone(),
                again,
            };
            if events.deliver(needed).is_err() {
                self.lose(asking);
            }
            if let Ok(login) = answered.recv() {
                return Some(login);
            }
        }
    }

    fn lose(&self, gone: Asking) {
        if let Some(shared) = self.shared.upgrade()
            && let Some(attempt) = lock(&shared).attempt(&self.to)
        {
            attempt.leave(|asker| asker == gone);
        }
    }
}

fn answer(events: &Events, id: ConnectId, result: Outcome) -> Result<(), ClientGone> {
    events.deliver(Event::Connected { id, result })
}

fn seen(shared: &Weak<Mutex<Shared>>, connected: Vec<Connected>) {
    let Some(shared) = shared.upgrade() else {
        return;
    };
    let mut shared = lock(&shared);
    if shared.connected == connected {
        return;
    }
    let before = mem::replace(&mut shared.connected, connected);
    shared.forget_logins_left(&before);
    shared.tell();
}

pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
