use std::collections::BTreeMap;
use std::fs;
use std::mem;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use nova_files_api::{ClientGone, ClientId, JobId, Operation};
use nova_files_disk::timed;
use nova_files_network_api::{
    Answer, Ask, Asked, ConnectId, Connected, Event, Login, LoginAsked, NetworkFailure,
    NetworkList, NetworkService, Opened, Scheme, Server, Share, Target,
};

use crate::attempt::{About, Asking, Attempt, Events, Next, Tried};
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
    disconnecting: Vec<Share>,
    lost: Vec<Share>,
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
                disconnecting: Vec::new(),
                lost: Vec::new(),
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
                && let Some(connected) = shared.connected(share)
            {
                return answer(events, id, Ok(Opened::Share(connected)));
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

    pub fn answer(&self, asking: Asking, answer: &Answer) {
        for attempt in &mut lock(&self.shared).attempts {
            attempt.answer(asking, answer);
        }
    }

    pub fn cancel(&self, asking: Asking) {
        for attempt in &mut lock(&self.shared).attempts {
            attempt.leave(|asker| asker == asking);
        }
    }

    pub fn copies_in(&self, target: &Target, running: &[(JobId, Operation)]) -> Copies {
        let mut copies = Copies::default();
        let connected = lock(&self.shared).connected_in(target);
        let folders: Vec<&Path> = connected.iter().map(|on| on.folder.as_path()).collect();
        for (job, operation) in running {
            let items = items_in(operation, &folders);
            if items > 0 {
                copies.items += items;
                copies.jobs.push(*job);
            }
        }
        copies
    }

    pub fn disconnect(&self, events: &Events, target: Target) -> Result<(), ClientGone> {
        match target {
            Target::Share(share) => self.disconnect_share(events, share),
            Target::Server(_) => {
                let connected = lock(&self.shared).connected_in(&target);
                connected
                    .into_iter()
                    .try_for_each(|on| self.disconnect_share(events, on.share))
            }
        }
    }

    fn disconnect_share(&self, events: &Events, share: Share) -> Result<(), ClientGone> {
        let Some(service) = lock(&self.shared).service.clone() else {
            let result = Err(NetworkFailure::NoService);
            return events.deliver(disconnected(share, result));
        };
        lock(&self.shared).disconnecting.push(share.clone());
        let shared = Arc::downgrade(&self.shared);
        let (answers, asked) = (Arc::clone(events), share.clone());
        let spawned = thread::Builder::new()
            .name(DISCONNECT_THREAD.to_owned())
            .spawn(move || {
                let result = service.disconnect(&asked);
                if result.is_err()
                    && let Some(shared) = shared.upgrade()
                {
                    lock(&shared).still_connected(&asked);
                }
                answers.deliver(disconnected(asked, result)).ok();
            });
        match spawned {
            Ok(_) => Ok(()),
            Err(error) => {
                lock(&self.shared).still_connected(&share);
                let result = Err(NetworkFailure::Failed(error.to_string()));
                events.deliver(disconnected(share, result))
            }
        }
    }

    pub fn keep(&self, target: Target, keep: bool) {
        let mut shared = lock(&self.shared);
        let changed = if keep {
            shared.kept.keep(target)
        } else {
            shared.kept.drop(&target)
        };
        if changed {
            shared.tell();
        }
    }

    pub fn check(&self, events: &Events, share: Share) -> Result<(), ClientGone> {
        let Some(Connected { start, .. }) = lock(&self.shared).connected(&share) else {
            let answers = false;
            return events.deliver(Event::Checked { share, answers });
        };
        let (told, asked) = (Arc::clone(events), share.clone());
        let spawned = thread::Builder::new()
            .name(CHECK_THREAD.to_owned())
            .spawn(move || {
                let read = move || fs::read_dir(start).is_ok();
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

    fn still_connected(&mut self, share: &Share) {
        self.disconnecting
            .retain(|disconnecting| !disconnecting.same_folder(share));
    }

    fn note_lost(&mut self, before: &[Connected]) {
        let gone = |share: &Share| self.connected(share).is_none();
        let asked = |share: &Share| {
            self.disconnecting
                .iter()
                .any(|disconnecting| disconnecting.same_folder(share))
        };
        let lost = before
            .iter()
            .map(|connected| &connected.share)
            .filter(|share| share.scheme == Scheme::Sftp && gone(share) && !asked(share))
            .cloned()
            .collect();
        self.disconnecting = mem::take(&mut self.disconnecting)
            .into_iter()
            .filter(|share| self.connected(share).is_some())
            .filter(|share| before.iter().any(|was| was.share.same_folder(share)))
            .collect();
        self.lost = lost;
    }

    fn list(&self) -> Arc<NetworkList> {
        Arc::new(NetworkList {
            connected: self.connected.clone(),
            kept: self.kept.targets().to_vec(),
            lost: self.lost.clone(),
        })
    }

    fn tell(&mut self) {
        let list = self.list();
        self.lost.clear();
        self.listeners
            .retain(|_, events| events.deliver(Event::Network(Arc::clone(&list))).is_ok());
    }

    fn connected(&self, share: &Share) -> Option<Connected> {
        self.connected
            .iter()
            .find(|connected| connected.share.same_folder(share))
            .cloned()
    }

    fn connected_in(&self, target: &Target) -> Vec<Connected> {
        let held = |connected: &&Connected| target.holds(&connected.share);
        self.connected.iter().filter(held).cloned().collect()
    }

    pub fn login_for(&self, server: &Server) -> Option<Login> {
        self.logins
            .iter()
            .find(|(known, _)| known.same_server(server))
            .map(|(_, login)| login.clone())
    }

    fn know(&mut self, server: Server, login: Login) {
        if server.scheme == Scheme::Sftp {
            return;
        }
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
            let ask: Ask = Arc::new(move |asked| asker.answer(&asked, &trying));
            let result = match &this.to {
                Target::Share(share) => service.connect(share, ask).map(Opened::Share),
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
                    && !shared.kept.covers(share)
                    && shared.kept.keep(self.to.clone())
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

    fn answer(&self, asked: &Asked, tried: &Mutex<Tried>) -> Answer {
        match asked {
            Asked::Login(asked) => self.login(asked, tried),
            Asked::Key { fingerprint } => self.ask(About::Key, &|id| Event::KeyUnknown {
                id,
                fingerprint: fingerprint.clone(),
            }),
        }
    }

    fn login(&self, asked: &LoginAsked, tried: &Mutex<Tried>) -> Answer {
        let Some(shared) = self.shared.upgrade() else {
            return Answer::GiveUp;
        };
        let known = lock(&shared).login_for(&self.to.server());
        let next = lock(tried).next(asked, known.as_ref());
        drop(shared);
        let again = match next {
            Next::Guest => return Answer::Guest,
            Next::Known(login) => {
                return Answer::Login(Login {
                    remember: false,
                    ..login
                });
            }
            Next::Ask { again } => again,
        };
        let answer = self.ask(About::Login, &|id| Event::LoginNeeded {
            id,
            asked: asked.clone(),
            again,
        });
        let is_code = asked.question.is_some() && !asked.can_remember;
        if let Answer::Login(login) = &answer
            && !is_code
        {
            lock(tried).typed = Some(login.clone());
        }
        answer
    }

    fn ask(&self, about: About, needed: &dyn Fn(ConnectId) -> Event) -> Answer {
        self.asked(about, needed).unwrap_or(Answer::GiveUp)
    }

    fn asked(&self, about: About, needed: &dyn Fn(ConnectId) -> Event) -> Option<Answer> {
        loop {
            let shared = self.shared.upgrade()?;
            let (asking, events, answered) = lock(&shared).attempt(&self.to)?.ask(about)?;
            drop(shared);
            if events.deliver(needed(asking.1)).is_err() {
                self.lose(asking);
            }
            if let Ok(answer) = answered.recv() {
                return Some(answer);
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

const fn disconnected(share: Share, result: Result<(), NetworkFailure>) -> Event {
    let target = Target::Share(share);
    Event::Disconnected { target, result }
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
    shared.note_lost(&before);
    shared.tell();
}

pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
