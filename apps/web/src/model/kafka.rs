//! A Kafka request as its editor reads and writes it (record 124), and a read as the window holds
//! it while the engine streams it in.
//!
//! The editor shows a producer's first message: Postman's own editor sends one, and a file that
//! lists more keeps them, written back untouched.

use protocol::{FieldEdit, KafkaMessageRow, KafkaPartitionCount, PathStep};
use serde_json::{Map, Value};

use crate::model::request::{declares, edit, read_text, steps, text, value_at};

pub const URL: &str = "url";
pub const MESSAGES: &str = "messages";
pub const TOPICS: &str = "topics";
pub const TOPIC: &str = "topic";
pub const NAME: &str = "name";
pub const PARTITION: &str = "partition";
pub const PARTITIONS: &str = "partitions";
pub const START_OFFSET: &str = "startOffset";
pub const CONTENT: &str = "content";
pub const CONTENT_TYPE: &str = "contentType";
pub const HEADERS: &str = "headers";
pub const PREMAN: &str = "preman";
pub const FORMAT: &str = "format";
pub const PROTO: &str = "proto";
pub const MESSAGE_TYPE: &str = "message";
pub const SUBJECT: &str = "subject";
pub const START_POSITION: &[&str] = &["startPosition", "type"];
pub const START_TIMESTAMP: &[&str] = &["startPosition", "timestamp"];
pub const RUN_START_PATH: &[&str] = &["preman", "startPosition"];
pub const FILTER_KEY: &[&str] = &["preman", "filter", "key"];
pub const FILTER_VALUE: &[&str] = &["preman", "filter", "valueContains"];
pub const MAX_RECORDS: &[&str] = &["stopAfter", "maxRecords"];
pub const MAX_DURATION: &[&str] = &["stopAfter", "maxDurationMs"];
pub const IDLE: &[&str] = &["stopAfter", "idleMs"];
pub const NEVER_PATH: &[&str] = &["preman", "stopAfter"];
pub const AUTH_TYPE: &[&str] = &["auth", "type"];
pub const AUTH: &str = "auth";
pub const CREDENTIALS: &[&str] = &["auth", "credentials"];
pub const SECURE: &[&str] = &["settings", "secureConnection"];
pub const STRICT_SSL: &[&str] = &["settings", "strictSSL"];
const COMPRESSION_KEY: &str = "compression";
pub const COMPRESSION: &[&str] = &["settings", COMPRESSION_KEY];
pub const REGISTRY_URL: &[&str] = &["schema", "url"];
pub const REGISTRY_SOURCE: &[&str] = &["schema", "source"];

pub const RUN_START: &str = "run-start";
pub const NEVER: &str = "never";
pub const SASL: &str = "sasl";
pub const NO_AUTH: &str = "noauth";
pub const URL_SOURCE: &str = "url";
pub const MECHANISM: &str = "mechanism";
pub const USERNAME: &str = "username";
pub const PASSWORD: &str = "password";
/// What the runner assumes for a field the file leaves out.
pub const DEFAULT_MAX_RECORDS: u64 = 1_000;
pub const DEFAULT_DURATION_MS: u64 = 30_000;
pub const DEFAULT_MECHANISM: &str = "plain";
pub const DEFAULT_COMPRESSION: &str = "none";
pub const MECHANISMS: [(&str, &str); 3] = [
    ("plain", "PLAIN"),
    ("scram-sha-256", "SCRAM-SHA-256"),
    ("scram-sha-512", "SCRAM-SHA-512"),
];
pub const COMPRESSIONS: [&str; 5] = ["none", "gzip", "snappy", "lz4", "zstd"];

/// The editor's one message: the first in the file.
const FIRST: usize = 0;
const BROKER_SEPARATORS: [char; 2] = [',', ' '];
const BROKER_JOIN: &str = ", ";
const LIST_JOIN: &str = ", ";

fn message_steps(rest: &[&str]) -> Vec<PathStep> {
    let mut path = vec![PathStep::from(MESSAGES), PathStep::Index(FIRST)];
    path.extend(steps(rest));
    path
}

/// Where the editor's message lives, for a pane that edits a list inside it.
pub fn message_base() -> Vec<PathStep> {
    message_steps(&[])
}

pub fn message_count(data: &Value) -> usize {
    data.get(MESSAGES).and_then(Value::as_array).map_or(0, Vec::len)
}

pub fn read_message(data: &Value, rest: &[&str]) -> String {
    text(value_at(data, &message_steps(rest)))
}

pub fn edit_message(rest: &[&str], value: Option<Value>) -> FieldEdit {
    edit(message_steps(rest), value)
}

/// The brokers as one line, whichever shape the file gave them.
pub fn read_brokers(data: &Value) -> String {
    match data.get(URL) {
        Some(Value::Array(list)) => list
            .iter()
            .map(|entry| text(Some(entry)))
            .filter(|entry| !entry.is_empty())
            .collect::<Vec<_>>()
            .join(BROKER_JOIN),
        other => text(other),
    }
}

/// Typed brokers back into the file. A file that names one broker as a string keeps that shape
/// while it still names one.
pub fn edit_brokers(data: &Value, typed: &str) -> FieldEdit {
    let brokers: Vec<Value> = typed
        .split(BROKER_SEPARATORS)
        .map(str::trim)
        .filter(|broker| !broker.is_empty())
        .map(|broker| Value::String(broker.to_owned()))
        .collect();
    let value = match (data.get(URL), brokers.as_slice()) {
        (Some(Value::String(_)), [one]) => one.clone(),
        _ => Value::Array(brokers),
    };
    edit(steps(&[URL]), Some(value))
}

/// The topic the request bar shows: a producer's message topic, a consumer's first topic.
pub fn read_bar_topic(data: &Value, consumer: bool) -> String {
    if consumer {
        read_topics(data)
            .into_iter()
            .next()
            .map(|row| row.name)
            .unwrap_or_default()
    } else {
        read_message(data, &[TOPIC])
    }
}

pub fn edit_bar_topic(data: &Value, consumer: bool, name: &str) -> FieldEdit {
    if !consumer {
        return edit_message(&[TOPIC], Some(Value::String(name.to_owned())));
    }
    if read_topics(data).is_empty() {
        let mut entry = Map::new();
        entry.insert(NAME.to_owned(), Value::String(name.to_owned()));
        return edit(steps(&[TOPICS]), Some(Value::Array(vec![Value::Object(entry)])));
    }
    edit(
        vec![TOPICS.into(), PathStep::Index(FIRST), NAME.into()],
        Some(Value::String(name.to_owned())),
    )
}

/// The key or the value of a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Key,
    Value,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Value => "value",
        }
    }
}

/// How a key or a value is written or read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// A consumer's absent `preman.<part>`: the engine tries JSON, then text, then hex.
    Auto,
    Json,
    Text,
    Hex,
    Base64,
    Protobuf,
    Avro,
}

impl Encoding {
    pub fn value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Json => "json",
            Self::Text => "text",
            Self::Hex => "hex",
            Self::Base64 => "base64",
            Self::Protobuf => "protobuf",
            Self::Avro => "avro",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Detect",
            Self::Json => "JSON",
            Self::Text => "Text",
            Self::Hex => "Hex",
            Self::Base64 => "Base64",
            Self::Protobuf => "Protobuf",
            Self::Avro => "Avro",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        ENCODINGS.into_iter().find(|encoding| encoding.value() == raw)
    }

    /// Encoded by preman from JSON content, rather than written as the content says.
    pub fn is_schema(self) -> bool {
        matches!(self, Self::Protobuf | Self::Avro)
    }
}

pub const ENCODINGS: [Encoding; 7] = [
    Encoding::Auto,
    Encoding::Json,
    Encoding::Text,
    Encoding::Hex,
    Encoding::Base64,
    Encoding::Protobuf,
    Encoding::Avro,
];
/// What a producer can write: everything but detection.
pub const WRITE_ENCODINGS: [Encoding; 6] = [
    Encoding::Json,
    Encoding::Text,
    Encoding::Hex,
    Encoding::Base64,
    Encoding::Protobuf,
    Encoding::Avro,
];

/// A producer's encoding: `preman.<part>.format` when set, else the part's `contentType`, else
/// text as the runner assumes.
pub fn read_write_encoding(data: &Value, part: Part) -> Encoding {
    let format = read_message(data, &[PREMAN, part.name(), FORMAT]);
    if let Some(encoding) = Encoding::parse(&format).filter(|encoding| encoding.is_schema()) {
        return encoding;
    }
    Encoding::parse(&read_message(data, &[part.name(), CONTENT_TYPE]))
        .filter(|encoding| !encoding.is_schema() && *encoding != Encoding::Auto)
        .unwrap_or(Encoding::Text)
}

/// A schema encoding sits beside the content type, which stays JSON because that is what the
/// content is; a plain one takes the schema codec away.
pub fn edit_write_encoding(data: &Value, part: Part, next: Encoding) -> Vec<FieldEdit> {
    let codec = [PREMAN, part.name()];
    if next.is_schema() {
        return vec![
            edit_message(
                &[PREMAN, part.name(), FORMAT],
                Some(Value::String(next.value().to_owned())),
            ),
            edit_message(
                &[part.name(), CONTENT_TYPE],
                Some(Value::String(Encoding::Json.value().to_owned())),
            ),
        ];
    }
    let mut edits = Vec::new();
    if value_at(data, &message_steps(&codec)).is_some() {
        edits.push(edit_message(&codec, None));
    }
    edits.push(edit_message(
        &[part.name(), CONTENT_TYPE],
        Some(Value::String(next.value().to_owned())),
    ));
    edits
}

/// A consumer's decoding, `preman.<part>.format`, detection when absent.
pub fn read_read_encoding(data: &Value, part: Part) -> Encoding {
    Encoding::parse(&read_text(data, &[PREMAN, part.name(), FORMAT])).unwrap_or(Encoding::Auto)
}

pub fn edit_read_encoding(data: &Value, part: Part, next: Encoding) -> Vec<FieldEdit> {
    if next == Encoding::Auto {
        return if declares(data, &[PREMAN, part.name()]) {
            vec![edit(steps(&[PREMAN, part.name()]), None)]
        } else {
            Vec::new()
        };
    }
    vec![edit(
        steps(&[PREMAN, part.name(), FORMAT]),
        Some(Value::String(next.value().to_owned())),
    )]
}

/// A whole number typed into a field: empty takes the key away, anything else that is not a
/// whole number is kept as typed so the runner names what is wrong with it.
pub fn number_or_text(typed: &str) -> Option<Value> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    Some(typed.parse::<i64>().map_or_else(
        |_| Value::String(typed.to_owned()),
        |number| Value::Number(number.into()),
    ))
}

/// Empty takes the key away; Postman leaves a cleared filter out rather than empty.
pub fn text_or_absent(typed: &str) -> Option<Value> {
    (!typed.is_empty()).then(|| Value::String(typed.to_owned()))
}

/// One topic a consumer reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopicRow {
    pub name: String,
    /// The partitions as typed, `0, 1`; empty reads every partition.
    pub partitions: String,
    pub start_offset: String,
}

pub fn read_topics(data: &Value) -> Vec<TopicRow> {
    let Some(list) = data.get(TOPICS).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .map(|entry| TopicRow {
            name: text(entry.get(NAME)),
            partitions: entry
                .get(PARTITIONS)
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|partition| text(Some(partition)))
                        .collect::<Vec<_>>()
                        .join(LIST_JOIN)
                })
                .unwrap_or_default(),
            start_offset: text(entry.get(START_OFFSET)),
        })
        .collect()
}

pub fn edit_topic(index: usize, key: &str, value: Option<Value>) -> FieldEdit {
    edit(vec![TOPICS.into(), PathStep::Index(index), key.into()], value)
}

/// Typed partitions: whole numbers stay numbers, the rest is kept as typed for the runner to
/// name; nothing typed reads every partition.
pub fn partitions_value(typed: &str) -> Option<Value> {
    let listed: Vec<Value> = typed
        .split(BROKER_SEPARATORS)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| number_or_text(item).unwrap_or(Value::Null))
        .collect();
    (!listed.is_empty()).then_some(Value::Array(listed))
}

/// Offsets are strings in Postman's file, which keeps 64-bit offsets exact.
pub fn offset_value(typed: &str) -> Option<Value> {
    let typed = typed.trim();
    (!typed.is_empty()).then(|| Value::String(typed.to_owned()))
}

pub fn edit_topic_added(data: &Value) -> FieldEdit {
    let mut entry = Map::new();
    entry.insert(NAME.to_owned(), Value::String(String::new()));
    let index = data.get(TOPICS).and_then(Value::as_array).map_or(0, Vec::len);
    if index == 0 {
        return edit(steps(&[TOPICS]), Some(Value::Array(vec![Value::Object(entry)])));
    }
    edit(vec![TOPICS.into(), PathStep::Index(index)], Some(Value::Object(entry)))
}

pub fn edit_topic_removed(index: usize) -> FieldEdit {
    edit(vec![TOPICS.into(), PathStep::Index(index)], None)
}

/// Where a consumer starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartAt {
    Beginning,
    End,
    Timestamp,
    /// preman's own: the moment the run started, so a reply sent after it is not missed.
    RunStart,
}

impl StartAt {
    pub fn value(self) -> &'static str {
        match self {
            Self::Beginning => "beginning",
            Self::End => "end",
            Self::Timestamp => "timestamp",
            Self::RunStart => RUN_START,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Beginning => "Beginning",
            Self::End => "End",
            Self::Timestamp => "Time",
            Self::RunStart => "Run start",
        }
    }
}

pub const STARTS: [StartAt; 4] = [StartAt::Beginning, StartAt::End, StartAt::Timestamp, StartAt::RunStart];

pub fn read_start(data: &Value) -> StartAt {
    if read_text(data, RUN_START_PATH) == RUN_START {
        return StartAt::RunStart;
    }
    match read_text(data, START_POSITION).as_str() {
        "beginning" => StartAt::Beginning,
        "timestamp" => StartAt::Timestamp,
        _ => StartAt::End,
    }
}

pub fn edit_start(data: &Value, next: StartAt) -> Vec<FieldEdit> {
    if next == StartAt::RunStart {
        return vec![edit(steps(RUN_START_PATH), Some(Value::String(RUN_START.to_owned())))];
    }
    let mut edits = Vec::new();
    if declares(data, RUN_START_PATH) {
        edits.push(edit(steps(RUN_START_PATH), None));
    }
    edits.push(edit(
        steps(START_POSITION),
        Some(Value::String(next.value().to_owned())),
    ));
    edits
}

pub fn read_never(data: &Value) -> bool {
    read_text(data, NEVER_PATH) == NEVER
}

/// `preman.stopAfter: never` lifts the record count only; the engine warns about a count it
/// ignores, so turning it on drops an authored one.
pub fn edit_never(data: &Value, never: bool) -> Vec<FieldEdit> {
    let mut edits = vec![edit(steps(NEVER_PATH), never.then(|| Value::String(NEVER.to_owned())))];
    if never && value_at(data, &steps(MAX_RECORDS)).is_some() {
        edits.push(edit(steps(MAX_RECORDS), None));
    }
    edits
}

/// `auth.type` as the Auth pane offers it: inherit when there is no block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthKind {
    Inherit,
    None,
    Sasl,
}

pub fn read_auth_kind(data: &Value) -> AuthKind {
    if !declares(data, &[AUTH]) {
        return AuthKind::Inherit;
    }
    match read_text(data, AUTH_TYPE).as_str() {
        SASL => AuthKind::Sasl,
        "inherit" => AuthKind::Inherit,
        _ => AuthKind::None,
    }
}

pub fn edit_auth_kind(next: AuthKind) -> FieldEdit {
    match next {
        AuthKind::Inherit => edit(steps(&[AUTH]), None),
        AuthKind::None => edit(steps(AUTH_TYPE), Some(Value::String(NO_AUTH.to_owned()))),
        AuthKind::Sasl => edit(steps(AUTH_TYPE), Some(Value::String(SASL.to_owned()))),
    }
}

/// One SASL credential, from a map or from Postman's `[{key, value}]` list.
pub fn read_credential(data: &Value, name: &str) -> String {
    match value_at(data, &steps(CREDENTIALS)) {
        Some(Value::Object(map)) => text(map.get(name)),
        Some(Value::Array(list)) => list
            .iter()
            .find(|entry| text(entry.get("key")) == name)
            .map(|entry| text(entry.get("value")))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Writes a credential in the shape the file already uses, a map when it has none.
pub fn edit_credential(data: &Value, name: &str, value: &str) -> FieldEdit {
    let typed = Value::String(value.to_owned());
    match value_at(data, &steps(CREDENTIALS)) {
        Some(Value::Array(list)) => match list.iter().position(|entry| text(entry.get("key")) == name) {
            Some(index) => edit(
                vec![
                    AUTH.into(),
                    "credentials".into(),
                    PathStep::Index(index),
                    "value".into(),
                ],
                Some(typed),
            ),
            None => {
                let mut entry = Map::new();
                entry.insert("key".to_owned(), Value::String(name.to_owned()));
                entry.insert("value".to_owned(), typed);
                edit(
                    vec![AUTH.into(), "credentials".into(), PathStep::Index(list.len())],
                    Some(Value::Object(entry)),
                )
            }
        },
        _ => edit(vec![AUTH.into(), "credentials".into(), name.into()], Some(typed)),
    }
}

/// A boolean setting, with the runner's default when the file leaves it out.
pub fn read_flag(data: &Value, path: &[&str], default: bool) -> bool {
    match value_at(data, &steps(path)) {
        Some(Value::Bool(flag)) => *flag,
        _ => default,
    }
}

/// The registry URL and the source Postman needs beside it.
pub fn edit_registry(typed: &str) -> Vec<FieldEdit> {
    match text_or_absent(typed.trim()) {
        Some(url) => vec![
            edit(steps(REGISTRY_SOURCE), Some(Value::String(URL_SOURCE.to_owned()))),
            edit(steps(REGISTRY_URL), Some(url)),
        ],
        None => vec![edit(steps(&["schema"]), None)],
    }
}

/// The reason a read the user stopped ends with.
pub const CANCELLED_REASON: &str = "cancelled";
/// The rows the window keeps of a read: the newest, like a stream's frames (record 124).
pub const KAFKA_MAX_ROWS: usize = 1_000;
/// A page of older rows asked for at a time.
pub const KAFKA_PAGE_ROWS: usize = 500;

/// A Kafka read as its events tell it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct KafkaRead {
    /// Where older kept records and whole values are asked for while the engine holds the read.
    pub handle: Option<String>,
    /// The newest kept records, oldest first; at most `KAFKA_MAX_ROWS`.
    pub messages: Vec<KafkaMessageRow>,
    /// Every partition the read opened, by topic then partition.
    pub partitions: Vec<KafkaPartitionCount>,
    pub scanned: u64,
    pub matched: u64,
    pub open: bool,
    /// Why it stopped: `count`, `timeout`, `idle`, `end` or `cancelled`.
    pub reason: Option<String>,
}

impl KafkaRead {
    pub fn started(handle: Option<String>, partitions: &[KafkaPartitionCount]) -> Self {
        let mut read = Self {
            handle,
            open: true,
            ..Self::default()
        };
        read.count(partitions);
        read
    }

    pub fn batch(
        &mut self,
        messages: &[KafkaMessageRow],
        scanned: u64,
        matched: u64,
        partitions: &[KafkaPartitionCount],
    ) {
        self.messages.extend(messages.iter().cloned());
        if self.messages.len() > KAFKA_MAX_ROWS {
            self.messages.drain(..self.messages.len() - KAFKA_MAX_ROWS);
        }
        self.scanned = scanned;
        self.matched = matched;
        self.count(partitions);
    }

    pub fn end(&mut self, reason: &str, scanned: u64, matched: u64) {
        self.scanned = scanned;
        self.matched = matched;
        self.reason = Some(reason.to_owned());
        self.open = false;
    }

    fn count(&mut self, partitions: &[KafkaPartitionCount]) {
        for moved in partitions {
            match self
                .partitions
                .iter_mut()
                .find(|known| known.topic == moved.topic && known.partition == moved.partition)
            {
                Some(known) => *known = moved.clone(),
                None => self.partitions.push(moved.clone()),
            }
        }
        self.partitions
            .sort_by(|a, b| a.topic.cmp(&b.topic).then(a.partition.cmp(&b.partition)));
    }

    /// More than one topic, so a lane names its topic as well as its number.
    pub fn many_topics(&self) -> bool {
        self.partitions.windows(2).any(|pair| pair[0].topic != pair[1].topic)
    }
}

/// A partition lane that narrows the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Lane {
    pub topic: String,
    pub partition: i32,
}

impl Lane {
    pub fn holds(&self, message: &KafkaMessageRow) -> bool {
        message.topic == self.topic && message.partition == self.partition
    }
}

/// One line of the message list, newest first.
#[derive(Clone, Debug, PartialEq)]
pub enum ListRow {
    Message(Box<KafkaMessageRow>),
    /// Kept records between two rows that the window does not hold. `before` is the seq of the
    /// row above the gap, for asking the engine for what is missing.
    Gap {
        count: u64,
        before: u64,
    },
}

impl ListRow {
    /// A key that stays with the row as new rows arrive above it.
    pub fn key(&self) -> String {
        match self {
            Self::Message(message) => format!("m{}", message.seq),
            Self::Gap { before, .. } => format!("g{before}"),
        }
    }
}

/// `rows` newest first, narrowed to a lane. A gap is drawn only over the whole read: narrowed,
/// a jump in seq is the other partitions' records.
pub fn list_rows(newest_first: &[KafkaMessageRow], lane: Option<&Lane>, older: u64) -> Vec<ListRow> {
    let mut rows = Vec::with_capacity(newest_first.len());
    let mut above: Option<u64> = None;
    for message in newest_first {
        if lane.is_some_and(|lane| !lane.holds(message)) {
            continue;
        }
        if lane.is_none()
            && let Some(seq) = above
            && seq > message.seq + 1
        {
            rows.push(ListRow::Gap {
                count: seq - message.seq - 1,
                before: seq,
            });
        }
        above = Some(message.seq);
        rows.push(ListRow::Message(Box::new(message.clone())));
    }
    // The older page starts below the oldest row the window holds, whatever the lane: paging
    // from the lane's oldest row would ask again for rows the window already has. Narrowed, the
    // count covers every partition, so it is not shown.
    if older > 0
        && let Some(oldest) = newest_first.last()
    {
        rows.push(ListRow::Gap {
            count: if lane.is_some() { 0 } else { older },
            before: oldest.seq,
        });
    }
    rows
}

/// Kept records older than the oldest row the window holds.
pub fn older_than_window(read: &KafkaRead) -> u64 {
    read.messages.first().map_or(0, |oldest| oldest.seq.saturating_sub(1))
}

/// A record the producer wrote, as its response body lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub topic: String,
    pub partition: i64,
    pub offset: i64,
    pub timestamp: Option<i64>,
    pub key: String,
}

/// The records in a producer's response body; empty when it is not the runner's JSON.
pub fn written_records(body: &str) -> Vec<Written> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|record| {
            Some(Written {
                topic: text(record.get(TOPIC)),
                partition: record.get(PARTITION)?.as_i64()?,
                offset: record.get("offset")?.as_i64()?,
                timestamp: record.get("timestamp").and_then(Value::as_i64),
                key: match record.get("key") {
                    Some(Value::String(key)) => key.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(other) => other.to_string(),
                },
            })
        })
        .collect()
}

/// The name of the consumer opened at a written record: the producer's, with the place it wrote
/// to, numbered when the group already holds one by that name. File names refuse `:` and `/`, so
/// the place is spelled out.
pub fn read_from_name(producer: &str, written: &Written, taken: impl Fn(&str) -> bool) -> String {
    let base = format!(
        "{producer} at partition {} offset {}",
        written.partition, written.offset
    );
    let mut name = base.clone();
    let mut next = FIRST_NUMBERED_NAME;
    while taken(&name) {
        name = format!("{base} {next}");
        next += 1;
    }
    name
}

const FIRST_NUMBERED_NAME: u32 = 2;

/// A read opened at a written record stops once the topic goes quiet, rather than waiting out the
/// default duration after the records that were there.
const READ_FROM_IDLE_MS: u64 = 2_000;
const SETTINGS: &str = "settings";
const SCHEMA: &str = "schema";

/// The edits that turn a fresh consumer into a read of one record a producer wrote: the same
/// brokers, auth and connection settings, its topic and partition from its offset. Compression is
/// the producer's alone, so it stays behind.
pub fn consumer_at(producer: &Value, written: &Written) -> Vec<FieldEdit> {
    let mut edits = Vec::new();
    for key in [URL, AUTH, SETTINGS, SCHEMA] {
        let Some(value) = producer.get(key) else {
            continue;
        };
        let mut value = value.clone();
        if key == SETTINGS
            && let Value::Object(settings) = &mut value
        {
            settings.remove(COMPRESSION_KEY);
            if settings.is_empty() {
                continue;
            }
        }
        edits.push(edit(steps(&[key]), Some(value)));
    }
    let mut topic = Map::new();
    topic.insert(NAME.to_owned(), Value::String(written.topic.clone()));
    topic.insert(
        PARTITIONS.to_owned(),
        Value::Array(vec![Value::Number(written.partition.into())]),
    );
    topic.insert(START_OFFSET.to_owned(), Value::String(written.offset.to_string()));
    edits.push(edit(steps(&[TOPICS]), Some(Value::Array(vec![Value::Object(topic)]))));
    edits.push(edit(
        steps(START_POSITION),
        Some(Value::String(StartAt::Beginning.value().to_owned())),
    ));
    edits.push(edit(steps(IDLE), Some(Value::Number(READ_FROM_IDLE_MS.into()))));
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::request::project;
    use protocol::KafkaPreview;
    use serde_json::json;

    fn row(seq: u64, partition: i32) -> KafkaMessageRow {
        KafkaMessageRow {
            seq,
            topic: "orders".to_owned(),
            partition,
            offset: i64::try_from(seq).unwrap_or_default(),
            timestamp_ms: 0,
            key: None,
            value: Some(KafkaPreview {
                text: "{}".to_owned(),
                format: "json".to_owned(),
                truncated: false,
                byte_length: 2,
                error: None,
            }),
            headers: Vec::new(),
        }
    }

    fn count(partition: i32, scanned: u64) -> KafkaPartitionCount {
        KafkaPartitionCount {
            topic: "orders".to_owned(),
            partition,
            scanned,
            matched: scanned,
        }
    }

    #[test]
    fn given_brokers_as_a_list_when_typed_back_then_the_list_keeps_its_shape() {
        let data = json!({"url": ["localhost:9092", "localhost:9093"]});
        assert_eq!(read_brokers(&data), "localhost:9092, localhost:9093");
        let written = project(&data, &[edit_brokers(&data, "localhost:9092")]);
        assert_eq!(written["url"], json!(["localhost:9092"]));
    }

    #[test]
    fn given_one_broker_as_a_string_when_typed_back_then_it_stays_a_string() {
        let data = json!({"url": "{{kafkaBrokers}}"});
        let written = project(&data, &[edit_brokers(&data, "localhost:9092")]);
        assert_eq!(written["url"], json!("localhost:9092"));
        let two = project(&data, &[edit_brokers(&data, "a:1, b:2")]);
        assert_eq!(two["url"], json!(["a:1", "b:2"]));
    }

    #[test]
    fn given_a_consumer_without_topics_when_the_bar_names_one_then_a_topic_list_is_written() {
        let data = json!({"mode": "consumer"});
        let written = project(&data, &[edit_bar_topic(&data, true, "orders")]);
        assert_eq!(written["topics"], json!([{"name": "orders"}]));
        assert_eq!(read_bar_topic(&written, true), "orders");
    }

    #[test]
    fn given_a_producer_when_the_value_turns_to_protobuf_and_back_then_the_codec_comes_and_goes() {
        let data = json!({"messages": [{"topic": "orders", "value": {"contentType": "text", "content": "x"}}]});
        let proto = project(&data, &edit_write_encoding(&data, Part::Value, Encoding::Protobuf));
        assert_eq!(read_write_encoding(&proto, Part::Value), Encoding::Protobuf);
        assert_eq!(proto["messages"][0]["value"]["contentType"], json!("json"));
        let plain = project(&proto, &edit_write_encoding(&proto, Part::Value, Encoding::Hex));
        assert_eq!(read_write_encoding(&plain, Part::Value), Encoding::Hex);
        assert!(
            plain["messages"][0]
                .get("preman")
                .and_then(|p| p.get("value"))
                .is_none()
        );
    }

    #[test]
    fn given_a_consumer_when_its_start_moves_to_run_start_and_back_then_one_field_decides() {
        let data = json!({"startPosition": {"type": "beginning"}});
        let run_start = project(&data, &edit_start(&data, StartAt::RunStart));
        assert_eq!(read_start(&run_start), StartAt::RunStart);
        let end = project(&run_start, &edit_start(&run_start, StartAt::End));
        assert_eq!(read_start(&end), StartAt::End);
        assert!(end["preman"].get("startPosition").is_none());
    }

    #[test]
    fn given_a_record_limit_when_never_is_turned_on_then_the_limit_goes_and_time_limits_stay() {
        let data = json!({"stopAfter": {"maxRecords": 10, "maxDurationMs": 5000, "idleMs": 500}});
        let never = project(&data, &edit_never(&data, true));
        assert!(read_never(&never));
        assert_eq!(never["stopAfter"], json!({"maxDurationMs": 5000, "idleMs": 500}));
        let back = project(&never, &edit_never(&never, false));
        assert!(!read_never(&back));
    }

    #[test]
    fn given_credentials_as_a_list_when_one_is_typed_then_its_entry_changes_in_place() {
        let data = json!({"auth": {"type": "sasl", "credentials": [{"key": "username", "value": "a"}]}});
        assert_eq!(read_credential(&data, USERNAME), "a");
        let typed = project(&data, &[edit_credential(&data, USERNAME, "b")]);
        assert_eq!(read_credential(&typed, USERNAME), "b");
        let added = project(&typed, &[edit_credential(&typed, PASSWORD, "p")]);
        assert_eq!(read_credential(&added, PASSWORD), "p");
        assert_eq!(added["auth"]["credentials"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn given_batches_past_the_window_when_applied_then_the_newest_rows_and_every_lane_stay() {
        let mut read = KafkaRead::started(Some("kafka-read-1".to_owned()), &[count(0, 0), count(1, 0)]);
        let rows: Vec<KafkaMessageRow> = (1..=1_200).map(|seq| row(seq, 0)).collect();
        read.batch(&rows, 1_200, 1_200, &[count(0, 1_200)]);
        assert_eq!(read.messages.len(), KAFKA_MAX_ROWS);
        assert_eq!(read.messages.first().map(|m| m.seq), Some(201));
        assert_eq!(older_than_window(&read), 200);
        assert_eq!(read.partitions.len(), 2);
        assert_eq!(read.partitions[0].scanned, 1_200);
        read.end("count", 1_200, 1_200);
        assert!(!read.open);
    }

    #[test]
    fn given_a_skipped_stretch_when_listed_then_a_gap_row_counts_it_unless_a_lane_narrows() {
        let newest_first = vec![row(9, 1), row(5, 0), row(4, 1)];
        let rows = list_rows(&newest_first, None, 3);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[1], ListRow::Gap { count: 3, before: 9 });
        assert_eq!(rows[4], ListRow::Gap { count: 3, before: 4 });
        let lane = Lane {
            topic: "orders".to_owned(),
            partition: 1,
        };
        let narrowed = list_rows(&newest_first, Some(&lane), 0);
        assert_eq!(narrowed.len(), 2);
    }

    #[test]
    fn given_a_lane_whose_oldest_row_is_recent_when_listed_then_older_rows_page_from_the_window() {
        let newest_first = vec![row(9, 1), row(5, 0), row(4, 0)];
        let lane = Lane {
            topic: "orders".to_owned(),
            partition: 1,
        };
        let narrowed = list_rows(&newest_first, Some(&lane), 3);
        assert_eq!(narrowed.last(), Some(&ListRow::Gap { count: 0, before: 4 }));
    }

    #[test]
    fn given_a_producer_body_when_read_then_each_written_record_has_its_partition_and_offset() {
        let body =
            r#"[{"topic":"orders","partition":2,"offset":41,"timestamp":1700000000000,"key":"order-1001","value":{}}]"#;
        let written = written_records(body);
        assert_eq!(written[0].partition, 2);
        assert_eq!(written[0].offset, 41);
        assert_eq!(written[0].key, "order-1001");
        let producer = json!({
            "url": "{{kafkaBrokers}}",
            "settings": {"secureConnection": true, "compression": "gzip"},
        });
        let edits = consumer_at(&producer, &written[0]);
        let consumer = project(&json!({"mode": "consumer"}), &edits);
        assert_eq!(consumer["settings"], json!({"secureConnection": true}));
        let first = "Order Created at partition 2 offset 41";
        assert_eq!(read_from_name("Order Created", &written[0], |_| false), first);
        assert_eq!(
            read_from_name("Order Created", &written[0], |name| name == first),
            format!("{first} 2")
        );
        assert_eq!(consumer["topics"][0]["startOffset"], json!("41"));
        assert_eq!(consumer["topics"][0]["partitions"], json!([2]));
        assert_eq!(consumer["url"], json!("{{kafkaBrokers}}"));
        assert_eq!(consumer["stopAfter"]["idleMs"], json!(READ_FROM_IDLE_MS));
    }
}
