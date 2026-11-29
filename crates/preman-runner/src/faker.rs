//! One `FakerSource` per process (ADR-035): the TypeScript's faker is a module singleton, so
//! with `PREMAN_FAKER_SEED` set, the values a run draws continue the sequence the previous run
//! left off at. A `FakerSource` owns a QuickJS runtime and cannot cross threads, so it lives on
//! a thread of its own and every run, template and sandbox asks it through a channel.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use core_errors_rs::PremanError;
use core_scripts_rs::faker::FakerSource;
use core_vars_rs::port::interpolate::DynamicSource;

/// QuickJS wants a deep stack; see RULES (Sandbox threads).
const FAKER_STACK_BYTES: usize = 8 * 1024 * 1024;

type Reply = Sender<Result<String, PremanError>>;

static FAKER: OnceLock<Mutex<Sender<(String, Reply)>>> = OnceLock::new();

fn start() -> Mutex<Sender<(String, Reply)>> {
    let (requests, inbox) = channel::<(String, Reply)>();
    let spawned = std::thread::Builder::new()
        .name("preman-faker".to_owned())
        .stack_size(FAKER_STACK_BYTES)
        .spawn(move || {
            let mut source = FakerSource::from_env();
            for (name, reply) in inbox {
                let _ = reply.send(source.generate(&name));
            }
        });
    if let Err(error) = spawned {
        // Every request then fails with this, which is what a faker that cannot start does.
        let reason = error.to_string();
        let (failing, inbox) = channel::<(String, Reply)>();
        std::thread::spawn(move || {
            for (_, reply) in inbox {
                let _ = reply.send(Err(PremanError::new(format!(
                    "the faker engine could not start: {reason}"
                ))));
            }
        });
        return Mutex::new(failing);
    }
    Mutex::new(requests)
}

/// The process's faker, as a `DynamicSource`. Cheap to make; every handle draws from the same
/// sequence.
#[derive(Clone, Copy, Debug, Default)]
pub struct SharedFaker;

impl DynamicSource for SharedFaker {
    fn generate(&mut self, name: &str) -> Result<String, PremanError> {
        let (reply, answer) = channel();
        let gone = || PremanError::new("the faker engine stopped");
        FAKER
            .get_or_init(start)
            .lock()
            .map_err(|_| gone())?
            .send((name.to_owned(), reply))
            .map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?
    }
}
