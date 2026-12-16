//! The lines a code mock writes outside a call (decision 17): as its file loads, from its timers,
//! on a reload. A call's own lines go with its capture; these go to a ring per running mock.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use preman_mock::ScriptNote;

use crate::MockLog;

pub use preman_mock::MockLogRecord as LogRecord;

/// The records one running mock keeps; the oldest go first.
pub const LOG_RING: usize = 1000;

/// Told each record as the ring keeps it: the desktop host pushes them to the window.
pub type OnRecord = Arc<dyn Fn(&LogRecord) + Send + Sync>;

#[derive(Default)]
struct Ring {
    records: VecDeque<LogRecord>,
    next: u64,
}

/// Keeps the newest [`LOG_RING`] lines, and hands each on to `then` when there is one.
pub struct LogRing {
    ring: Mutex<Ring>,
    then: Option<OnRecord>,
}

impl LogRing {
    pub fn new(then: Option<OnRecord>) -> Self {
        LogRing {
            ring: Mutex::new(Ring::default()),
            then,
        }
    }

    /// The kept records numbered past `after`, oldest first; every kept one for `None`.
    pub fn after(&self, after: Option<u64>) -> Vec<LogRecord> {
        let ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        ring.records
            .iter()
            .filter(|record| after.is_none_or(|after| record.seq > after))
            .cloned()
            .collect()
    }

    /// Forgets the kept records; the numbers go on counting, so a reader's `after` stays good.
    pub fn clear(&self) {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .records
            .clear();
    }
}

impl MockLog for LogRing {
    fn note(&self, note: &ScriptNote) {
        let record = {
            let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
            ring.next += 1;
            let record = LogRecord {
                seq: ring.next,
                at: now(),
                note: note.clone(),
            };
            ring.records.push_back(record.clone());
            while ring.records.len() > LOG_RING {
                ring.records.pop_front();
            }
            record
        };
        if let Some(then) = &self.then {
            then(&record);
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> ScriptNote {
        ScriptNote {
            kind: "console".to_string(),
            text: text.to_string(),
            detail: None,
        }
    }

    #[test]
    fn given_more_lines_than_the_ring_when_written_then_newest_kept_in_order() {
        let ring = LogRing::new(None);
        for n in 0..(LOG_RING + 5) {
            ring.note(&line(&n.to_string()));
        }
        let kept = ring.after(None);
        assert_eq!(kept.len(), LOG_RING);
        assert_eq!(kept[0].note.text, "5");
        assert_eq!(kept[0].seq, 6);
        let last = kept.last().map(|record| record.seq);
        assert_eq!(ring.after(last), []);
        assert_eq!(ring.after(Some(1004)).len(), 1);
    }

    #[test]
    fn given_a_listener_when_a_line_is_written_then_it_gets_the_numbered_record() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let told = Arc::clone(&seen);
        let ring = LogRing::new(Some(Arc::new(move |record: &LogRecord| {
            told.lock().unwrap().push(record.seq);
        })));
        ring.note(&line("a"));
        ring.clear();
        ring.note(&line("b"));
        assert_eq!(*seen.lock().unwrap(), [1, 2]);
        assert_eq!(ring.after(None).len(), 1);
    }
}
