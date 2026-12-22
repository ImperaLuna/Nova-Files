use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use gpui::Context;
use nova_files_api::Unreadable;
use nova_files_api::numbered::{Naming, first_numbered};
use nova_files_properties_api::{Command, PropertiesId};

use nova_files_shell::Allow;

use crate::part::{Conflict, PickerPart, Probe, Probed, Recheck};
use crate::problem::Problem;

// https://man7.org/linux/man-pages/man7/path_resolution.7.html
const USUAL_LONGEST: usize = 255;

impl PickerPart {
    pub(crate) fn save_new(&mut self, folder: &Path, name: OsString, cx: &mut Context<Self>) {
        self.recheck(folder, name, None, cx);
    }

    pub(crate) fn takes_files(&self, folder: &Path) -> bool {
        self.host.rules.for_folder(folder).allows(Allow::Change)
    }

    fn recheck(
        &mut self,
        folder: &Path,
        name: OsString,
        beside: Option<OsString>,
        cx: &mut Context<Self>,
    ) {
        if !self.takes_files(folder) {
            self.fails(Problem::CantSave, cx);
            return;
        }
        self.go(folder.to_path_buf(), cx);
        if let Some(pick) = &mut self.pick {
            pick.recheck = Some(Recheck {
                folder: folder.to_path_buf(),
                name,
                beside,
                probe: None,
            });
        }
    }

    pub(crate) fn ask_over(&mut self, folder: &Path, name: OsString, cx: &mut Context<Self>) {
        let (keep_both, there) = {
            let entries = self.host.entries.read(cx);
            let shown = entries
                .listing()
                .map(|listing| &*listing.entries)
                .unwrap_or_default();
            let names: HashSet<OsString> = shown.iter().map(|entry| folded(&entry.name)).collect();
            let keep_both = first_numbered(&name, Naming::File, |candidate| {
                names.contains(&folded(candidate))
            })
            .unwrap_or_else(|| name.clone());
            let there = shown
                .iter()
                .find(|entry| entry.name == name)
                .or_else(|| {
                    let name = folded(&name);
                    shown.iter().find(|entry| folded(&entry.name) == name)
                })
                .map(|entry| entry.name.clone());
            (keep_both, there)
        };
        if let Some(pick) = &mut self.pick {
            pick.quiet = true;
        }
        self.host.entries.update(cx, |entries, cx| {
            entries.select(there.into_iter().collect(), cx);
        });
        if let Some(pick) = &mut self.pick {
            pick.conflict = Some(Conflict {
                path: folder.join(name),
                keep_both,
            });
        }
    }

    pub(crate) fn save_checked(&mut self, recheck: Recheck, cx: &mut Context<Self>) {
        let name = folded(&recheck.name);
        let taken = self.host.entries.read(cx).listing().is_some_and(|listing| {
            listing
                .entries
                .iter()
                .any(|entry| folded(&entry.name) == name)
        });
        if taken {
            let over = recheck.beside.unwrap_or(recheck.name);
            self.ask_over(&recheck.folder, over, cx);
            return;
        }
        self.probe(recheck, Probed::Name, cx);
    }

    fn probe(&mut self, mut recheck: Recheck, of: Probed, cx: &Context<Self>) {
        let Some(id) = self
            .host
            .entries
            .read(cx)
            .listing()
            .map(|listing| PropertiesId(listing.id.0))
        else {
            return;
        };
        let path = match of {
            Probed::Name => recheck.folder.join(&recheck.name),
            Probed::Folder => recheck.folder.clone(),
        };
        let sent = self
            .host
            .link
            .send(Command::Properties { id, path })
            .is_ok();
        if let Some(pick) = self.pick.as_mut().filter(|_| sent) {
            recheck.probe = Some(Probe { id, of });
            pick.recheck = Some(recheck);
        }
    }

    pub(crate) fn probed(
        &mut self,
        id: PropertiesId,
        found: Result<bool, Unreadable>,
        cx: &mut Context<Self>,
    ) {
        let waited = |recheck: &mut Recheck| recheck.probe.is_some_and(|probe| probe.id == id);
        let Some(recheck) = self
            .pick
            .as_mut()
            .and_then(|pick| pick.recheck.take_if(waited))
        else {
            return;
        };
        match (recheck.probe.map(|probe| probe.of), found) {
            (Some(Probed::Name), Err(Unreadable::Missing)) => {
                self.probe(recheck, Probed::Folder, cx);
            }
            (Some(Probed::Name), Ok(_)) => {
                let over = recheck.beside.unwrap_or(recheck.name);
                self.ask_over(&recheck.folder, over, cx);
            }
            (Some(Probed::Folder), Ok(true)) => {
                self.answer(recheck.folder.join(recheck.name), cx);
            }
            (Some(Probed::Name), Err(Unreadable::Failed)) if recheck.name.len() > USUAL_LONGEST => {
                self.fails(Problem::TooLong, cx);
            }
            _ => self.fails(Problem::CantSave, cx),
        }
        cx.notify();
    }

    pub fn replace(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .pick
            .as_mut()
            .and_then(|pick| pick.conflict.take())
            .map(|conflict| conflict.path)
        else {
            return;
        };
        self.answer(path, cx);
    }

    pub fn keep_both(&mut self, cx: &mut Context<Self>) {
        let Some(conflict) = self.pick.as_mut().and_then(|pick| pick.conflict.take()) else {
            return;
        };
        let (Some(folder), Some(beside)) = (conflict.path.parent(), conflict.path.file_name())
        else {
            return;
        };
        let folder = folder.to_path_buf();
        self.recheck(&folder, conflict.keep_both, Some(beside.to_owned()), cx);
    }
}

fn folded(name: &OsStr) -> OsString {
    name.to_str()
        .map_or_else(|| name.to_owned(), |text| text.to_lowercase().into())
}
