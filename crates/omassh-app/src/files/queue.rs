use super::{
    fs::{Info, Side},
    transfer::{Cancel, CopySpec, Outcome, Progress},
    worker::Request,
};

#[derive(Debug, PartialEq)]
pub enum State {
    Queued,
    Running,
    Finished(Outcome),
}

pub struct Job {
    pub id: usize,
    pub spec: CopySpec,
    pub state: State,
    pub progress: Progress,
    pub cancel: Cancel,
    approval: Option<Info>,
}

impl Job {
    pub fn pending(&self) -> bool {
        matches!(
            self.state,
            State::Queued | State::Running | State::Finished(Outcome::Confirm(_))
        )
    }
    pub fn retryable(&self) -> bool {
        matches!(
            self.state,
            State::Finished(Outcome::Cancelled | Outcome::Failed(_))
        )
    }
}

#[derive(Default)]
pub struct Queue {
    pub jobs: Vec<Job>,
    pub selected: usize,
    serial: usize,
}

impl Queue {
    pub fn enqueue(&mut self, spec: CopySpec) {
        self.serial += 1;
        self.selected = self.jobs.len();
        self.jobs.push(Job {
            id: self.serial,
            spec,
            progress: Progress::default(),
            state: State::Queued,
            cancel: Cancel::default(),
            approval: None,
        });
    }
    pub fn selected(&self) -> Option<&Job> {
        self.jobs.get(self.selected)
    }
    pub fn review(&self) -> Option<&Job> {
        self.jobs
            .iter()
            .find(|j| matches!(j.state, State::Finished(Outcome::Confirm(_))))
    }
    pub fn pending(&self) -> usize {
        self.jobs.iter().filter(|j| j.pending()).count()
    }
    pub fn next(&mut self) -> Option<Request> {
        if self.review().is_some() || self.jobs.iter().any(|j| j.state == State::Running) {
            return None;
        }
        let job = self.jobs.iter_mut().find(|j| j.state == State::Queued)?;
        job.state = State::Running;
        Some(Request::Copy(
            job.id,
            job.spec.clone(),
            job.approval.take(),
            job.cancel.clone(),
        ))
    }
    pub fn approve(&mut self, id: usize) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id)
            && let State::Finished(Outcome::Confirm(info)) = job.state
        {
            job.approval = Some(info);
            job.state = State::Queued;
        }
    }
    pub fn cancel(&mut self, id: usize) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id && j.pending()) {
            job.cancel.set();
            if job.state != State::Running {
                job.state = State::Finished(Outcome::Cancelled)
            }
        }
    }
    pub fn retry(&mut self, id: usize) {
        if let Some(index) = self.jobs.iter().position(|j| j.id == id && j.retryable()) {
            // Retrying goes to the back with a fresh ID and no old approvals.
            let spec = self.jobs.remove(index).spec;
            self.enqueue(spec);
        }
    }
    pub fn update(&mut self, id: usize, p: Progress) {
        if let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.state == State::Running)
        {
            job.progress = p;
        }
    }
    pub fn finish(&mut self, id: usize, result: Outcome, p: Progress) -> Option<(Side, String)> {
        let index = self
            .jobs
            .iter()
            .position(|j| j.id == id && j.state == State::Running)?;
        let job = &mut self.jobs[index];
        job.progress = p;
        if matches!(result, Outcome::Confirm(_)) && !job.cancel.requested() {
            job.state = State::Finished(result);
            self.selected = index;
            return None;
        }
        job.state = State::Finished(if matches!(result, Outcome::Confirm(_)) {
            Outcome::Cancelled
        } else {
            result
        });
        Some((job.spec.from.other(), job.spec.destination_dir.clone()))
    }
    pub fn disconnected(&mut self) {
        for job in &mut self.jobs {
            if job.pending() {
                job.cancel.set();
                job.state = State::Finished(Outcome::Failed(
                    "Connection lost. Reconnect before retrying.".into(),
                ));
            }
        }
    }
    pub fn clear(&mut self) {
        self.jobs.retain(Job::pending);
        self.selected = 0;
    }
}
