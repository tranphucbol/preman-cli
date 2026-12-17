//! A Kafka request's editor (record 124): the brokers and topic it talks to, a producer's message
//! or a consumer's read, its SASL login and its connection settings.
//!
//! Every edit goes through the tab's field edits like any other request's, so the YAML keeps every
//! byte the editor did not touch (record 069).

use dioxus::prelude::*;
use protocol::{EngineCall, KafkaTopic, RunArgs};
use serde_json::Value;

use crate::bridge;
use crate::controls::{
    Button, CellField, Choice, Field, IconButton, Labelled, Segment, Segmented, Select, Switch, Variant,
};
use crate::editor::{CodeEditor, EditorEvent};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::{CONSUME_LABEL, KAFKA_CLASS, PRODUCE_LABEL};
use crate::model::body::CodeLanguage;
use crate::model::command::draft_of;
use crate::model::kafka::{
    AuthKind, COMPRESSION, COMPRESSIONS, CONTENT, DEFAULT_COMPRESSION, DEFAULT_DURATION_MS, DEFAULT_MAX_RECORDS,
    DEFAULT_MECHANISM, ENCODINGS, Encoding, FILTER_KEY, FILTER_VALUE, IDLE, MAX_DURATION, MAX_RECORDS, MECHANISM,
    MECHANISMS, MESSAGE_TYPE, NAME, PARTITION, PARTITIONS, PASSWORD, PREMAN, PROTO, Part, REGISTRY_URL, SECURE,
    START_OFFSET, START_TIMESTAMP, STARTS, STRICT_SSL, SUBJECT, StartAt, USERNAME, WRITE_ENCODINGS, edit_auth_kind,
    edit_bar_topic, edit_brokers, edit_credential, edit_message, edit_never, edit_read_encoding, edit_registry,
    edit_start, edit_topic, edit_topic_added, edit_topic_removed, edit_write_encoding, message_count, number_or_text,
    offset_value, partitions_value, read_auth_kind, read_bar_topic, read_brokers, read_credential, read_flag,
    read_message, read_never, read_read_encoding, read_start, read_topics, read_write_encoding, text_or_absent,
};
use crate::model::request::{edit, is_kafka_consumer, read_text, steps};
use crate::model::tabs::{SubTab, SubTabEntry};
use crate::request_editor::{SAVE_LABEL, SAVED_LABEL, apply};
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;

pub const KAFKA_PRODUCER_SUB_TABS: [SubTabEntry; 6] = [
    SubTabEntry {
        id: SubTab::Body,
        label: "Message",
    },
    SubTabEntry {
        id: SubTab::Headers,
        label: "Headers",
    },
    SubTabEntry {
        id: SubTab::Auth,
        label: "Auth",
    },
    SubTabEntry {
        id: SubTab::Scripts,
        label: "Scripts",
    },
    SubTabEntry {
        id: SubTab::Settings,
        label: "Settings",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

pub const KAFKA_CONSUMER_SUB_TABS: [SubTabEntry; 5] = [
    SubTabEntry {
        id: SubTab::Body,
        label: "Read",
    },
    SubTabEntry {
        id: SubTab::Auth,
        label: "Auth",
    },
    SubTabEntry {
        id: SubTab::Scripts,
        label: "Scripts",
    },
    SubTabEntry {
        id: SubTab::Settings,
        label: "Settings",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

const BROKERS_PLACEHOLDER: &str = "{{kafkaBrokers}}";
const TOPIC_PLACEHOLDER: &str = "orders";
const PICK_TOPIC_LABEL: &str = "Pick a topic";
const FILTER_TOPICS_PLACEHOLDER: &str = "Filter topics";
const LISTING_TOPICS: &str = "Listing topics…";
const NO_TOPICS: &str = "The cluster has no topics.";
const NO_TOPIC_MATCHES: &str = "No topic matches.";
const STOP_LABEL: &str = "Stop";
const CANCEL_LABEL: &str = "Cancel";
const PANE: &str = "flex min-h-0 flex-1 flex-col gap-5 overflow-auto p-gutter";
const ROW: &str = "flex flex-wrap items-end gap-3";
const HEADING: &str = "text-xs font-medium text-ink";
const NOTE: &str = "text-2xs text-ink-faint";
const NARROW: &str = "w-36";
const WIDE: &str = "w-72";
const KEY_PLACEHOLDER: &str = "order-1001";
const VALUE_PLACEHOLDER: &str = "{\"orderId\": \"order-1001\"}";
const MORE_MESSAGES: &str = "messages in this file. The editor shows the first; the others are kept as written.";
const BY_KEY: &str = "key";
const BY_NUMBER: &str = "number";
const PROTO_PLACEHOLDER: &str = "../proto/orders.proto";
const MESSAGE_TYPE_PLACEHOLDER: &str = "shop.Order";
const SUBJECT_PLACEHOLDER: &str = "orders-value";
const AVRO_NOTE: &str = "Avro reads its schema from the registry set on the Settings tab.";
const NO_TOPICS_YET: &str = "No topic yet. Name one in the bar above or add one here.";
const ADD_TOPIC_LABEL: &str = "Add topic";
const REMOVE_TOPIC_LABEL: &str = "Remove topic";
const ALL_PARTITIONS: &str = "All";
const LATEST: &str = "From start position";
const TIMESTAMP_PLACEHOLDER: &str = "1767225600000";
const TIMESTAMP_NOTE: &str = "Milliseconds since 1970-01-01 UTC.";
const RUN_START_NOTE: &str = "Reads from when the run began, so replies to requests sent earlier in the run are kept.";
const NEVER_NOTE: &str = "Reads until the duration or idle time runs out, or you press Stop.";
const INHERIT_NOTE: &str = "Uses the auth of the nearest folder or collection that declares it.";
const REGISTRY_PLACEHOLDER: &str = "{{registryUrl}}";

/// The bar over a Kafka request: what it does, the brokers, the topic and Send.
#[component]
pub fn KafkaRequestBar(node_id: String, data: Value, dirty: bool) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let consumer = is_kafka_consumer(&data);
    let running = session.runs.read().running_for(&node_id).map(|run| run.run_id.clone());
    let brokers = read_brokers(&data);
    let topic = read_bar_topic(&data, consumer);
    let picking = use_signal(|| false);
    rsx! {
        div { class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2",
            "data-alert-anchor": "",
            span {
                id: "kafka-verb",
                class: "flex h-control shrink-0 items-center px-1.5 font-mono text-xs font-medium {KAFKA_CLASS}",
                if consumer { "{CONSUME_LABEL}" } else { "{PRODUCE_LABEL}" }
            }
            div { class: "w-72 shrink-0",
                Field {
                    id: "kafka-brokers",
                    value: brokers,
                    placeholder: BROKERS_PLACEHOLDER,
                    label: "Brokers",
                    mono: true,
                    on_commit: {
                        let node_id = node_id.clone();
                        let data = data.clone();
                        move |typed: String| {
                            if typed != read_brokers(&data) {
                                apply(workspace, &node_id, vec![edit_brokers(&data, &typed)]);
                            }
                        }
                    },
                }
            }
            div { class: "relative flex min-w-0 flex-1 items-center gap-1",
                div { class: "min-w-0 flex-1",
                    Field {
                        id: "kafka-topic",
                        value: topic.clone(),
                        placeholder: TOPIC_PLACEHOLDER,
                        label: "Topic",
                        mono: true,
                        on_commit: {
                            let node_id = node_id.clone();
                            let data = data.clone();
                            move |typed: String| {
                                if typed != topic {
                                    apply(workspace, &node_id, vec![edit_bar_topic(&data, consumer, &typed)]);
                                }
                            }
                        },
                    }
                }
                TopicPicker { node_id: node_id.clone(), consumer, data: data.clone(), open: picking }
            }
            if let Some(run_id) = running {
                Button {
                    id: "request-cancel",
                    variant: Variant::Danger,
                    onclick: move |_| session.cancel(&run_id),
                    {icons::cancel()}
                    if consumer { "{STOP_LABEL}" } else { "{CANCEL_LABEL}" }
                }
            } else {
                Button {
                    id: "request-send",
                    variant: Variant::Primary,
                    onclick: {
                        let node_id = node_id.clone();
                        move |_| session.send(workspace, &node_id)
                    },
                    {icons::send()}
                    "Send"
                }
            }
            IconButton {
                id: "request-save",
                label: if dirty { SAVE_LABEL } else { SAVED_LABEL },
                disabled: !dirty,
                onclick: {
                    let node_id = node_id.clone();
                    move |_| session.save(workspace, &node_id)
                },
                {glyph(icons::SAVE, ICON_SIZE, "")}
            }
        }
    }
}

/// What listing the cluster's topics came to.
#[derive(Clone, PartialEq)]
enum Listing {
    Asking,
    Listed(Vec<KafkaTopic>),
    Failed(String),
}

/// The topics the brokers list, asked of the engine with the request as the tab has it, so
/// brokers and a login typed a moment ago are the ones used.
#[component]
fn TopicPicker(node_id: String, consumer: bool, data: Value, open: Signal<bool>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut listing = use_signal(|| Listing::Asking);
    let mut filter = use_signal(String::new);
    let mut serial = use_signal(|| 0_u32);
    let ask = {
        let node_id = node_id.clone();
        move || {
            let mut args = RunArgs::new(node_id.clone());
            args.environment = session.environment.peek().clone();
            args.draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
            let asking = serial.peek().wrapping_add(1);
            serial.set(asking);
            listing.set(Listing::Asking);
            spawn(async move {
                let answer = bridge::engine::<Vec<KafkaTopic>>(EngineCall::KafkaTopics { args }).await;
                if *serial.peek() == asking {
                    listing.set(match answer {
                        Ok(topics) => Listing::Listed(topics),
                        Err(error) => Listing::Failed(error.message),
                    });
                }
            });
        }
    };
    let shown = open();
    let typed = filter().to_lowercase();
    rsx! {
        IconButton {
            id: "kafka-topics",
            label: PICK_TOPIC_LABEL,
            active: shown,
            onclick: {
                let mut ask = ask.clone();
                move |_| {
                    if !*open.peek() {
                        filter.set(String::new());
                        ask();
                    }
                    open.toggle();
                }
            },
            {glyph(icons::CARET_DOWN, ICON_SIZE, "")}
        }
        if shown {
            div { class: "fixed inset-0 z-menu", onclick: move |_| open.set(false) }
            div {
                id: "kafka-topic-list",
                role: "listbox",
                "aria-label": PICK_TOPIC_LABEL,
                class: "surface-enter absolute top-full right-0 z-menu mt-1 flex max-h-80 w-80 flex-col rounded-popover border border-line-strong bg-panel p-1 shadow-popover",
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        open.set(false);
                    }
                },
                input {
                    id: "kafka-topic-filter",
                    class: "mb-1 h-control w-full shrink-0 rounded-sm border border-line-strong bg-control px-2 font-mono text-xs text-ink focus:outline-none",
                    placeholder: FILTER_TOPICS_PLACEHOLDER,
                    "aria-label": FILTER_TOPICS_PLACEHOLDER,
                    autofocus: true,
                    value: "{filter}",
                    oninput: move |event| filter.set(event.value()),
                }
                match listing() {
                    Listing::Asking => rsx! { p { class: "px-2 py-1.5 {NOTE}", "{LISTING_TOPICS}" } },
                    Listing::Failed(message) => rsx! {
                        p { id: "kafka-topics-failed", class: "px-2 py-1.5 text-2xs text-danger", "{message}" }
                    },
                    Listing::Listed(topics) if topics.is_empty() => rsx! { p { class: "px-2 py-1.5 {NOTE}", "{NO_TOPICS}" } },
                    Listing::Listed(topics) => {
                        let matching: Vec<KafkaTopic> = topics
                            .into_iter()
                            .filter(|topic| topic.name.to_lowercase().contains(&typed))
                            .collect();
                        rsx! {
                            if matching.is_empty() {
                                p { class: "px-2 py-1.5 {NOTE}", "{NO_TOPIC_MATCHES}" }
                            }
                            div { class: "min-h-0 overflow-y-auto",
                                for topic in matching {
                                    button {
                                        key: "{topic.name}",
                                        r#type: "button",
                                        role: "option",
                                        "data-topic": "{topic.name}",
                                        class: "flex h-row w-full items-center gap-3 rounded-sm px-2 text-left hover:bg-hover",
                                        onclick: {
                                            let node_id = node_id.clone();
                                            let data = data.clone();
                                            let name = topic.name.clone();
                                            move |_| {
                                                apply(workspace, &node_id, vec![edit_bar_topic(&data, consumer, &name)]);
                                                open.set(false);
                                            }
                                        },
                                        span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink", "{topic.name}" }
                                        span { class: "shrink-0 text-2xs text-ink-faint tabular-nums",
                                            "{partition_count(topic.partitions)}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn partition_count(partitions: i32) -> String {
    match partitions {
        1 => "1 partition".to_owned(),
        count => format!("{count} partitions"),
    }
}

fn encoding_choices(list: &[Encoding]) -> Vec<Choice> {
    list.iter()
        .map(|encoding| Choice::new(encoding.value(), encoding.label()))
        .collect()
}

/// A text field that writes one key of the request, or takes it away when emptied.
#[component]
fn KeyField(
    node_id: String,
    id: &'static str,
    label: &'static str,
    value: String,
    #[props(default)] placeholder: String,
    #[props(default)] mono: bool,
    /// What the typed text becomes.
    typed: Typed,
    path: Vec<protocol::PathStep>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let current = value.clone();
    rsx! {
        Labelled { label, id,
            Field {
                id,
                value,
                placeholder,
                label,
                mono,
                on_commit: move |text: String| {
                    if text != current {
                        apply(workspace, &node_id, vec![edit(path.clone(), typed.value(&text))]);
                    }
                },
            }
        }
    }
}

/// What a typed field becomes in the file; nothing typed takes the key away.
#[derive(Clone, Copy, PartialEq)]
enum Typed {
    Text,
    Number,
    Partitions,
    Offset,
}

impl Typed {
    fn value(self, typed: &str) -> Option<Value> {
        match self {
            Self::Text => text_or_absent(typed),
            Self::Number => number_or_text(typed),
            Self::Partitions => partitions_value(typed),
            Self::Offset => offset_value(typed),
        }
    }
}

fn message_path(rest: &[&str]) -> Vec<protocol::PathStep> {
    edit_message(rest, None).path
}

/// A producer's message: its key, the partition, the value and how each is written.
#[component]
pub fn KafkaMessagePane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let key = read_message(&data, &[Part::Key.name(), CONTENT]);
    let key_encoding = read_write_encoding(&data, Part::Key);
    let value_encoding = read_write_encoding(&data, Part::Value);
    let partition = read_message(&data, &[PARTITION]);
    let by_number = !partition.is_empty();
    let value = read_message(&data, &[Part::Value.name(), CONTENT]);
    let count = message_count(&data);
    let language = match value_encoding {
        Encoding::Json | Encoding::Protobuf | Encoding::Avro => CodeLanguage::JsonTemplate,
        _ => CodeLanguage::Text,
    };
    let current_value = value.clone();
    rsx! {
        div { id: "kafka-message", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex shrink-0 flex-col gap-4 border-b border-line p-gutter",
                if count > 1 {
                    p { id: "kafka-more-messages", class: NOTE, "{count} {MORE_MESSAGES}" }
                }
                div { class: ROW,
                    div { class: "min-w-0 flex-1",
                        KeyField {
                            node_id: node_id.clone(),
                            id: "kafka-key",
                            label: "Key",
                            value: key,
                            placeholder: KEY_PLACEHOLDER,
                            mono: true,
                            typed: Typed::Text,
                            path: message_path(&[Part::Key.name(), CONTENT]),
                        }
                    }
                    Labelled { label: "Key as", id: "kafka-key-encoding",
                        Select {
                            id: "kafka-key-encoding",
                            label: "Key as",
                            value: key_encoding.value(),
                            choices: encoding_choices(&WRITE_ENCODINGS),
                            on_change: {
                                let node_id = node_id.clone();
                                let data = data.clone();
                                move |next: String| {
                                    if let Some(next) = Encoding::parse(&next) {
                                        apply(workspace, &node_id, edit_write_encoding(&data, Part::Key, next));
                                    }
                                }
                            },
                        }
                    }
                    Labelled { label: "Partition", id: "kafka-partition-mode",
                        div { id: "kafka-partition-mode",
                            Segmented {
                                name: "kafka-partition-mode",
                                label: "Partition",
                                selected: if by_number { BY_NUMBER } else { BY_KEY },
                                segments: vec![
                                    Segment { id: "kafka-partition-by-key".to_owned(), value: BY_KEY.to_owned(), label: "By key".to_owned() },
                                    Segment { id: "kafka-partition-by-number".to_owned(), value: BY_NUMBER.to_owned(), label: "Number".to_owned() },
                                ],
                                on_pick: {
                                    let node_id = node_id.clone();
                                    move |picked: String| {
                                        let next = (picked == BY_NUMBER).then(|| Value::Number(0.into()));
                                        if next.is_some() != by_number {
                                            apply(workspace, &node_id, vec![edit_message(&[PARTITION], next)]);
                                        }
                                    }
                                },
                            }
                        }
                    }
                    if by_number {
                        div { class: "w-24",
                            KeyField {
                                node_id: node_id.clone(),
                                id: "kafka-partition",
                                label: "Number",
                                value: partition,
                                mono: true,
                                typed: Typed::Number,
                                path: message_path(&[PARTITION]),
                            }
                        }
                    }
                }
                CodecFields { node_id: node_id.clone(), data: data.clone(), part: Part::Key, encoding: key_encoding, producer: true }
                div { class: ROW,
                    Labelled { label: "Value as", id: "kafka-value-encoding",
                        Select {
                            id: "kafka-value-encoding",
                            label: "Value as",
                            value: value_encoding.value(),
                            choices: encoding_choices(&WRITE_ENCODINGS),
                            on_change: {
                                let node_id = node_id.clone();
                                let data = data.clone();
                                move |next: String| {
                                    if let Some(next) = Encoding::parse(&next) {
                                        apply(workspace, &node_id, edit_write_encoding(&data, Part::Value, next));
                                    }
                                }
                            },
                        }
                    }
                }
                CodecFields { node_id: node_id.clone(), data: data.clone(), part: Part::Value, encoding: value_encoding, producer: true }
            }
            div { id: "kafka-value", class: "flex min-h-0 flex-1 flex-col",
                for language in std::iter::once(language) {
                    CodeEditor {
                        key: "{language:?}",
                        doc: value.clone(),
                        variant,
                        language,
                        placeholder: VALUE_PLACEHOLDER,
                        on_event: {
                            let node_id = node_id.clone();
                            let current = current_value.clone();
                            move |event: EditorEvent| {
                                if let EditorEvent::Commit { doc } = event
                                    && doc != current
                                {
                                    apply(
                                        workspace,
                                        &node_id,
                                        vec![edit_message(&[Part::Value.name(), CONTENT], Some(Value::String(doc)))],
                                    );
                                }
                            }
                        },
                    }
                }
            }
        }
    }
}

/// The schema fields a Protobuf or Avro key or value needs: on a producer under its message, on
/// a consumer at the request's own `preman`.
#[component]
fn CodecFields(node_id: String, data: Value, part: Part, encoding: Encoding, producer: bool) -> Element {
    let at = |rest: &[&str]| -> Vec<protocol::PathStep> {
        let mut path = vec![PREMAN, part.name()];
        path.extend_from_slice(rest);
        if producer { message_path(&path) } else { steps(&path) }
    };
    let read = |rest: &[&str]| -> String {
        let mut path = vec![PREMAN, part.name()];
        path.extend_from_slice(rest);
        if producer {
            read_message(&data, &path)
        } else {
            read_text(&data, &path)
        }
    };
    let ids = match part {
        Part::Key => ("kafka-key-proto", "kafka-key-message", "kafka-key-subject"),
        Part::Value => ("kafka-value-proto", "kafka-value-message", "kafka-value-subject"),
    };
    match encoding {
        Encoding::Protobuf => rsx! {
            div { class: ROW,
                div { class: WIDE,
                    KeyField {
                        node_id: node_id.clone(),
                        id: ids.0,
                        label: "Proto file",
                        value: read(&[PROTO]),
                        placeholder: PROTO_PLACEHOLDER,
                        mono: true,
                        typed: Typed::Text,
                        path: at(&[PROTO]),
                    }
                }
                div { class: WIDE,
                    KeyField {
                        node_id,
                        id: ids.1,
                        label: "Message type",
                        value: read(&[MESSAGE_TYPE]),
                        placeholder: MESSAGE_TYPE_PLACEHOLDER,
                        mono: true,
                        typed: Typed::Text,
                        path: at(&[MESSAGE_TYPE]),
                    }
                }
            }
        },
        Encoding::Avro => rsx! {
            div { class: ROW,
                if producer {
                    div { class: WIDE,
                        KeyField {
                            node_id,
                            id: ids.2,
                            label: "Subject",
                            value: read(&[SUBJECT]),
                            placeholder: SUBJECT_PLACEHOLDER,
                            mono: true,
                            typed: Typed::Text,
                            path: at(&[SUBJECT]),
                        }
                    }
                }
                p { class: "pb-1.5 {NOTE}", "{AVRO_NOTE}" }
            }
        },
        _ => rsx! {},
    }
}

/// A consumer's read: the topics, where it starts, what it keeps and when it stops.
#[component]
pub fn KafkaReadPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let topics = read_topics(&data);
    let start = read_start(&data);
    let never = read_never(&data);
    let key_encoding = read_read_encoding(&data, Part::Key);
    let value_encoding = read_read_encoding(&data, Part::Value);
    rsx! {
        div { id: "kafka-read", class: PANE,
            section { class: "flex flex-col gap-2",
                div { class: "flex items-center gap-2",
                    h3 { class: HEADING, "Topics" }
                    div { class: "ml-auto",
                        Button {
                            id: "kafka-add-topic",
                            variant: Variant::Quiet,
                            onclick: {
                                let node_id = node_id.clone();
                                let data = data.clone();
                                move |_| apply(workspace, &node_id, vec![edit_topic_added(&data)])
                            },
                            {glyph(icons::ADD, ICON_SIZE, "")}
                            "{ADD_TOPIC_LABEL}"
                        }
                    }
                }
                if topics.is_empty() {
                    p { class: NOTE, "{NO_TOPICS_YET}" }
                } else {
                    table { id: "kafka-topics-table", class: "w-full border-collapse text-xs",
                        thead {
                            tr { class: "border-b border-line text-left text-2xs text-ink-dim",
                                th { class: "py-1 pr-2 font-normal", "Name" }
                                th { class: "w-40 py-1 pr-2 font-normal", "Partitions" }
                                th { class: "w-44 py-1 pr-2 font-normal", "Start offset" }
                                th { class: "w-8" }
                            }
                        }
                        tbody {
                            for (index , row) in topics.into_iter().enumerate() {
                                tr { key: "{index}", class: "border-b border-line", "data-topic-row": "{index}",
                                    td { class: "pr-2",
                                        TopicCell { node_id: node_id.clone(), index, key_name: NAME, value: row.name, label: "Topic name", placeholder: TOPIC_PLACEHOLDER, typed: Typed::Text }
                                    }
                                    td { class: "pr-2",
                                        TopicCell { node_id: node_id.clone(), index, key_name: PARTITIONS, value: row.partitions, label: "Partitions", placeholder: ALL_PARTITIONS, typed: Typed::Partitions }
                                    }
                                    td { class: "pr-2",
                                        TopicCell { node_id: node_id.clone(), index, key_name: START_OFFSET, value: row.start_offset, label: "Start offset", placeholder: LATEST, typed: Typed::Offset }
                                    }
                                    td {
                                        IconButton {
                                            label: REMOVE_TOPIC_LABEL,
                                            onclick: {
                                                let node_id = node_id.clone();
                                                move |_| apply(workspace, &node_id, vec![edit_topic_removed(index)])
                                            },
                                            {glyph(icons::CLOSE, ICON_SIZE, "")}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section { class: "flex flex-col gap-2",
                h3 { class: HEADING, "Start at" }
                div { class: ROW,
                    Segmented {
                        name: "kafka-start",
                        label: "Start at",
                        selected: start.value(),
                        segments: STARTS
                            .iter()
                            .map(|each| Segment {
                                id: format!("kafka-start-{}", each.value()),
                                value: each.value().to_owned(),
                                label: each.label().to_owned(),
                            })
                            .collect::<Vec<_>>(),
                        on_pick: {
                            let node_id = node_id.clone();
                            let data = data.clone();
                            move |picked: String| {
                                if let Some(next) = STARTS.into_iter().find(|each| each.value() == picked)
                                    && next != start
                                {
                                    apply(workspace, &node_id, edit_start(&data, next));
                                }
                            }
                        },
                    }
                    if start == StartAt::Timestamp {
                        div { class: "w-48",
                            KeyField {
                                node_id: node_id.clone(),
                                id: "kafka-start-time",
                                label: "Time",
                                value: read_text(&data, START_TIMESTAMP),
                                placeholder: TIMESTAMP_PLACEHOLDER,
                                mono: true,
                                typed: Typed::Number,
                                path: steps(START_TIMESTAMP),
                            }
                        }
                    }
                }
                if start == StartAt::Timestamp {
                    p { class: NOTE, "{TIMESTAMP_NOTE}" }
                }
                if start == StartAt::RunStart {
                    p { class: NOTE, "{RUN_START_NOTE}" }
                }
            }
            section { class: "flex flex-col gap-2",
                h3 { class: HEADING, "Keep" }
                div { class: ROW,
                    div { class: WIDE,
                        KeyField {
                            node_id: node_id.clone(),
                            id: "kafka-filter-key",
                            label: "Key is",
                            value: read_text(&data, FILTER_KEY),
                            placeholder: KEY_PLACEHOLDER,
                            mono: true,
                            typed: Typed::Text,
                            path: steps(FILTER_KEY),
                        }
                    }
                    div { class: WIDE,
                        KeyField {
                            node_id: node_id.clone(),
                            id: "kafka-filter-value",
                            label: "Value contains",
                            value: read_text(&data, FILTER_VALUE),
                            mono: true,
                            typed: Typed::Text,
                            path: steps(FILTER_VALUE),
                        }
                    }
                }
            }
            section { class: "flex flex-col gap-2",
                h3 { class: HEADING, "Stop after" }
                Switch {
                    id: "kafka-never",
                    title: "No record limit",
                    detail: NEVER_NOTE,
                    checked: never,
                    on_change: {
                        let node_id = node_id.clone();
                        let data = data.clone();
                        move |checked: bool| apply(workspace, &node_id, edit_never(&data, checked))
                    },
                }
                div { class: ROW,
                    if !never {
                        div { class: NARROW,
                            KeyField {
                                node_id: node_id.clone(),
                                id: "kafka-max-records",
                                label: "Records",
                                value: read_text(&data, MAX_RECORDS),
                                placeholder: DEFAULT_MAX_RECORDS.to_string(),
                                mono: true,
                                typed: Typed::Number,
                                path: steps(MAX_RECORDS),
                            }
                        }
                    }
                    div { class: NARROW,
                        KeyField {
                            node_id: node_id.clone(),
                            id: "kafka-max-duration",
                            label: "Duration, ms",
                            value: read_text(&data, MAX_DURATION),
                            // Without a record limit the engine falls back to the request timeout,
                            // not the 30 seconds a counted read waits.
                            placeholder: if never { String::new() } else { DEFAULT_DURATION_MS.to_string() },
                            mono: true,
                            typed: Typed::Number,
                            path: steps(MAX_DURATION),
                        }
                    }
                    div { class: NARROW,
                        KeyField {
                            node_id: node_id.clone(),
                            id: "kafka-idle",
                            label: "Idle, ms",
                            value: read_text(&data, IDLE),
                            mono: true,
                            typed: Typed::Number,
                            path: steps(IDLE),
                        }
                    }
                }
            }
            section { class: "flex flex-col gap-2",
                h3 { class: HEADING, "Decode" }
                div { class: ROW,
                    Labelled { label: "Key as", id: "kafka-key-decoding",
                        Select {
                            id: "kafka-key-decoding",
                            label: "Key as",
                            value: key_encoding.value(),
                            choices: encoding_choices(&ENCODINGS),
                            on_change: {
                                let node_id = node_id.clone();
                                let data = data.clone();
                                move |next: String| {
                                    if let Some(next) = Encoding::parse(&next) {
                                        apply(workspace, &node_id, edit_read_encoding(&data, Part::Key, next));
                                    }
                                }
                            },
                        }
                    }
                    Labelled { label: "Value as", id: "kafka-value-decoding",
                        Select {
                            id: "kafka-value-decoding",
                            label: "Value as",
                            value: value_encoding.value(),
                            choices: encoding_choices(&ENCODINGS),
                            on_change: {
                                let node_id = node_id.clone();
                                let data = data.clone();
                                move |next: String| {
                                    if let Some(next) = Encoding::parse(&next) {
                                        apply(workspace, &node_id, edit_read_encoding(&data, Part::Value, next));
                                    }
                                }
                            },
                        }
                    }
                }
                CodecFields { node_id: node_id.clone(), data: data.clone(), part: Part::Key, encoding: key_encoding, producer: false }
                CodecFields { node_id: node_id.clone(), data: data.clone(), part: Part::Value, encoding: value_encoding, producer: false }
            }
        }
    }
}

#[component]
fn TopicCell(
    node_id: String,
    index: usize,
    key_name: &'static str,
    value: String,
    label: &'static str,
    placeholder: &'static str,
    typed: Typed,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let current = value.clone();
    rsx! {
        CellField {
            value,
            label,
            placeholder,
            on_commit: move |text: String| {
                if text != current {
                    apply(workspace, &node_id, vec![edit_topic(index, key_name, typed.value(&text))]);
                }
            },
        }
    }
}

/// The SASL login a Kafka request connects with.
#[component]
pub fn KafkaAuthPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let kind = read_auth_kind(&data);
    let mechanism = match read_credential(&data, MECHANISM) {
        empty if empty.is_empty() => DEFAULT_MECHANISM.to_owned(),
        named => named,
    };
    let segments = [
        (AuthKind::Inherit, "inherit", "Inherit"),
        (AuthKind::None, "none", "None"),
        (AuthKind::Sasl, "sasl", "SASL"),
    ];
    let selected = segments
        .iter()
        .find(|(each, ..)| *each == kind)
        .map_or("inherit", |(_, value, _)| value);
    rsx! {
        div { id: "kafka-auth", class: PANE,
            Segmented {
                name: "kafka-auth",
                label: "Auth",
                selected,
                segments: segments
                    .iter()
                    .map(|(_, value, label)| Segment {
                        id: format!("kafka-auth-{value}"),
                        value: (*value).to_owned(),
                        label: (*label).to_owned(),
                    })
                    .collect::<Vec<_>>(),
                on_pick: {
                    let node_id = node_id.clone();
                    move |picked: String| {
                        if let Some((next, ..)) = segments.iter().find(|(_, value, _)| *value == picked)
                            && *next != kind
                        {
                            apply(workspace, &node_id, vec![edit_auth_kind(*next)]);
                        }
                    }
                },
            }
            match kind {
                AuthKind::Inherit => rsx! { p { class: NOTE, "{INHERIT_NOTE}" } },
                AuthKind::None => rsx! {},
                AuthKind::Sasl => rsx! {
                    div { class: "flex flex-col gap-3",
                        Labelled { label: "Mechanism", id: "kafka-mechanism",
                            Select {
                                id: "kafka-mechanism",
                                label: "Mechanism",
                                value: mechanism.clone(),
                                choices: MECHANISMS.iter().map(|(value, label)| Choice::new(*value, *label)).collect::<Vec<_>>(),
                                on_change: {
                                    let node_id = node_id.clone();
                                    let data = data.clone();
                                    move |next: String| {
                                        if next != mechanism {
                                            apply(workspace, &node_id, vec![edit_credential(&data, MECHANISM, &next)]);
                                        }
                                    }
                                },
                            }
                        }
                        CredentialField { node_id: node_id.clone(), data: data.clone(), name: USERNAME, label: "Username", id: "kafka-username" }
                        CredentialField { node_id: node_id.clone(), data: data.clone(), name: PASSWORD, label: "Password", id: "kafka-password" }
                    }
                },
            }
        }
    }
}

#[component]
fn CredentialField(node_id: String, data: Value, name: &'static str, label: &'static str, id: &'static str) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let value = read_credential(&data, name);
    let current = value.clone();
    rsx! {
        Labelled { label, id,
            div { class: WIDE,
                Field {
                    id,
                    value,
                    label,
                    mono: true,
                    on_commit: move |typed: String| {
                        if typed != current {
                            apply(workspace, &node_id, vec![edit_credential(&data, name, &typed)]);
                        }
                    },
                }
            }
        }
    }
}

/// The connection settings under the Settings tab's name and description.
#[component]
pub fn KafkaSettings(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let consumer = is_kafka_consumer(&data);
    let secure = read_flag(&data, SECURE, false);
    let strict = read_flag(&data, STRICT_SSL, true);
    let compression = match read_text(&data, COMPRESSION) {
        empty if empty.is_empty() => DEFAULT_COMPRESSION.to_owned(),
        named => named,
    };
    let registry = read_text(&data, REGISTRY_URL);
    let current_registry = registry.clone();
    rsx! {
        div { id: "kafka-settings", class: "flex flex-col gap-3",
            h3 { class: HEADING, "Connection" }
            Switch {
                id: "kafka-secure",
                title: "TLS",
                checked: secure,
                on_change: {
                    let node_id = node_id.clone();
                    move |checked: bool| apply(workspace, &node_id, vec![edit(steps(SECURE), Some(Value::Bool(checked)))])
                },
            }
            Switch {
                id: "kafka-strict-ssl",
                title: "Verify the broker's certificate",
                checked: strict,
                disabled: !secure,
                on_change: {
                    let node_id = node_id.clone();
                    move |checked: bool| apply(workspace, &node_id, vec![edit(steps(STRICT_SSL), Some(Value::Bool(checked)))])
                },
            }
            if !consumer {
                Labelled { label: "Compression", id: "kafka-compression",
                    Select {
                        id: "kafka-compression",
                        label: "Compression",
                        value: compression.clone(),
                        choices: COMPRESSIONS.iter().map(|each| Choice::new(*each, *each)).collect::<Vec<_>>(),
                        on_change: {
                            let node_id = node_id.clone();
                            move |next: String| {
                                if next != compression {
                                    apply(workspace, &node_id, vec![edit(steps(COMPRESSION), Some(Value::String(next)))]);
                                }
                            }
                        },
                    }
                }
            }
            Labelled { label: "Schema registry", id: "kafka-registry",
                div { class: WIDE,
                    Field {
                        id: "kafka-registry",
                        value: registry,
                        placeholder: REGISTRY_PLACEHOLDER,
                        label: "Schema registry",
                        mono: true,
                        on_commit: move |typed: String| {
                            if typed != current_registry {
                                apply(workspace, &node_id, edit_registry(&typed));
                            }
                        },
                    }
                }
            }
        }
    }
}
