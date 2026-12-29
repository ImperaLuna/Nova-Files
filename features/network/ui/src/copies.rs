use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nova_files_api::{Event, JobId, Operation};
use nova_files_transfer_api::{CopyJob, MoveJob};

#[derive(Default)]
pub struct Copies(BTreeMap<JobId, Copy>);

struct Copy {
    sources: Vec<PathBuf>,
    into: PathBuf,
}

impl Copy {
    fn of(operation: &Operation) -> Option<Self> {
        let Operation::Feature(job) = operation else {
            return None;
        };
        let (sources, into) = match (job.get::<CopyJob>(), job.get::<MoveJob>()) {
            (Some(copy), _) => (&copy.sources, &copy.into),
            (None, Some(moved)) => (&moved.sources, &moved.into),
            (None, None) => return None,
        };
        Some(Self {
            sources: sources.clone(),
            into: into.clone(),
        })
    }

    fn touches(&self, folder: &Path) -> bool {
        self.into.starts_with(folder)
            || self.sources.iter().any(|source| source.starts_with(folder))
    }
}

impl Copies {
    pub fn watch(&mut self, event: &Event) {
        match event {
            Event::JobStarted { job, operation, .. } | Event::JobRunning { job, operation, .. } => {
                if let Some(copy) = Copy::of(operation) {
                    self.0.insert(*job, copy);
                }
            }
            Event::JobFinished { job, .. } => {
                self.0.remove(job);
            }
            _ => {}
        }
    }

    pub fn items_in(&self, folder: &Path) -> usize {
        self.touching(folder)
            .map(|(_, copy)| copy.sources.len())
            .sum()
    }

    pub fn jobs_in(&self, folder: &Path) -> Vec<JobId> {
        self.touching(folder).map(|(job, _)| *job).collect()
    }

    fn touching(&self, folder: &Path) -> impl Iterator<Item = (&JobId, &Copy)> {
        self.0.iter().filter(move |(_, copy)| copy.touches(folder))
    }
}
