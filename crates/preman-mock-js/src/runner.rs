//! The thread a code mock's realm lives on (decision 4). QuickJS is single-threaded, so the
//! realm never leaves it: calls arrive as jobs, one at a time, and the timers the script set run
//! between them.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use preman_scripts::mock::{
    MockCallReport, MockNote, MockRealm, MockRealmOptions, MockRequest, MockStateHost, StateReply,
};
use preman_workspace::mocks::{CodeMock, Scenario};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::MockLog;
use crate::state::{StateKeeper, StateStore};

pub(crate) enum Job {
    Call {
        request: MockRequest,
        reply: oneshot::Sender<Outcome>,
    },
    /// Make a realm from the mock as it is now saved; the old one answers until it is ready.
    Reload {
        mock: Box<CodeMock>,
        reply: Sender<Result<(), String>>,
    },
    Stop,
}

pub(crate) enum Outcome {
    Ended(MockCallReport),
    /// The scenario's file is missing or did not load; the handler never ran.
    LoadFailed {
        message: String,
        missing: bool,
        notes: Vec<MockNote>,
    },
}

/// Why a realm could not be made: the message and what the script wrote before it failed.
pub(crate) struct Failed {
    pub message: String,
    pub missing: bool,
    pub notes: Vec<MockNote>,
}

/// `pm.state` for the realm: the running mock's store, a note for every change, and the keeper
/// told of it.
struct StateHost {
    store: Arc<Mutex<StateStore>>,
    keeper: Option<Arc<dyn StateKeeper>>,
    /// The call running now, as its changes name it.
    cause: Arc<Mutex<Option<String>>>,
}

impl MockStateHost for StateHost {
    fn state(
        &self,
        session: &str,
        op: &str,
        key: Option<&str>,
        args: &str,
    ) -> Result<StateReply, String> {
        let args: Vec<Value> = serde_json::from_str(args).map_err(|e| e.to_string())?;
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = store.apply(session, op, key, &args)?;
        drop(store);
        let note = answer.change.map(|mut change| {
            change.caused_by = self
                .cause
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(keeper) = &self.keeper {
                keeper.changed(&change);
            }
            MockNote {
                kind: "state".to_string(),
                text: change.text(),
                detail: change.detail(),
            }
        });
        Ok(StateReply {
            value: answer.value.map(|value| value.to_string()),
            note,
        })
    }
}

pub(crate) struct Runner {
    mock: CodeMock,
    options: MockRealmOptions,
    /// The scenario calls without `x-mock-scenario` get; loaded with the realm.
    default: String,
    store: Arc<Mutex<StateStore>>,
    keeper: Option<Arc<dyn StateKeeper>>,
    cause: Arc<Mutex<Option<String>>>,
    log: Arc<dyn MockLog>,
    realm: Option<MockRealm>,
    loaded: HashSet<String>,
}

impl Runner {
    /// Makes the realm and loads the default scenario, so a mock that cannot start fails here.
    pub fn start(
        mock: CodeMock,
        options: MockRealmOptions,
        default: String,
        store: Arc<Mutex<StateStore>>,
        keeper: Option<Arc<dyn StateKeeper>>,
        log: Arc<dyn MockLog>,
    ) -> Result<Runner, Failed> {
        let mut runner = Runner {
            mock,
            options,
            default,
            store,
            keeper,
            cause: Arc::new(Mutex::new(None)),
            log,
            realm: None,
            loaded: HashSet::new(),
        };
        let (realm, notes) = runner.fresh(&runner.mock)?;
        runner.tell(&notes);
        runner.realm = Some(realm);
        runner.loaded.insert(runner.default.clone());
        Ok(runner)
    }

    pub fn run(mut self, jobs: &Receiver<Job>) {
        loop {
            let next = self.realm.as_ref().and_then(MockRealm::next_timer);
            let job = match next {
                Some(due) => match jobs.recv_timeout(due.saturating_duration_since(Instant::now()))
                {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        self.timers();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match jobs.recv() {
                    Ok(job) => job,
                    Err(_) => return,
                },
            };
            match job {
                Job::Call { request, reply } => {
                    let outcome = self.call(&request);
                    let _ = reply.send(outcome);
                }
                Job::Reload { mock, reply } => {
                    let _ = reply.send(self.reload(*mock));
                }
                Job::Stop => return,
            }
        }
    }

    fn call(&mut self, request: &MockRequest) -> Outcome {
        let mut notes = match self.ensure(&request.scenario) {
            Ok(notes) => notes,
            Err(failed) => {
                return Outcome::LoadFailed {
                    message: failed.message,
                    missing: failed.missing,
                    notes: failed.notes,
                };
            }
        };
        let Some(realm) = self.realm.as_mut() else {
            return Outcome::LoadFailed {
                message: "the mock's realm is not running".to_string(),
                missing: false,
                notes,
            };
        };
        let path = request.url.split('?').next().unwrap_or_default();
        *self.cause.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(format!("{} {path}", request.method));
        let mut report = realm.call(request);
        *self.cause.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if report.end.spoils_realm() {
            self.renew();
        }
        notes.append(&mut report.notes);
        report.notes = notes;
        Outcome::Ended(report)
    }

    /// Loads the scenario's file the first time a call asks for it.
    fn ensure(&mut self, scenario: &str) -> Result<Vec<MockNote>, Failed> {
        if self.realm.is_none() {
            self.renew();
        }
        if self.loaded.contains(scenario) {
            return Ok(Vec::new());
        }
        let Some(wanted) = self.mock.scenario(scenario).cloned() else {
            return Err(missing(format!("the mock has no scenario \"{scenario}\"")));
        };
        let source = source_of(&wanted)?;
        let Some(realm) = self.realm.as_mut() else {
            return Err(missing("the mock's realm is not running".to_string()));
        };
        match realm.load(&wanted.name, &wanted.file, &wanted.absolute, &source) {
            Ok(load) => {
                self.loaded.insert(wanted.name);
                Ok(load.notes)
            }
            Err(error) => {
                if error.spoiled {
                    self.renew();
                }
                Err(Failed {
                    message: error.message,
                    missing: false,
                    notes: error.notes,
                })
            }
        }
    }

    fn timers(&mut self) {
        let Some(realm) = self.realm.as_mut() else {
            return;
        };
        let (notes, spoiled) = realm.run_timers();
        self.tell(&notes);
        if spoiled {
            self.renew();
        }
    }

    /// A realm the script spoiled is made again; `pm.state` outlives it, the module's own
    /// variables do not.
    fn renew(&mut self) {
        self.realm = None;
        self.loaded.clear();
        match self.fresh(&self.mock) {
            Ok((realm, notes)) => {
                self.tell(&notes);
                self.realm = Some(realm);
                self.loaded.insert(self.default.clone());
            }
            Err(failed) => {
                self.tell(&failed.notes);
                self.tell(&[error_note(failed.message)]);
            }
        }
    }

    fn reload(&mut self, mock: CodeMock) -> Result<(), String> {
        if mock.scenario(&self.default).is_none() {
            return Err(format!("the mock has no scenario \"{}\" now", self.default));
        }
        let (realm, notes) = self.fresh(&mock).map_err(|failed| {
            self.tell(&failed.notes);
            failed.message
        })?;
        self.tell(&notes);
        self.mock = mock;
        self.realm = Some(realm);
        self.loaded.clear();
        self.loaded.insert(self.default.clone());
        Ok(())
    }

    fn fresh(&self, mock: &CodeMock) -> Result<(MockRealm, Vec<MockNote>), Failed> {
        let host = Rc::new(StateHost {
            store: Arc::clone(&self.store),
            keeper: self.keeper.clone(),
            cause: Arc::clone(&self.cause),
        });
        let mut realm = MockRealm::new(&self.options, host).map_err(|message| Failed {
            message,
            missing: false,
            notes: Vec::new(),
        })?;
        let Some(default) = mock.scenario(&self.default) else {
            return Err(missing(format!(
                "the mock has no scenario \"{}\"",
                self.default
            )));
        };
        let source = source_of(default)?;
        let load = realm
            .load(&default.name, &default.file, &default.absolute, &source)
            .map_err(|error| Failed {
                message: error.message,
                missing: false,
                notes: error.notes,
            })?;
        Ok((realm, load.notes))
    }

    fn tell(&self, notes: &[MockNote]) {
        for note in notes {
            self.log.note(&crate::script_note(note.clone()));
        }
    }
}

fn source_of(scenario: &Scenario) -> Result<String, Failed> {
    if scenario.missing {
        return Err(missing(format!(
            "scenario \"{}\" names {}, which does not exist",
            scenario.name, scenario.file
        )));
    }
    std::fs::read_to_string(&scenario.absolute).map_err(|e| {
        missing(format!(
            "scenario \"{}\" cannot read {}: {e}",
            scenario.name, scenario.file
        ))
    })
}

fn missing(message: String) -> Failed {
    Failed {
        message,
        missing: true,
        notes: Vec::new(),
    }
}

fn error_note(text: String) -> MockNote {
    MockNote {
        kind: "error".to_string(),
        text,
        detail: None,
    }
}
