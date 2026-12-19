//! What `preman run` shows while a gRPC stream is open, and how it stops one (plan 037,
//! decisions 10 and 11): each received message is printed as it arrives, sent ones under
//! `--verbose`, and the first Ctrl-C cancels the call in flight so the run still reports.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use preman_errors::Exit;
use preman_runner::wire::SentRequest;
use preman_runner::{AbortSignal, GrpcCallHeading, RunEvent, RunEventSink};
use serde_json::Value;

use crate::cli::{err, out};
use crate::color::dim;
use crate::render::outcome::{colorize_json, grpc_header_lines};

/// The run id when no history is listening: nothing outside this process reads it.
const LOCAL_RUN_ID: &str = "cli";
const SENT_EVENT: &str = "sent";
const RECEIVED_EVENT: &str = "received";
const SENT_LABEL: &str = "↑ sent";
const RECEIVED_LABEL: &str = "↓ received";
const CANCELLING_LINE: &str = "cancelling the request; Ctrl-C again to quit at once";

/// Prints a gRPC stream's frames, then hands every event on to the history, if there is one.
pub struct StreamPrinter {
    run_id: String,
    verbose: bool,
    next: Option<Arc<dyn RunEventSink>>,
    /// The nodes whose frames are gRPC messages; an HTTP stream's are not printed.
    grpc: Mutex<HashSet<String>>,
}

impl StreamPrinter {
    pub fn new(next: Option<Arc<dyn RunEventSink>>, verbose: bool) -> Self {
        Self {
            run_id: next
                .as_ref()
                .map_or(LOCAL_RUN_ID, |next| next.run_id())
                .to_owned(),
            verbose,
            next,
            grpc: Mutex::default(),
        }
    }

    fn print(&self, event: &RunEvent) {
        match event {
            RunEvent::RequestSent {
                node_id,
                sent: SentRequest::Grpc { .. },
                ..
            } => {
                self.grpc
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(node_id.clone());
            }
            RunEvent::ResponseFrames {
                node_id, frames, ..
            } => {
                if !self
                    .grpc
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains(node_id)
                {
                    return;
                }
                for frame in frames {
                    let label = match frame.event.as_str() {
                        SENT_EVENT if self.verbose => SENT_LABEL,
                        RECEIVED_EVENT if self.verbose => RECEIVED_LABEL,
                        RECEIVED_EVENT => "",
                        _ => continue,
                    };
                    let message = serde_json::from_str::<Value>(&frame.data).ok();
                    let mut text = String::new();
                    if !label.is_empty() {
                        text.push_str(&dim(label));
                        text.push('\n');
                    }
                    text.push_str(&colorize_json(message.as_ref()));
                    text.push('\n');
                    out(&text);
                }
            }
            _ => {}
        }
    }
}

impl RunEventSink for StreamPrinter {
    fn run_id(&self) -> &str {
        &self.run_id
    }

    fn emit(&self, event: RunEvent) {
        self.print(&event);
        if let Some(next) = &self.next {
            next.emit(event);
        }
    }

    /// Printing gRPC messages must not change how an HTTP response is read: without a history
    /// the run had no sink, and `--timeout` stays the hard ceiling record 052 promises scripts.
    fn streams_http(&self) -> bool {
        self.next.as_ref().is_some_and(|next| next.streams_http())
    }

    /// The call is named before its first message, so what follows reads as its answer.
    fn grpc_stream_opening(&self, node_id: &str, call: &GrpcCallHeading) {
        out(&format!("{}\n", grpc_header_lines(call).join("\n")));
        if let Some(next) = &self.next {
            next.grpc_stream_opening(node_id, call);
        }
    }
}

/// The first Ctrl-C trips `signal`, which a stream reports as finished (decision 9); the second
/// quits without waiting for the run to report.
pub fn cancel_on_interrupt(signal: AbortSignal) {
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            err(&format!("{}\n", dim(CANCELLING_LINE)));
            signal.abort();
            if tokio::signal::ctrl_c().await.is_ok() {
                std::process::exit(Exit::Transport.code());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct History;

    impl RunEventSink for History {
        fn run_id(&self) -> &str {
            "history"
        }

        fn emit(&self, _event: RunEvent) {}
    }

    #[test]
    fn given_no_history_when_the_printer_is_the_sink_then_http_is_read_whole() {
        assert!(!StreamPrinter::new(None, false).streams_http());
    }

    #[test]
    fn given_a_history_when_the_printer_wraps_it_then_http_streams_as_it_did_without_the_printer() {
        assert!(StreamPrinter::new(Some(Arc::new(History)), false).streams_http());
    }
}
