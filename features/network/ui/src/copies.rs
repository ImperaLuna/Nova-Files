use std::collections::BTreeMap;
use std::path::Path;

use nova_files_api::{Event, JobId, Operation, Outcome};
use nova_files_transfer_api::touches;

#[derive(Default)]
pub struct Copies(BTreeMap<JobId, Operation>);

pub struct Broken(Operation);

impl Broken {
    pub fn touches(&self, folder: &Path) -> bool {
        touches(&self.0, folder)
    }
}

impl Copies {
    pub fn watch(&mut self, event: &Event) -> Option<Broken> {
        match event {
            Event::JobStarted { job, operation, .. } => {
                self.0.insert(*job, operation.clone());
                None
            }
            Event::JobFinished { job, outcome, .. } => {
                let operation = self.0.remove(job)?;
                matches!(outcome, Outcome::Failed { .. }).then_some(Broken(operation))
            }
            _ => None,
        }
    }
}
