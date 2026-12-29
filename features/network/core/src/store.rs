use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use nova_files_api::{ClientGone, ClientId, EventSink};
use nova_files_disk::timed;
use nova_files_network_api::{
    ConnectId, Connected, Event, Login, LoginAnswer, LoginAsked, NetworkFailure, NetworkList,
    NetworkService, Share,
};

use crate::attempt::{Attempt, Next, Tried};
use crate::kept::Kept;

const CONNECT_THREAD: &str = "nova-files-network-connect";
const DISCONNECT_THREAD: &str = "nova-files-network-disconnect";
const CHECK_THREAD: &str = "nova-files-network-check";
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

type Asking = (ClientId, ConnectId);
type Events = Arc<dyn EventSink>;

pub struct Store {
    shared: Arc<Mutex<Shared>>,
}

struct Shared {
    service: Option<Arc<dyn NetworkService>>,
    following: bool,
    connected: Vec<Connected>,
    kept: Kept,
    listeners: BTreeMap<ClientId, Events>,
    logins: Vec<(Share, Login)>,
    attempts: HashMap<Asking, Attempt>,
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
                attempts: HashMap::new(),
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

    pub fn connect(&self, asking: Asking, events: &Events, share: Share) -> Result<(), ClientGone> {
        let (_, id) = asking;
        let service = {
            let mut shared = lock(&self.shared);
            if let Some(folder) = shared.folder_of(&share) {
                return answer(events, id, Ok(folder));
            }
            let Some(service) = shared.service.clone() else {
                return answer(events, id, Err(NetworkFailure::NoService));
            };
            shared.attempts.insert(asking, Attempt::new(share.clone()));
            service
        };
        let connecting = Connecting {
            shared: Arc::downgrade(&self.shared),
            asking,
            events: Arc::clone(events),
            share,
        };
        let spawned = thread::Builder::new()
            .name(CONNECT_THREAD.to_owned())
            .spawn(move || connecting.run(service.as_ref()));
        match spawned {
            Ok(_) => Ok(()),
            Err(error) => {
                lock(&self.shared).attempts.remove(&asking);
                answer(events, id, Err(NetworkFailure::Failed(error.to_string())))
            }
        }
    }

    pub fn login(&self, asking: Asking, login: Login) {
        if let Some(attempt) = lock(&self.shared).attempts.get_mut(&asking)
            && let Some(answers) = attempt.answers.take()
        {
            answers.send(login).ok();
        }
    }

    pub fn cancel(&self, asking: Asking) {
        if let Some(attempt) = lock(&self.shared).attempts.get_mut(&asking) {
            attempt.give_up();
        }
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
        for ((asker, _), attempt) in &mut shared.attempts {
            if *asker == client {
                attempt.give_up();
            }
        }
    }
}

impl Shared {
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

    fn login_for(&self, share: &Share) -> Option<Login> {
        self.logins
            .iter()
            .find(|(server, _)| server.same_server(share))
            .map(|(_, login)| login.clone())
    }

    fn know(&mut self, share: &Share, login: Login) {
        self.logins.retain(|(server, _)| !server.same_server(share));
        self.logins.push((share.clone(), login));
    }

    fn forget_unused_logins(&mut self) {
        let (connected, attempts) = (&self.connected, &self.attempts);
        self.logins.retain(|(server, _)| {
            connected
                .iter()
                .any(|connected| connected.share.same_server(server))
                || attempts
                    .values()
                    .any(|attempt| attempt.share.same_server(server))
        });
    }
}

struct Connecting {
    shared: Weak<Mutex<Shared>>,
    asking: Asking,
    events: Events,
    share: Share,
}

impl Connecting {
    fn run(self, service: &dyn NetworkService) {
        let this = Arc::new(self);
        let tried = Arc::new(Mutex::new(Tried::default()));
        let (asker, trying) = (Arc::clone(&this), Arc::clone(&tried));
        let result = service.connect(
            &this.share,
            Arc::new(move |asked| asker.login(&asked, &trying)),
        );
        let typed = lock(&tried).typed.take();
        let (_, id) = this.asking;
        if this.settle(typed.filter(|_| result.is_ok())) {
            answer(&this.events, id, result).ok();
            return;
        }
        if result.is_ok()
            && let Err(failure) = service.disconnect(&this.share)
        {
            log::warn!("a share connected after it was given up stays: {failure:?}");
        }
        answer(&this.events, id, Err(NetworkFailure::Cancelled)).ok();
    }

    fn settle(&self, worked: Option<Login>) -> bool {
        let Some(shared) = self.shared.upgrade() else {
            return false;
        };
        let mut shared = lock(&shared);
        let wanted = shared
            .attempts
            .remove(&self.asking)
            .is_some_and(|attempt| !attempt.given_up);
        if let Some(login) = worked.filter(|_| wanted) {
            if login.remember && shared.kept.keep(self.share.clone()) {
                shared.tell();
            }
            shared.know(&self.share, login);
        }
        wanted
    }

    fn login(&self, asked: &LoginAsked, tried: &Mutex<Tried>) -> LoginAnswer {
        let Some(shared) = self.shared.upgrade() else {
            return LoginAnswer::GiveUp;
        };
        match self.next(&shared, asked, tried) {
            Err(answer) => answer,
            Ok(answered) => {
                drop(shared);
                answered.recv().map_or(LoginAnswer::GiveUp, |login| {
                    lock(tried).typed = Some(login.clone());
                    LoginAnswer::Login(login)
                })
            }
        }
    }

    fn next(
        &self,
        shared: &Mutex<Shared>,
        asked: &LoginAsked,
        tried: &Mutex<Tried>,
    ) -> Result<Receiver<Login>, LoginAnswer> {
        let mut shared = lock(shared);
        let known = shared.login_for(&self.share);
        let attempt = shared
            .attempts
            .get_mut(&self.asking)
            .filter(|attempt| !attempt.given_up)
            .ok_or(LoginAnswer::GiveUp)?;
        let next = lock(tried).next(asked, known.as_ref());
        let again = match next {
            Next::Guest => return Err(LoginAnswer::Guest),
            Next::Known(login) => {
                return Err(LoginAnswer::Login(Login {
                    remember: false,
                    ..login
                }));
            }
            Next::Ask { again } => again,
        };
        let (answers, answered) = mpsc::channel();
        attempt.answers = Some(answers);
        drop(shared);
        let needed = Event::LoginNeeded {
            id: self.asking.1,
            asked: asked.clone(),
            again,
        };
        self.events
            .deliver(needed)
            .map_err(|ClientGone| LoginAnswer::GiveUp)?;
        Ok(answered)
    }
}

fn answer(
    events: &Events,
    id: ConnectId,
    result: Result<PathBuf, NetworkFailure>,
) -> Result<(), ClientGone> {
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
    shared.connected = connected;
    shared.forget_unused_logins();
    shared.tell();
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
