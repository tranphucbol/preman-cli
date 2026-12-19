//! Held writes: the transaction stays open after the result is shown, until the window commits
//! or rolls it back, or [`HOLD_SECONDS`] pass and it rolls back by itself.
//!
//! The connection lives on its own thread and runtime, because the run that opened it ends when
//! its result is in, and the engine host answers the commit as a later, separate call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use preman_errors::PremanError;
use tokio::sync::oneshot;

use crate::{Decision, Dialect, Ending, Finish, Query, SqlResult, WriteMode, execute};

/// How long a held transaction waits for a decision before it rolls back.
pub const HOLD_SECONDS: u64 = 60;

// A std channel, so the engine host can wait for the answer without a runtime of its own.
type Reply = std::sync::mpsc::SyncSender<Result<Ending, PremanError>>;
type Order = (Decision, Reply);

static HOLDS: LazyLock<Mutex<HashMap<u64, oneshot::Sender<Order>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_HOLD: AtomicU64 = AtomicU64::new(1);

fn holds() -> std::sync::MutexGuard<'static, HashMap<u64, oneshot::Sender<Order>>> {
    HOLDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// True while hold `id` waits for a decision.
pub fn hold_is_open(id: u64) -> bool {
    holds().contains_key(&id)
}

/// Commits or rolls back hold `id`, and says what became of it.
pub fn finish_hold(id: u64, commit: bool) -> Result<Ending, PremanError> {
    let Some(order) = holds().remove(&id) else {
        return Err(
            PremanError::new("the transaction is no longer open").with_details([format!(
                "it rolled back by itself after {HOLD_SECONDS} s, or it was already finished; run \
             the request again"
            )]),
        );
    };
    let decision = if commit {
        Decision::Commit
    } else {
        Decision::Rollback
    };
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    if order.send((decision, reply)).is_err() {
        return Err(PremanError::new("the transaction is no longer open"));
    }
    answer
        .recv()
        .unwrap_or_else(|_| Err(PremanError::new("the transaction is no longer open")))
}

struct Held {
    id: u64,
    result: Option<oneshot::Sender<Result<SqlResult, PremanError>>>,
    reply: Option<Reply>,
}

impl Finish for Held {
    async fn decide(&mut self, result: &SqlResult) -> Decision {
        let (order, orders) = oneshot::channel();
        holds().insert(self.id, order);
        let mut shown = result.clone();
        shown.ending = Ending::Held {
            id: self.id,
            seconds: HOLD_SECONDS,
        };
        if let Some(sender) = self.result.take()
            && sender.send(Ok(shown)).is_err()
        {
            holds().remove(&self.id);
            return Decision::Rollback;
        }
        let decision = tokio::select! {
            order = orders => match order {
                Ok((decision, reply)) => {
                    self.reply = Some(reply);
                    decision
                }
                Err(_) => Decision::Rollback,
            },
            () = tokio::time::sleep(Duration::from_secs(HOLD_SECONDS)) => Decision::Rollback,
        };
        holds().remove(&self.id);
        decision
    }
}

/// Runs `query` on its own thread and returns its result while the transaction stays open.
pub(crate) async fn run_held(
    query: Query,
    dialect: Dialect,
    cancel: crate::Cancel<'_>,
) -> Result<SqlResult, PremanError> {
    debug_assert_eq!(query.write, WriteMode::Hold);
    let id = NEXT_HOLD.fetch_add(1, Ordering::Relaxed);
    let (result_tx, result_rx) = oneshot::channel();
    let (cancel_tx, cancel_rx) = oneshot::channel::<PremanError>();
    std::thread::Builder::new()
        .name(format!("preman-sql-hold-{id}"))
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = result_tx.send(Err(PremanError::new(format!(
                        "could not start the SQL worker: {error}"
                    ))));
                    return;
                }
            };
            runtime.block_on(async move {
                let cancel = Box::pin(async move {
                    match cancel_rx.await {
                        Ok(error) => error,
                        Err(_) => std::future::pending().await,
                    }
                });
                let mut held = Held {
                    id,
                    result: Some(result_tx),
                    reply: None,
                };
                let outcome = execute(&query, dialect, cancel, &mut held).await;
                match (held.result.take(), held.reply.take()) {
                    (Some(sender), _) => {
                        let _ = sender.send(outcome);
                    }
                    (None, Some(reply)) => {
                        let _ = reply.send(outcome.map(|result| result.ending));
                    }
                    (None, None) => {}
                }
            });
        })
        .map_err(|error| PremanError::new(format!("could not start the SQL worker: {error}")))?;
    tokio::select! {
        result = result_rx => result.unwrap_or_else(|_| Err(PremanError::new("the SQL worker stopped"))),
        error = cancel => {
            let _ = cancel_tx.send(error.clone());
            Err(error)
        }
    }
}
