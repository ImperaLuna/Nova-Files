use std::collections::VecDeque;
use std::sync::mpsc::Receiver;

use nova_files_api::{CoreMessage, Envelope, EventSink};

use super::*;

pub struct Core {
    pub messages: Receiver<CoreMessage>,
    pub events: Option<Box<dyn EventSink>>,
    pub window: Option<ClientId>,
    pub tree: Option<(ClientId, Box<dyn EventSink>)>,
    pub tree_listings: Vec<(ListingId, PathBuf)>,
    pub others: Vec<Other>,
    pub held: VecDeque<CoreMessage>,
}

pub struct Other {
    pub client: ClientId,
    pub events: Box<dyn EventSink>,
    pub sent: Vec<Envelope>,
}

impl Core {
    pub const fn new(messages: Receiver<CoreMessage>) -> Self {
        Self {
            messages,
            events: None,
            window: None,
            tree: None,
            tree_listings: Vec::new(),
            others: Vec::new(),
            held: VecDeque::new(),
        }
    }

    pub fn hear_others(&mut self) {
        self.held = std::iter::from_fn(|| self.try_recv()).collect();
    }

    pub fn try_recv(&mut self) -> Option<CoreMessage> {
        if let Some(message) = self.held.pop_front() {
            return Some(message);
        }
        while let Ok(message) = self.messages.try_recv() {
            match message {
                CoreMessage::Connected { client, events } if self.window.is_none() => {
                    self.window = Some(client);
                    self.events = Some(events);
                }
                CoreMessage::Connected { client, events } if self.tree.is_none() => {
                    self.tree = Some((client, events));
                }
                CoreMessage::Connected { client, events } => self.others.push(Other {
                    client,
                    events,
                    sent: Vec::new(),
                }),
                CoreMessage::Command { client, command } if Some(client) != self.window => {
                    let other = self.others.iter_mut().find(|other| other.client == client);
                    if let Some(other) = other {
                        other.sent.push(command);
                    } else if let Some(Command::ListFolder { id, path, .. }) =
                        command.get::<Command>()
                    {
                        self.tree_listings.push((*id, path.clone()));
                    }
                }
                CoreMessage::Disconnected { client } if Some(client) != self.window => {
                    self.others.retain(|other| other.client != client);
                }
                message => return Some(message),
            }
        }
        None
    }

    pub fn next_listing(&mut self) -> Option<(ListingId, PathBuf)> {
        while let Some(message) = self.try_recv() {
            if let Some(Command::ListFolder { id, path, .. }) = message.into_command::<Command>() {
                return Some((id, path));
            }
        }
        None
    }

    pub fn thumbnail_requests(&mut self) -> Vec<(u32, u32)> {
        let mut requests = Vec::new();
        while let Some(message) = self.try_recv() {
            if let Some(Command::Rows { first, count, .. }) = message.into_command::<Command>() {
                requests.push((first.0, count));
            }
        }
        requests
    }

    pub fn commands(&mut self) -> Vec<Command> {
        self.sent()
    }

    pub fn sent<M: Message>(&mut self) -> Vec<M> {
        let mut sent = Vec::new();
        while let Some(message) = self.try_recv() {
            if let Some(command) = message.into_command::<M>() {
                sent.push(command);
            }
        }
        sent
    }

    pub fn send<M: Message>(&self, message: M) {
        self.events.as_ref().unwrap().deliver(message).unwrap();
    }

    pub fn refuse(&self, id: ListingId, path: &Path) {
        self.send(Event::FolderUnreadable {
            id,
            path: path.to_owned(),
            reason: Unreadable::Missing,
        });
    }
}
