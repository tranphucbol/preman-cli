//! Why a run stopped, read off the graph it leaves (plan table "Why it stopped"), and the exit
//! code that goes with it.

use preman_errors::Exit;
use serde_json::Value;

use super::NodeError;
use super::graph::Compiled;
use super::schedule::{EndCause, Failure, GraphEnd, GraphRun, GraphState, unsupported};
use crate::kind::Behaviour;
use crate::wire::{Canceller, Listening, MissReason, NodeName, StopReason, StuckCause, Waited};

const DEFAULT_NOUN: &str = "item";

pub(crate) struct GraphReport<'a> {
    pub(crate) compiled: &'a Compiled,
    pub(crate) graph: &'a GraphRun,
    pub(crate) state: &'a GraphState,
    pub(crate) end: &'a GraphEnd,
    pub(crate) elapsed_ms: f64,
    pub(crate) timeout_ms: u64,
    pub(crate) idle_ms: u64,
    pub(crate) cancelled_by: Canceller,
}

impl GraphReport<'_> {
    fn title(&self, at: usize) -> String {
        self.compiled.nodes[at].title.clone()
    }

    fn noun(&self, at: usize) -> String {
        noun(self.compiled, at)
    }

    fn waited(&self, at: usize) -> Waited {
        waited(self.compiled, self.graph, self.state, at)
    }

    /// The node at `at`, or for a module stopped mid-firing the nodes still firing inside it.
    fn running(&self, at: usize) -> Vec<NodeName> {
        self.state.inside.get(&at).cloned().unwrap_or_else(|| {
            vec![NodeName {
                node: self.graph.node_id(at),
                title: self.title(at),
            }]
        })
    }
}

fn noun(compiled: &Compiled, at: usize) -> String {
    compiled.nodes[at]
        .kind
        .and_then(|kind| kind.item_noun.as_deref())
        .unwrap_or(DEFAULT_NOUN)
        .to_owned()
}

/// The node at `at` of one graph, as a stop reason names a node it waited on.
pub(crate) fn waited(
    compiled: &Compiled,
    graph: &GraphRun,
    state: &GraphState,
    at: usize,
) -> Waited {
    Waited {
        node: graph.node_id(at),
        title: compiled.nodes[at].title.clone(),
        noun: noun(compiled, at),
        seen: state.seen[at],
        nearest: state.nearest[at].clone(),
    }
}

/// The stop reason and the run's exit code.
pub(crate) fn stop_reason(report: &GraphReport<'_>) -> (StopReason, Exit) {
    match report.end.cause {
        EndCause::Cancelled => (
            StopReason::Cancelled {
                by: report.cancelled_by.clone(),
                at_ms: report.elapsed_ms,
            },
            Exit::Transport,
        ),
        EndCause::Timeout => {
            let (waiting, running): (Vec<usize>, Vec<usize>) =
                report.end.busy_at_stop.iter().partition(|&&at| {
                    matches!(
                        report.compiled.nodes[at].behaviour(),
                        Some(Behaviour::Await)
                    )
                });
            (
                StopReason::Timeout {
                    after_ms: as_ms(report.timeout_ms),
                    waiting: waiting.into_iter().map(|at| report.waited(at)).collect(),
                    running: running
                        .into_iter()
                        .flat_map(|at| report.running(at))
                        .collect(),
                },
                Exit::Transport,
            )
        }
        EndCause::Idle => {
            let sources = report
                .end
                .busy_at_stop
                .iter()
                .filter(|&&at| {
                    matches!(
                        report.compiled.nodes[at].behaviour(),
                        Some(Behaviour::Source)
                    )
                })
                .map(|&at| Listening {
                    node: report.graph.node_id(at),
                    title: report.title(at),
                    noun: report.noun(at),
                    seen: match report.state.seen[at] {
                        0 => report.state.emits[at],
                        seen => seen,
                    },
                })
                .collect();
            (
                StopReason::Idle {
                    idle_ms: as_ms(report.idle_ms),
                    sources,
                },
                Exit::Ok,
            )
        }
        EndCause::Failed => failed(report),
        EndCause::Finished => {
            stuck(report).map_or_else(|| completed(report), |stop| (stop, Exit::Cli))
        }
        EndCause::UntilOutput | EndCause::Interrupted => completed(report),
    }
}

fn completed(report: &GraphReport<'_>) -> (StopReason, Exit) {
    let firings = report.state.firings.iter().sum();
    let nodes = u32::try_from(
        report
            .state
            .firings
            .iter()
            .filter(|&&count| count > 0)
            .count(),
    )
    .unwrap_or(u32::MAX);
    (
        StopReason::Completed {
            ms: report.elapsed_ms,
            nodes,
            firings,
        },
        Exit::Ok,
    )
}

fn failed(report: &GraphReport<'_>) -> (StopReason, Exit) {
    match &report.state.failure {
        Some(Failure::Node { node, error }) => {
            let mut at = report.waited(*node);
            let mut error = error;
            // A module's firing that failed for a node inside it: name that node.
            while let NodeError::Inside {
                at: inner,
                error: cause,
            } = error
            {
                at = (**inner).clone();
                error = cause;
            }
            let id = at.node.clone();
            let title = at.title.clone();
            match error {
                NodeError::TestsFailed {
                    failed,
                    total,
                    first,
                } => (
                    StopReason::TestsFailed {
                        node: id,
                        title,
                        failed: *failed,
                        total: *total,
                        first: first.clone(),
                    },
                    Exit::Test,
                ),
                NodeError::TimedOut => (
                    StopReason::Timeout {
                        after_ms: report.elapsed_ms,
                        waiting: vec![at],
                        running: Vec::new(),
                    },
                    Exit::Transport,
                ),
                other => (
                    StopReason::NodeFailed {
                        node: id,
                        title,
                        error: other.message(),
                    },
                    other.exit(),
                ),
            }
        }
        Some(Failure::Unsupported { node }) => (
            StopReason::NodeFailed {
                node: report.graph.node_id(*node),
                title: report.title(*node),
                error: unsupported(report.graph, *node).message,
            },
            Exit::Cli,
        ),
        Some(Failure::LoopLimit { node, count }) => (
            StopReason::LoopLimit {
                node: report.graph.node_id(*node),
                title: report.title(*node),
                count: *count,
            },
            Exit::Cli,
        ),
        None => completed(report),
    }
}

/// A node left holding some inputs but not all, or an Output that never fired: the run could
/// not finish its work. The cause is the furthest upstream node on the missing input's path that
/// never fired, or the one that fired without emitting on it.
fn stuck(report: &GraphReport<'_>) -> Option<StopReason> {
    let state = report.state;
    let partial = (0..report.compiled.nodes.len()).find(|&at| {
        // A skip left over is not a wait: the path it came down was not taken.
        // A held packet is not a wait either: every pass reuses it, and the passes may be none.
        let queues = &state.queues[at];
        queues.iter().any(|(port, queue)| {
            !report.graph.is_held(at, port) && queue.iter().any(super::schedule::Token::is_data)
        }) && queues.values().any(std::collections::VecDeque::is_empty)
    });
    let target = partial.or_else(|| {
        if !state.outputs.is_empty() {
            return None;
        }
        (0..report.compiled.nodes.len()).find(|&at| {
            report.compiled.nodes[at].is_output()
                && state.firings[at] == 0
                && state.skipped[at] == 0
                && !report.graph.connected(at).is_empty()
        })
    })?;
    let port = first_missing(report, target)?;
    let port_label = report.compiled.nodes[target]
        .ports
        .input(&port)
        .map_or_else(|| port.clone(), |def| def.label.clone());
    let mut cause: Option<StuckCause> = None;
    let mut at = target;
    let mut waiting_on = port.clone();
    let mut visited = vec![target];
    while let Some(connection) = report
        .compiled
        .connections
        .iter()
        .find(|c| c.target == at && c.target_port == waiting_on)
    {
        let source = connection.source;
        let fired = state.firings[source] > 0;
        cause = Some(StuckCause {
            node: report.graph.node_id(source),
            title: report.title(source),
            fired,
            port: connection.source_port.clone(),
            port_label: report.compiled.nodes[source]
                .ports
                .output(&connection.source_port)
                .map_or_else(|| connection.source_port.clone(), |def| def.label.clone()),
        });
        if fired || visited.contains(&source) {
            break;
        }
        visited.push(source);
        let Some(next) = first_missing(report, source) else {
            break;
        };
        // Go further up only through a node that never fired either.
        let upstream_fired = report
            .compiled
            .connections
            .iter()
            .find(|c| c.target == source && c.target_port == next)
            .is_some_and(|c| {
                state.firings[c.source] > 0 && state.emitted[c.source].contains(&c.source_port)
            });
        if upstream_fired {
            break;
        }
        at = source;
        waiting_on = next;
    }
    Some(StopReason::Stuck {
        node: report.graph.node_id(target),
        title: report.title(target),
        port,
        port_label,
        cause,
    })
}

fn first_missing(report: &GraphReport<'_>, at: usize) -> Option<String> {
    report.state.queues[at]
        .iter()
        .find(|(_, queue)| queue.is_empty())
        .map(|(port, _)| port.clone())
}

fn as_ms(ms: u64) -> f64 {
    std::time::Duration::from_millis(ms).as_secs_f64() * 1000.0
}

/// The miss that came closest to matching: a different value at the right path before an absent
/// path before a body that was not JSON; among different values, the smallest difference. The
/// latest of equals wins: when order numbers count up towards the one awaited, the last one seen
/// is the one the reader wants named.
#[must_use]
pub fn nearest_miss<'a>(misses: impl IntoIterator<Item = &'a MissReason>) -> Option<MissReason> {
    let mut best: Option<(u8, f64, &MissReason)> = None;
    for miss in misses {
        let (rank, distance) = match miss {
            MissReason::ValueDiffers { got, want, .. } => (0, distance(got, want)),
            MissReason::PathAbsent { .. } => (1, 0.0),
            MissReason::NotJson => (2, 0.0),
        };
        let closer = best.as_ref().is_none_or(|(best_rank, best_distance, _)| {
            (rank, distance) <= (*best_rank, *best_distance)
        });
        if closer {
            best = Some((rank, distance, miss));
        }
    }
    best.map(|(_, _, miss)| miss.clone())
}

fn distance(got: &Value, want: &Value) -> f64 {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs(),
            _ => f64::MAX,
        },
        (Value::String(a), Value::String(b)) => count(levenshtein(a, b)),
        _ => count(levenshtein(&got.to_string(), &want.to_string())),
    }
}

fn count(edits: usize) -> f64 {
    u32::try_from(edits).map_or(f64::MAX, f64::from)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, right) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if left == *right {
                previous
            } else {
                1 + previous.min(above).min(row[j])
            };
            previous = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn differs(got: Value) -> MissReason {
        MissReason::ValueDiffers {
            path: "body.order_no".to_owned(),
            got,
            want: json!("A13"),
        }
    }

    #[test]
    fn given_misses_of_every_kind_when_ranked_then_a_differing_value_beats_an_absent_path() {
        let misses = [
            MissReason::NotJson,
            MissReason::PathAbsent {
                path: "body.order_no".to_owned(),
            },
            differs(json!("Z99")),
        ];
        assert_eq!(nearest_miss(&misses), Some(differs(json!("Z99"))));
    }

    #[test]
    fn given_differing_strings_when_ranked_then_the_fewest_edits_wins() {
        let misses = [
            differs(json!("A12")),
            differs(json!("B77")),
            differs(json!("Z9")),
        ];
        assert_eq!(nearest_miss(&misses), Some(differs(json!("A12"))));
    }

    #[test]
    fn given_equally_near_misses_when_ranked_then_the_latest_wins() {
        let misses = [
            differs(json!("A10")),
            differs(json!("A11")),
            differs(json!("A12")),
        ];
        assert_eq!(nearest_miss(&misses), Some(differs(json!("A12"))));
    }

    #[test]
    fn given_differing_numbers_when_ranked_then_the_smallest_gap_wins() {
        let want = |got: Value| MissReason::ValueDiffers {
            path: "body.amount".to_owned(),
            got,
            want: json!(100),
        };
        let misses = [want(json!(10)), want(json!(99)), want(json!(150))];
        assert_eq!(nearest_miss(&misses), Some(want(json!(99))));
    }

    #[test]
    fn given_no_misses_when_ranked_then_there_is_no_nearest() {
        assert_eq!(nearest_miss(&[]), None);
    }
}
