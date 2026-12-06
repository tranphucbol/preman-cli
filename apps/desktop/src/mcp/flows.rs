//! What an agent reads of a flow run (record 105): how it stopped, every firing and what it
//! did, the items its sources saw and missed grouped by why, and the start of each packet. Built
//! from the run's events alone, the live ones `run_flow` collected or the ones history kept.

use std::collections::HashMap;

use protocol::flow::{FlowEnvelope, FlowEvent, MissReason, PacketId, Verdict};
use protocol::history::FlowPacket;
use protocol::{RunEvent, TestStatus};
use serde_json::{Map, Value, json};

/// How much of a packet an answer carries.
const PACKET_PREVIEW_BYTES: usize = 1024;
/// Items shown under one miss reason; the rest are counted.
const MISS_EXAMPLES: usize = 3;

/// Node titles by id, from the flow file as it is now; a node it no longer has shows its id.
pub type Titles = HashMap<String, String>;

fn title<'a>(titles: &'a Titles, node: &'a str) -> &'a str {
    titles.get(node).map_or(node, String::as_str)
}

fn clip(text: &str) -> (String, bool) {
    if text.len() <= PACKET_PREVIEW_BYTES {
        return (text.to_owned(), false);
    }
    let mut end = PACKET_PREVIEW_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn reason_key(reason: &MissReason) -> &'static str {
    match reason {
        MissReason::ValueDiffers { .. } => "value-differs",
        MissReason::PathAbsent { .. } => "path-absent",
        MissReason::NotJson => "not-json",
    }
}

/// A request a firing sent, from the runner's events the flow wrapped.
fn request(entry: &mut Map<String, Value>, event: &RunEvent) {
    match event {
        RunEvent::RequestStart { name, node_id, .. } => {
            entry.insert("name".into(), json!(name));
            entry.insert("request".into(), json!(node_id));
        }
        RunEvent::RequestSent { target, .. } => {
            entry.insert("target".into(), json!(target));
        }
        RunEvent::ResponseHead { head, .. } => {
            entry.insert("status".into(), json!(head.status));
        }
        RunEvent::ResponseFailure { failure, .. } => {
            entry.insert("failure".into(), json!(failure.message));
        }
        RunEvent::Test { result, .. } => {
            let key = match result.status {
                TestStatus::Passed => "testsPassed",
                TestStatus::Failed => "testsFailed",
                TestStatus::Skipped => "testsSkipped",
            };
            let count = entry.get(key).and_then(Value::as_u64).unwrap_or(0);
            entry.insert(key.into(), json!(count + 1));
        }
        RunEvent::RequestEnd { exit_code, .. } => {
            entry.insert("exitCode".into(), json!(exit_code));
        }
        _ => {}
    }
}

#[derive(Default)]
struct Misses {
    count: u64,
    examples: Vec<Value>,
}

/// The run as an agent reads it. `packets` are the ones history kept; without them each packet
/// shows the preview its event carried.
pub fn summary(events: &[FlowEnvelope], packets: &[FlowPacket], titles: &Titles) -> Value {
    let mut answer = Map::new();
    let mut firings: Vec<Map<String, Value>> = Vec::new();
    let mut at: HashMap<(String, u32), usize> = HashMap::new();
    let mut misses: Vec<((String, &'static str), Misses)> = Vec::new();
    let mut dropped: Vec<Value> = Vec::new();
    let mut previews: Vec<(PacketId, u64, String, bool)> = Vec::new();
    for envelope in events {
        if answer.is_empty() {
            answer.insert("runId".into(), json!(envelope.run_id));
        }
        match &envelope.event {
            FlowEvent::RunStart {
                flow,
                file,
                scenario,
                environment,
                inputs,
                ..
            } => {
                answer.insert("flow".into(), json!(flow));
                answer.insert("file".into(), json!(file));
                if let Some(scenario) = scenario {
                    answer.insert("scenario".into(), json!(scenario));
                }
                if let Some(environment) = environment {
                    answer.insert("environment".into(), json!(environment));
                }
                answer.insert("inputs".into(), inputs.clone());
            }
            FlowEvent::FiringStart { node, firing, .. } => {
                let mut entry = Map::new();
                entry.insert("node".into(), json!(node));
                entry.insert("title".into(), json!(title(titles, node)));
                entry.insert("firing".into(), json!(firing));
                at.insert((node.clone(), *firing), firings.len());
                firings.push(entry);
            }
            FlowEvent::Emit {
                node,
                firing,
                port,
                packet,
                ..
            } => {
                if let Some(entry) = at.get(&(node.clone(), *firing)).map(|index| &mut firings[*index]) {
                    let list = entry.entry("emitted").or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(list) = list {
                        list.push(json!({ "port": port, "packet": packet.id }));
                    }
                }
                let (preview, cut) = clip(&packet.preview);
                previews.push((
                    packet.id,
                    packet.bytes,
                    preview,
                    cut || packet.bytes > packet.preview.len() as u64,
                ));
            }
            FlowEvent::Request { node, firing, event } => {
                if let Some(entry) = at.get(&(node.clone(), *firing)).map(|index| &mut firings[*index]) {
                    let list = entry.entry("requests").or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(list) = list {
                        if matches!(event, RunEvent::RequestStart { .. }) {
                            list.push(Value::Object(Map::new()));
                        }
                        if let Some(Value::Object(request_entry)) = list.last_mut() {
                            request(request_entry, event);
                        }
                    }
                }
            }
            FlowEvent::Note { node, firing, text, .. } => {
                if let Some(entry) = at.get(&(node.clone(), *firing)).map(|index| &mut firings[*index]) {
                    let list = entry.entry("notes").or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(list) = list {
                        list.push(json!(text));
                    }
                }
            }
            FlowEvent::FiringEnd {
                node,
                firing,
                status,
                ms,
                error,
            } => {
                if let Some(entry) = at.get(&(node.clone(), *firing)).map(|index| &mut firings[*index]) {
                    entry.insert("status".into(), json!(status));
                    entry.insert("ms".into(), json!(ms));
                    if let Some(error) = error {
                        entry.insert("error".into(), json!(error.message));
                    }
                }
            }
            FlowEvent::Received {
                node, item, verdict, ..
            } => {
                let (key, example) = match verdict {
                    Verdict::Missed { reason } => {
                        let mut example = json!({ "item": item.title });
                        match reason {
                            MissReason::ValueDiffers { path, got, want } => {
                                example["path"] = json!(path);
                                example["got"] = got.clone();
                                example["want"] = want.clone();
                            }
                            MissReason::PathAbsent { path } => example["path"] = json!(path),
                            MissReason::NotJson => {}
                        }
                        (reason_key(reason), example)
                    }
                    Verdict::Ignored => ("ignored", json!({ "item": item.title })),
                    Verdict::Matched { .. } | Verdict::Buffered => continue,
                };
                let group = (node.clone(), key);
                let index = misses.iter().position(|(seen, _)| *seen == group).unwrap_or_else(|| {
                    misses.push((group, Misses::default()));
                    misses.len() - 1
                });
                let found = &mut misses[index].1;
                found.count += 1;
                if found.examples.len() < MISS_EXAMPLES {
                    found.examples.push(example);
                }
            }
            FlowEvent::Dropped { node, what, count } => {
                dropped.push(json!({ "node": node, "title": title(titles, node), "what": what, "count": count }));
            }
            FlowEvent::RunEnd {
                outcome,
                exit_code,
                stop,
            } => {
                answer.insert("exitCode".into(), json!(exit_code));
                answer.insert("stop".into(), json!(stop.sentence()));
                answer.insert("stopReason".into(), json!(stop));
                answer.insert(
                    "outputs".into(),
                    json!(
                        outcome
                            .outputs
                            .iter()
                            .map(|output| json!({ "key": output.key, "packet": output.packet.id }))
                            .collect::<Vec<_>>()
                    ),
                );
                for output in &outcome.outputs {
                    let (preview, cut) = clip(&output.packet.preview);
                    previews.push((
                        output.packet.id,
                        output.packet.bytes,
                        preview,
                        cut || output.packet.bytes > output.packet.preview.len() as u64,
                    ));
                }
            }
            FlowEvent::Waiting { .. } => {}
        }
    }
    answer.insert(
        "firings".into(),
        Value::Array(firings.into_iter().map(Value::Object).collect()),
    );
    answer.insert(
        "misses".into(),
        json!(
            misses
                .into_iter()
                .map(|((node, reason), found)| json!({
                    "node": node,
                    "title": title(titles, &node),
                    "reason": reason,
                    "count": found.count,
                    "examples": found.examples,
                }))
                .collect::<Vec<_>>()
        ),
    );
    if !dropped.is_empty() {
        answer.insert("dropped".into(), Value::Array(dropped));
    }
    let mut shown: Vec<Value> = Vec::new();
    let kept: HashMap<PacketId, &FlowPacket> = packets.iter().map(|packet| (packet.id, packet)).collect();
    let mut seen = std::collections::HashSet::new();
    for (id, bytes, preview, cut) in previews {
        if !seen.insert(id) {
            continue;
        }
        let (preview, cut) = match kept.get(&id) {
            Some(packet) => {
                let (text, clipped) = clip(&packet.data);
                (text, clipped || packet.cut)
            }
            None => (preview, cut),
        };
        shown.push(json!({ "id": id, "bytes": bytes, "preview": preview, "cut": cut }));
    }
    answer.insert("packets".into(), Value::Array(shown));
    Value::Object(answer)
}

#[cfg(test)]
mod tests {
    use protocol::flow::{FiringStatus, FlowOutcomeWire, ItemPreview, PacketRef, StopReason};

    use super::*;

    fn envelope(seq: u64, event: FlowEvent) -> FlowEnvelope {
        FlowEnvelope {
            run_id: "flow-1".to_owned(),
            seq,
            t_ms: seq as f64,
            event,
        }
    }

    fn missed(path: &str) -> FlowEvent {
        FlowEvent::Received {
            node: "w41t0001".to_owned(),
            resource: "callbacks".to_owned(),
            item: ItemPreview {
                title: "POST /ipn".to_owned(),
                key: None,
                headers: Vec::new(),
                body: None,
            },
            verdict: Verdict::Missed {
                reason: MissReason::PathAbsent { path: path.to_owned() },
            },
        }
    }

    #[test]
    fn given_a_run_when_summarised_then_firings_misses_and_packets_are_grouped() {
        let packet = PacketRef {
            id: 1,
            bytes: 2,
            preview: "{}".to_owned(),
            body_handle: None,
        };
        let events = vec![
            envelope(
                0,
                FlowEvent::FiringStart {
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    inputs: Vec::new(),
                },
            ),
            envelope(
                1,
                FlowEvent::Emit {
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    port: "success".to_owned(),
                    packet: packet.clone(),
                    parents: Vec::new(),
                },
            ),
            envelope(
                2,
                FlowEvent::FiringEnd {
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    status: FiringStatus::Ok,
                    ms: 4.0,
                    error: None,
                },
            ),
            envelope(3, missed("body.orderId")),
            envelope(4, missed("body.orderId")),
            envelope(
                5,
                FlowEvent::RunEnd {
                    outcome: FlowOutcomeWire {
                        outputs: Vec::new(),
                        nodes: 1,
                        firings: 1,
                    },
                    exit_code: 0,
                    stop: StopReason::Completed {
                        ms: 5.0,
                        nodes: 1,
                        firings: 1,
                    },
                },
            ),
        ];
        let titles = Titles::from([("l0gin001".to_owned(), "Login".to_owned())]);
        let summary = summary(&events, &[], &titles);
        assert_eq!(summary["runId"], "flow-1");
        assert_eq!(summary["exitCode"], 0);
        assert_eq!(summary["firings"][0]["title"], "Login");
        assert_eq!(summary["firings"][0]["status"], "ok");
        assert_eq!(summary["firings"][0]["emitted"][0]["packet"], 1);
        assert_eq!(summary["misses"][0]["reason"], "path-absent");
        assert_eq!(summary["misses"][0]["count"], 2);
        assert_eq!(summary["packets"][0]["preview"], "{}");
        assert!(summary["stop"].as_str().unwrap().starts_with("Completed"));
    }
}
