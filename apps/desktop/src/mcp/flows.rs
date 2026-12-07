//! What an agent reads of a flow run (record 105): how it stopped, every firing and what it
//! did, the items its sources saw and missed grouped by why, and the start of each packet. Built
//! from the run's events alone, the live ones `run_flow` collected or the ones history kept.
//!
//! Values under keys that look like credentials are masked, as `read_history` masks them, and a
//! long run is cut to its first and last firings and packets so an answer stays readable.

use std::collections::HashMap;

use protocol::flow::{FlowEnvelope, FlowEvent, MissReason, PacketId, Verdict};
use protocol::history::{FlowPacket, MASK, is_secret};
use protocol::{RunEvent, TestStatus};
use serde_json::{Map, Value, json};

/// How much of a packet an answer carries.
const PACKET_PREVIEW_BYTES: usize = 1024;
/// How much of a packet an answer carries once the whole answer is over [`ANSWER_BYTES`].
const PACKET_PREVIEW_SHORT: usize = 128;
/// How much of a note an answer carries.
const NOTE_BYTES: usize = 1024;
/// Items shown under one miss reason; the rest are counted.
const MISS_EXAMPLES: usize = 3;
/// Firings shown from each end of a longer run; the middle is counted in `truncated`.
const FIRINGS_AT_EACH_END: usize = 50;
/// Firings shown from each end once the answer is over [`ANSWER_BYTES`].
const FIRINGS_AT_EACH_END_SHORT: usize = 10;
/// Packets shown from each end of a run that emitted more.
const PACKETS_AT_EACH_END: usize = 20;
/// Drop reports shown from each end.
const DROPS_AT_EACH_END: usize = 10;
/// What one answer may weigh as JSON before its packets and firings are cut further: about what
/// a `run` answer with a few cut bodies weighs.
const ANSWER_BYTES: usize = 128 * 1024;

/// Node titles by id, from the flow file as it is now; a node it no longer has shows its id.
pub type Titles = HashMap<String, String>;

fn title<'a>(titles: &'a Titles, node: &'a str) -> &'a str {
    titles.get(node).map_or(node, String::as_str)
}

fn clip(text: &str) -> (String, bool) {
    clip_to(text, PACKET_PREVIEW_BYTES)
}

fn clip_to(text: &str, bytes: usize) -> (String, bool) {
    if text.len() <= bytes {
        return (text.to_owned(), false);
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

/// The end of the JSON string starting at `start` (its opening quote): the index past its
/// closing quote, or `None` when the text is cut inside it.
fn string_end(text: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

fn skip_space(text: &[u8], mut at: usize) -> usize {
    while at < text.len() && text[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// JSON text, whole or cut short, with every string value under a key that looks like a
/// credential replaced by the mask, at any depth. A scan, not a parse, because a packet's preview
/// is the start of its JSON and seldom parses.
pub fn mask_json_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut masked = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'"' {
            at += 1;
            continue;
        }
        let Some(key_end) = string_end(bytes, at) else {
            break;
        };
        let colon = skip_space(bytes, key_end);
        if colon >= bytes.len() || bytes[colon] != b':' {
            at = key_end;
            continue;
        }
        let value = skip_space(bytes, colon + 1);
        let key = serde_json::from_str::<String>(&text[at..key_end]).unwrap_or_default();
        if value < bytes.len() && bytes[value] == b'"' && is_secret(&key) {
            let value_end = string_end(bytes, value).unwrap_or(bytes.len());
            masked.push_str(&text[copied..value]);
            masked.push_str(&json!(MASK).to_string());
            copied = value_end;
            at = value_end;
        } else {
            at = value;
        }
    }
    masked.push_str(&text[copied..]);
    masked
}

/// A JSON value with every value under a credential-looking key masked, at any depth.
fn mask_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if is_secret(key) && !inner.is_object() && !inner.is_array() {
                    *inner = json!(MASK);
                } else {
                    mask_value(inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(mask_value),
        _ => {}
    }
}

/// Whether a miss example's path ends in a credential-looking key.
fn secret_path(path: &str) -> bool {
    path.rsplit('.').next().is_some_and(is_secret)
}

/// The first and last `each` of `items`, and how many there were, when there were more.
fn ends<T>(items: Vec<T>, each: usize) -> (Vec<T>, Option<usize>) {
    let total = items.len();
    if total <= 2 * each {
        return (items, None);
    }
    let mut items = items;
    let last = items.split_off(total - each);
    items.truncate(each);
    items.extend(last);
    (items, Some(total))
}

/// One packet as an answer shows it.
struct Shown {
    id: PacketId,
    bytes: u64,
    text: String,
    cut: bool,
}

impl Shown {
    fn json(&self, limit: usize) -> Value {
        let (text, clipped) = clip_to(&self.text, limit);
        json!({ "id": self.id, "bytes": self.bytes, "preview": mask_json_text(&text), "cut": self.cut || clipped })
    }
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
    let mut skipped: Vec<Value> = Vec::new();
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
                let mut inputs = inputs.clone();
                mask_value(&mut inputs);
                answer.insert("inputs".into(), inputs);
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
            FlowEvent::Resolved { node, firing, values } => {
                if let Some(entry) = at.get(&(node.clone(), *firing)).map(|index| &mut firings[*index]) {
                    let read: Vec<Value> = values
                        .iter()
                        .map(|value| {
                            let shown = value.value.as_ref().map(|packet| {
                                if is_secret(&value.name) {
                                    json!(MASK)
                                } else {
                                    json!(mask_json_text(&clip(&packet.preview).0))
                                }
                            });
                            json!({ "name": value.name, "path": value.path, "value": shown, "miss": value.miss })
                        })
                        .collect();
                    entry.insert("resolved".into(), json!(read));
                }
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
                        list.push(json!(clip_to(text, NOTE_BYTES).0));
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
                                let secret = secret_path(path);
                                example["path"] = json!(path);
                                example["got"] = if secret { json!(MASK) } else { got.clone() };
                                example["want"] = if secret { json!(MASK) } else { want.clone() };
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
            FlowEvent::Skipped { node, because, .. } => {
                let mut entry = json!({ "node": node, "title": title(titles, node) });
                if let Some(because) = because {
                    entry["because"] = json!({ "node": because.node, "port": because.port });
                }
                skipped.push(entry);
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
    let mut truncated = Map::new();
    let firings: Vec<Value> = firings.into_iter().map(Value::Object).collect();
    let (shown_firings, firing_total) = ends(firings.clone(), FIRINGS_AT_EACH_END);
    if let Some(total) = firing_total {
        truncated.insert(
            "firings".into(),
            json!({ "shown": shown_firings.len(), "total": total }),
        );
    }
    answer.insert("firings".into(), Value::Array(shown_firings));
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
    if !skipped.is_empty() {
        let (skipped, total) = ends(skipped, DROPS_AT_EACH_END);
        if let Some(total) = total {
            truncated.insert("skipped".into(), json!({ "shown": skipped.len(), "total": total }));
        }
        answer.insert("skipped".into(), Value::Array(skipped));
    }
    if !dropped.is_empty() {
        let (dropped, total) = ends(dropped, DROPS_AT_EACH_END);
        if let Some(total) = total {
            truncated.insert("dropped".into(), json!({ "shown": dropped.len(), "total": total }));
        }
        answer.insert("dropped".into(), Value::Array(dropped));
    }
    let kept: HashMap<PacketId, &FlowPacket> = packets.iter().map(|packet| (packet.id, packet)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut shown: Vec<Shown> = Vec::new();
    for (id, bytes, preview, cut) in previews {
        if !seen.insert(id) {
            continue;
        }
        shown.push(match kept.get(&id) {
            Some(packet) => Shown {
                id,
                bytes,
                text: packet.data.clone(),
                cut: packet.cut,
            },
            None => Shown {
                id,
                bytes,
                text: preview,
                cut,
            },
        });
    }
    let (shown, packet_total) = ends(shown, PACKETS_AT_EACH_END);
    if let Some(total) = packet_total {
        truncated.insert("packets".into(), json!({ "shown": shown.len(), "total": total }));
    }
    answer.insert(
        "packets".into(),
        Value::Array(shown.iter().map(|packet| packet.json(PACKET_PREVIEW_BYTES)).collect()),
    );
    if weight(&answer) > ANSWER_BYTES {
        answer.insert(
            "packets".into(),
            Value::Array(shown.iter().map(|packet| packet.json(PACKET_PREVIEW_SHORT)).collect()),
        );
        truncated.insert("previews".into(), json!(PACKET_PREVIEW_SHORT));
    }
    if weight(&answer) > ANSWER_BYTES {
        let (firings, total) = ends(firings, FIRINGS_AT_EACH_END_SHORT);
        if let Some(total) = total {
            truncated.insert("firings".into(), json!({ "shown": firings.len(), "total": total }));
        }
        answer.insert("firings".into(), Value::Array(firings));
    }
    if !truncated.is_empty() {
        answer.insert("truncated".into(), Value::Object(truncated));
    }
    Value::Object(answer)
}

fn weight(answer: &Map<String, Value>) -> usize {
    serde_json::to_vec(answer).map_or(0, |bytes| bytes.len())
}

#[cfg(test)]
mod tests {
    use protocol::flow::{FiringStatus, FlowOutcomeWire, ItemPreview, PacketRef, ResolvedInput, StopReason};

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
                    frame: Vec::new(),
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    inputs: Vec::new(),
                },
            ),
            envelope(
                1,
                FlowEvent::Emit {
                    frame: Vec::new(),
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

    fn packet(id: u64, preview: &str) -> PacketRef {
        PacketRef {
            id,
            bytes: preview.len() as u64,
            preview: preview.to_owned(),
            body_handle: None,
        }
    }

    fn firing(node: &str, firing: u32, packet: PacketRef) -> [FlowEvent; 3] {
        [
            FlowEvent::FiringStart {
                frame: Vec::new(),
                node: node.to_owned(),
                firing,
                inputs: Vec::new(),
            },
            FlowEvent::Emit {
                frame: Vec::new(),
                node: node.to_owned(),
                firing,
                port: "success".to_owned(),
                packet,
                parents: Vec::new(),
            },
            FlowEvent::FiringEnd {
                node: node.to_owned(),
                firing,
                status: FiringStatus::Ok,
                ms: 1.0,
                error: None,
            },
        ]
    }

    #[test]
    fn given_credentials_in_inputs_and_packets_when_summarised_then_their_values_are_masked() {
        let start = FlowEvent::RunStart {
            flow: "Login".to_owned(),
            file: "postman/flows/login.flow".to_owned(),
            scenario: None,
            environment: None,
            inputs: json!({ "user": "admin", "password": "hunter2" }),
            graph_hash: String::new(),
        };
        // A preview cut inside the token's value still hides what it shows of it.
        let cut = r#"{"status":200,"body":{"data":{"token":"jwt-1"},"apiKey":"k-9"},"note":"accessTok"#;
        let mut events = vec![envelope(0, start)];
        events.extend(
            firing("l0gin001", 1, packet(1, cut))
                .into_iter()
                .zip(1..)
                .map(|(event, seq)| envelope(seq, event)),
        );
        let text = summary(&events, &[], &Titles::new()).to_string();
        for secret in ["hunter2", "jwt-1", "k-9"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(text.contains("admin"));
        assert_eq!(
            mask_json_text(r#"{"token":"abc","n":{"secret":"def"},"plain":"x","password":"cut-sh"#),
            format!(r#"{{"token":"{MASK}","n":{{"secret":"{MASK}"}},"plain":"x","password":"{MASK}""#)
        );
    }

    #[test]
    fn given_what_a_firing_read_when_summarised_then_each_value_shows_and_a_credential_is_masked() {
        let mut events = vec![envelope(
            0,
            FlowEvent::FiringStart {
                frame: Vec::new(),
                node: "pr0f1le1".to_owned(),
                firing: 1,
                inputs: Vec::new(),
            },
        )];
        events.push(envelope(
            1,
            FlowEvent::Resolved {
                node: "pr0f1le1".to_owned(),
                firing: 1,
                values: vec![
                    ResolvedInput {
                        port: "requestVariables|v1".to_owned(),
                        name: "order_no".to_owned(),
                        path: Some("body.order_no".to_owned()),
                        value: Some(packet(2, r#""ZP123""#)),
                        miss: None,
                    },
                    ResolvedInput {
                        port: "requestVariables|v2".to_owned(),
                        name: "token".to_owned(),
                        path: Some("body.token".to_owned()),
                        value: Some(packet(3, r#""jwt-1""#)),
                        miss: None,
                    },
                ],
            },
        ));
        let summary = summary(&events, &[], &Titles::new());
        let read = &summary["firings"][0]["resolved"];
        assert_eq!(read[0]["name"], "order_no");
        assert_eq!(read[0]["path"], "body.order_no");
        assert_eq!(read[0]["value"], r#""ZP123""#);
        assert_eq!(read[1]["value"], MASK);
        assert!(!summary.to_string().contains("jwt-1"));
    }

    #[test]
    fn given_a_long_run_when_summarised_then_its_ends_are_kept_and_the_cut_is_said() {
        let firings = 400;
        let big = format!(r#"{{"text":"{}"}}"#, "x".repeat(2_000));
        let events: Vec<FlowEnvelope> = (0..firings)
            .flat_map(|index| firing("t1cks001", index + 1, packet(u64::from(index) + 1, &big)))
            .zip(0..)
            .map(|(event, seq)| envelope(seq, event))
            .collect();
        let summary = summary(&events, &[], &Titles::new());
        assert!(
            summary.to_string().len() <= ANSWER_BYTES,
            "{}",
            summary.to_string().len()
        );
        assert_eq!(summary["truncated"]["firings"]["total"], firings);
        assert_eq!(summary["truncated"]["packets"]["total"], firings);
        let shown = summary["firings"].as_array().map_or(0, Vec::len);
        assert!(shown < firings as usize);
        assert_eq!(summary["firings"][0]["firing"], 1);
        assert_eq!(summary["firings"][shown - 1]["firing"], firings);
    }
}
