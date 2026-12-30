use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::SharedString;

use crate::assets::Icon;
use crate::location::Location;

const ADDRESS_ESCAPE: char = '%';
const ESCAPED_ESCAPE: &str = "%25";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Views {
    #[default]
    Any,
    DetailsOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allow {
    Change,
    TakeOut,
    Restyle,
}

impl Allow {
    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderRules {
    allowed: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderName {
    pub label: SharedString,
    pub icon: Icon,
    pub empty_when_missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRoot {
    pub at: PathBuf,
    pub label: SharedString,
    pub icon: Icon,
    pub within: Option<(SharedString, Option<Location>)>,
    pub address: String,
}

impl FolderRoot {
    pub fn address_of(&self, folder: &Path) -> String {
        let below = folder.strip_prefix(&self.at).unwrap_or(folder);
        below.iter().fold(self.address.clone(), |address, name| {
            let name = name
                .to_string_lossy()
                .replace(ADDRESS_ESCAPE, ESCAPED_ESCAPE);
            format!("{address}/{name}")
        })
    }
}

impl Default for FolderRules {
    fn default() -> Self {
        Self::allowing(&[Allow::Change, Allow::TakeOut, Allow::Restyle])
    }
}

impl FolderRules {
    #[must_use]
    pub const fn allowing(allows: &[Allow]) -> Self {
        let mut allowed = 0;
        let mut at = 0;
        while at < allows.len() {
            allowed |= allows[at].bit();
            at += 1;
        }
        Self { allowed }
    }

    #[must_use]
    pub const fn allows(self, allow: Allow) -> bool {
        self.allowed & allow.bit() != 0
    }

    #[must_use]
    pub fn meets(self, needs: &[Allow]) -> bool {
        needs.iter().all(|need| self.allows(*need))
    }

    #[must_use]
    pub const fn views(self) -> Views {
        if self.allows(Allow::Restyle) {
            Views::Any
        } else {
            Views::DetailsOnly
        }
    }

    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self {
            allowed: self.allowed & other.allowed,
        }
    }
}
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Default)]
pub struct RulesBook(Rc<RefCell<Book>>);

#[derive(Debug, Default)]
struct Book {
    claims: Vec<Claim>,
    names: Vec<(&'static str, PathBuf, FolderName)>,
    drops: Vec<(&'static str, PathBuf)>,
    roots: Vec<(&'static str, FolderRoot)>,
}

#[derive(Debug)]
struct Claim {
    owner: &'static str,
    under: PathBuf,
    rules: FolderRules,
}

impl RulesBook {
    pub fn claim(&self, owner: &'static str, under: PathBuf, rules: FolderRules) {
        let claims = &mut self.0.borrow_mut().claims;
        claims.retain(|claim| claim.owner != owner);
        claims.push(Claim {
            owner,
            under,
            rules,
        });
    }

    pub fn give_up(&self, owner: &'static str) {
        let mut book = self.0.borrow_mut();
        book.claims.retain(|claim| claim.owner != owner);
        book.names.retain(|(named_by, _, _)| *named_by != owner);
        book.drops.retain(|(taken_by, _)| *taken_by != owner);
    }

    pub fn take_drops(&self, owner: &'static str, at: PathBuf) {
        let drops = &mut self.0.borrow_mut().drops;
        drops.retain(|(taken_by, _)| *taken_by != owner);
        drops.push((owner, at));
    }

    pub fn takes_drops(&self, folder: &Path) -> bool {
        self.0.borrow().drops.iter().any(|(_, at)| at == folder)
    }

    pub fn name(&self, owner: &'static str, at: PathBuf, name: FolderName) {
        let names = &mut self.0.borrow_mut().names;
        names.retain(|(named_by, _, _)| *named_by != owner);
        names.push((owner, at, name));
    }

    pub fn named(&self, folder: &Path) -> Option<FolderName> {
        self.0
            .borrow()
            .names
            .iter()
            .find(|(_, at, _)| at == folder)
            .map(|(_, _, name)| name.clone())
    }

    pub fn set_roots(&self, owner: &'static str, roots: Vec<FolderRoot>) {
        let all = &mut self.0.borrow_mut().roots;
        all.retain(|(set_by, _)| *set_by != owner);
        all.extend(roots.into_iter().map(|root| (owner, root)));
    }

    pub fn root_of(&self, folder: &Path) -> Option<FolderRoot> {
        self.0
            .borrow()
            .roots
            .iter()
            .map(|(_, root)| root)
            .filter(|root| folder.starts_with(&root.at))
            .max_by_key(|root| root.at.components().count())
            .cloned()
    }

    pub fn for_folder(&self, folder: &Path) -> FolderRules {
        self.0
            .borrow()
            .claims
            .iter()
            .filter(|claim| folder.starts_with(&claim.under))
            .fold(FolderRules::default(), |rules, claim| {
                rules.with(claim.rules)
            })
    }
}
