//! A `kafka-request` in producer mode: run the pre-request scripts, encode every message, write
//! them in order, run the post-response scripts against what was written (record 124).

use std::time::{Duration, Instant};

use preman_auth::credentials::render_sasl;
use preman_errors::{Exit, PremanError};
use preman_grpc::schema::{load_from_proto_file, schema_path_for};
use preman_kafka::content::{CONTENT_TYPES, ContentType, content_bytes};
use preman_kafka::produce::COMPRESSIONS;
use preman_kafka::registry::Registry;
use preman_kafka::{
    Compression, ConnectOptions, OutgoingRecord, Sasl, SaslMechanism, WrittenRecord, avro,
    client::SASL_MECHANISMS, connect, produce, protobuf,
};
use preman_scripts::chain::{
    KAFKA_POST_SCRIPT_TYPES, KAFKA_PRE_SCRIPT_TYPES, Protocol, has_script_of, resolve_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, Property, Url};
use preman_scripts::sandbox::ScriptResponse;
use preman_tls::certs::TlsCertOptions;
use preman_vars::interpolate::interpolate_strict;
use preman_vars::store::VariableStore;
use preman_workspace::collections::RequestEntry;
use preman_workspace::files::{ScriptLevel, resolve_auth};
use preman_yaml::Value as Yaml;
use serde_json::{Value as Json, json};

use crate::emit::{RequestEvents, timings};
use crate::faker::SharedFaker;
use crate::outcome::{KafkaRunOutcome, KafkaWritten, RunOutcome, RunReport};
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, field, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};
use crate::wire::{FailureStage, SentRequest, Status};

const PRODUCER_MODE: &str = "producer";
const INHERIT_AUTH: &str = "inherit";
const CONSUMER_MODE: &str = "consumer";
const BROKERS_LABEL: &str = "url";
const TOPIC_LABEL: &str = "topic";
const KEY_LABEL: &str = "key.content";
const VALUE_LABEL: &str = "value.content";
const HEADER_LABEL: &str = "headers";
const REGISTRY_LABEL: &str = "schema.url";
const PROTO_LABEL: &str = "preman.proto";
const SUBJECT_LABEL: &str = "preman.subject";
const URL_SOURCE: &str = "url";
const PROTOBUF_FORMAT: &str = "protobuf";
const AVRO_FORMAT: &str = "avro";
const KEY_SUBJECT_SUFFIX: &str = "-key";
const VALUE_SUBJECT_SUFFIX: &str = "-value";
/// What `pm.request.url` shows: the first broker, under a scheme the URL parser accepts.
const BROKER_URL_SCHEME: &str = "kafka://";
const DURATION_TIMING: &str = "durationMs";
const WRITTEN_STATUS: &str = "WRITTEN";
const JSON_CONTENT_TYPE: &str = "application/json";
/// Used when the run gives no exchange timeout: rskafka would otherwise retry for ever.
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// librdkafka's acknowledgement Postman writes when it writes none.
const ALL_ACKNOWLEDGEMENTS: &str = "all";
const SKIPPED_NOT_WRITTEN: &str = "afterProduce scripts skipped: the messages were not written";

/// A message once every field is resolved and encoded, with what scripts and the window see.
struct Encoded {
    record: OutgoingRecord,
    key_shown: Option<Json>,
    value_shown: Option<Json>,
    headers_shown: Vec<(String, String)>,
}

pub(crate) fn run_kafka_request(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    run: RequestRun<'_>,
    request: &Yaml,
    events: &RequestEvents,
) -> Result<RunOutcome, PremanError> {
    let RequestRun {
        entry,
        store,
        iteration,
        iteration_count,
        save,
    } = run;
    let mode = field(request, "mode")
        .and_then(Yaml::as_str)
        .unwrap_or_default();
    if mode == CONSUMER_MODE {
        return Err(PremanError::new(format!(
            "\"{}\" reads from Kafka, which preman does not run yet",
            entry.name
        ))
        .with_details(["preman runs a kafka-request in producer mode only, for now"]));
    }
    if mode != PRODUCER_MODE {
        return Err(PremanError::new(format!(
            "\"{}\" has mode \"{mode}\"; a kafka-request is a producer or a consumer",
            entry.name
        )));
    }
    let mut messages: Vec<Yaml> = match field(request, "messages") {
        Some(Yaml::Seq(messages)) => messages.clone(),
        _ => Vec::new(),
    };
    if messages.is_empty() {
        return Err(
            PremanError::new(format!("\"{}\" has no messages to produce", entry.name))
                .with_details(["add a message under messages, with a topic and a value"]),
        );
    }

    let request_script_list = request_scripts(request);
    let chain = resolve_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        Protocol::Kafka,
    );
    let sink = ScriptSink::new(
        &chain.scripts,
        &entry.name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Scripts see the first message as authored, `{{variables}}` and all, and may edit its
    // topic, headers and value; the rest of the messages are written as the file has them.
    let brokers_authored = string_list(field(request, "url"));
    let mut live = live_request(brokers_authored.first(), &messages[0])?;
    sink.run(
        machine,
        store,
        &mut live,
        &KAFKA_PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;
    apply_live(&live, &mut messages[0]);

    // 2. Resolve and encode, after the scripts, so a variable they set is in what is written.
    let mut warnings = chain.warnings.clone();
    let brokers = brokers_authored
        .iter()
        .map(|broker| resolve(broker, store, BROKERS_LABEL))
        .collect::<Result<Vec<_>, _>>()?;
    if brokers.is_empty() {
        return Err(
            PremanError::new(format!("\"{}\" names no Kafka broker", entry.name))
                .with_details(["list the bootstrap servers under url, such as localhost:9092"]),
        );
    }
    let brokers_label = brokers.join(",");
    let settings = field(request, "settings");
    let secure = setting_bool(settings, "secureConnection").unwrap_or(false);
    let strict = setting_bool(settings, "strictSSL").unwrap_or(true);
    let compression = compression_of(settings)?;
    if let Some(acks) = field(request, "acknowledgements").and_then(Yaml::as_str)
        && acks != ALL_ACKNOWLEDGEMENTS
    {
        warnings.push(format!(
            "acknowledgements \"{acks}\" is written as \"all\": preman waits for every in-sync replica"
        ));
    }
    // Postman writes `type: inherit` where the folder's block applies; it is no block of its own.
    let own_auth = field(request, "auth").filter(|auth| {
        auth.get("type")
            .and_then(Yaml::as_str)
            .is_none_or(|kind| !kind.trim().eq_ignore_ascii_case(INHERIT_AUTH))
    });
    let auth = resolve_auth(entry, own_auth);
    let sasl = match render_sasl(
        auth.as_ref().map(|auth| &auth.auth),
        store,
        &mut SharedFaker,
    )? {
        None => None,
        Some(credentials) => Some(Sasl {
            mechanism: SaslMechanism::parse(&credentials.mechanism).ok_or_else(|| {
                PremanError::new(format!(
                    "SASL mechanism \"{}\" is not supported",
                    credentials.mechanism
                ))
                .with_details([format!(
                    "supported mechanisms: {}",
                    SASL_MECHANISMS.join(", ")
                )])
            })?,
            username: credentials.username,
            password: credentials.password,
        }),
    };
    if let Some(auth) = auth
        .as_ref()
        .filter(|auth| auth.origin.level != ScriptLevel::Request)
    {
        warnings.insert(0, format!("auth inherited from {}", auth.origin.label));
    }
    let tls_certs = (!strict).then(|| {
        let mut certs = (*options.tls_certs).clone();
        certs.insecure = true;
        certs
    });
    let tls: Option<&TlsCertOptions> =
        secure.then(|| tls_certs.as_ref().unwrap_or(&options.tls_certs));
    let timeout_ms = match options.timeout_ms {
        0 => DEFAULT_TIMEOUT_MS,
        ms => ms,
    };
    let registry_url = registry_url(request, store)?;
    let registry = registry_url.as_deref().map(|url| Registry {
        url,
        tls_certs: tls.unwrap_or(&options.tls_certs),
        timeout_ms,
    });

    let encoded = messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            encode_message(
                machine,
                options,
                entry,
                store,
                registry.as_ref(),
                index,
                message,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    for message in &encoded {
        if let Some(repeated) = repeated_header(&message.headers_shown) {
            warnings.push(format!(
                "header \"{repeated}\" appears more than once on a message to \"{}\"; Kafka keeps only the last value",
                message.record.topic
            ));
        }
    }

    let mut topics: Vec<String> = Vec::new();
    for message in &encoded {
        if !topics.contains(&message.record.topic) {
            topics.push(message.record.topic.clone());
        }
    }

    // 3. Write them, in order, on one connection.
    if let Some(events) = events {
        events.sent(
            format!("PRODUCE {brokers_label}"),
            SentRequest::Kafka {
                brokers: brokers.clone(),
                messages: encoded.iter().map(sent_message).collect(),
            },
        );
    }
    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);
    let records: Vec<OutgoingRecord> = encoded.iter().map(|m| m.record.clone()).collect();
    let mut written: Vec<WrittenRecord> = Vec::new();
    let result = machine.runtime.block_on(async {
        let client = connect(ConnectOptions {
            brokers: brokers.clone(),
            tls,
            sasl,
            timeout,
        })
        .await?;
        for record in records {
            written.push(produce(&client, &brokers_label, record, compression, timeout).await?);
        }
        Ok::<(), PremanError>(())
    });
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    let written: Vec<KafkaWritten> = written
        .into_iter()
        .zip(&encoded)
        .map(|(record, message)| KafkaWritten {
            topic: record.topic,
            partition: record.partition,
            offset: record.offset,
            timestamp_ms: record.timestamp_ms,
            key: message.key_shown.clone(),
            value: message.value_shown.clone(),
            headers: message.headers_shown.clone(),
        })
        .collect();
    let records_json: Vec<Json> = written.iter().map(KafkaWritten::to_json).collect();
    let failure = result.err();
    if let Some(events) = events {
        match &failure {
            None => {
                events.head(
                    Status::Name(WRITTEN_STATUS.to_owned()),
                    Vec::new(),
                    timings(DURATION_TIMING, duration_ms),
                    false,
                );
                events.body(|| {
                    (
                        serde_json::to_vec_pretty(&records_json).unwrap_or_default(),
                        Some(JSON_CONTENT_TYPE.to_owned()),
                    )
                });
            }
            Some(error) => {
                events.failure(
                    FailureStage::Transport,
                    &error.message,
                    &error.details,
                    Vec::new(),
                );
            }
        }
    }

    // 4. Post-response scripts see what was written, the first record as `pm.response.json()`.
    if failure.is_some() {
        if has_script_of(&chain.scripts, &KAFKA_POST_SCRIPT_TYPES) {
            warnings.push(SKIPPED_NOT_WRITTEN.to_owned());
        }
    } else {
        let response = ScriptResponse::Kafka {
            code: 0,
            code_name: WRITTEN_STATUS.to_owned(),
            message: format!("{} written", records_json.len()),
            duration_ms: duration_ms.max(0.0).round() as u64,
            records: records_json,
        };
        live.freeze();
        sink.run(
            machine,
            store,
            &mut live,
            &KAFKA_POST_SCRIPT_TYPES,
            Some(&response),
            ThrowPolicy::Record,
        )?;
    }

    // 5. Persist variables the scripts changed.
    let persisted = persist(save, options.environment, store)?;
    let exit_code = match &failure {
        Some(error) => error.exit_code,
        None if sink.failed_tests() > 0 => Exit::Test,
        None => Exit::Ok,
    };
    let collected = sink.collected();
    Ok(RunOutcome::Kafka(Box::new(KafkaRunOutcome {
        report: RunReport {
            entry: entry.clone(),
            warnings,
            console_lines: collected.console_lines,
            tests: collected.tests,
            side_requests: collected.side_requests,
            saved_vars: persisted.saved_vars,
            saved_to: persisted.saved_to,
            unsaved_vars: persisted.unsaved_vars,
            tls_sources: options.tls_certs.sources.clone(),
            exit_code,
        },
        brokers,
        topics,
        tls: secure,
        written,
        failure,
        duration_ms,
    })))
}

fn resolve(text: &str, store: &VariableStore, label: &str) -> Result<String, PremanError> {
    interpolate_strict(text, store, label, &mut Vec::new(), &mut SharedFaker)
}

fn string_list(value: Option<&Yaml>) -> Vec<String> {
    match value {
        Some(Yaml::Seq(items)) => items.iter().filter_map(Yaml::js_string).collect(),
        Some(Yaml::Str(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

fn setting_bool(settings: Option<&Yaml>, name: &str) -> Option<bool> {
    match settings?.get(name)? {
        Yaml::Bool(value) => Some(*value),
        _ => None,
    }
}

fn compression_of(settings: Option<&Yaml>) -> Result<Compression, PremanError> {
    let Some(raw) = settings
        .and_then(|settings| settings.get("compression"))
        .and_then(Yaml::as_str)
    else {
        return Ok(Compression::None);
    };
    Compression::parse(raw).ok_or_else(|| {
        PremanError::new(format!("compression \"{raw}\" is not supported"))
            .with_details([format!("supported: {}", COMPRESSIONS.join(", "))])
    })
}

/// Postman's `schema: {source: url, url}` names the schema registry; nothing else does.
fn registry_url(request: &Yaml, store: &VariableStore) -> Result<Option<String>, PremanError> {
    let Some(schema) = field(request, "schema") else {
        return Ok(None);
    };
    if schema.get("source").and_then(Yaml::as_str) != Some(URL_SOURCE) {
        return Ok(None);
    }
    match schema.get("url").and_then(Yaml::as_str) {
        Some(url) if !url.trim().is_empty() => resolve(url, store, REGISTRY_LABEL).map(Some),
        _ => Ok(None),
    }
}

fn live_request(broker: Option<&String>, message: &Yaml) -> Result<LiveRequest, PremanError> {
    let url = Url::parse_template(
        &format!("{BROKER_URL_SCHEME}{}", broker.map_or("", String::as_str)),
        Vec::new(),
    )?;
    let topic = message
        .get("topic")
        .and_then(Yaml::js_string)
        .unwrap_or_default();
    let headers = header_rows(message)
        .map(|(key, value)| Property::new(key, value))
        .collect();
    let content = message
        .get("value")
        .and_then(|value| value.get("content"))
        .and_then(Yaml::js_string)
        .unwrap_or_default();
    Ok(LiveRequest::kafka(
        url,
        topic,
        headers,
        LiveBody::new(None, content, Vec::new()),
    ))
}

/// What the scripts did to the first message, written back into it before it is encoded.
fn apply_live(live: &LiveRequest, message: &mut Yaml) {
    let Yaml::Map(map) = message else {
        return;
    };
    map.insert("topic", Yaml::Str(live.method().to_owned()));
    let rows = live
        .headers()
        .enabled()
        .map(|item| {
            let mut row = preman_yaml::value::Map::new();
            row.insert("key", Yaml::Str(item.key.clone()));
            row.insert("value", Yaml::Str(item.value.clone()));
            Yaml::Map(row)
        })
        .collect();
    map.insert("headers", Yaml::Seq(rows));
    let raw = live.body().raw();
    match map.get_mut("value") {
        Some(Yaml::Map(value)) => value.insert("content", Yaml::Str(raw.to_owned())),
        _ if !raw.is_empty() => {
            let mut value = preman_yaml::value::Map::new();
            value.insert("content", Yaml::Str(raw.to_owned()));
            map.insert("value", Yaml::Map(value));
        }
        _ => {}
    }
}

/// The enabled `headers` rows of a message, as Postman's DescriptiveKeyValues.
fn header_rows(message: &Yaml) -> impl Iterator<Item = (String, String)> + '_ {
    let rows = match message.get("headers") {
        Some(Yaml::Seq(rows)) => rows.as_slice(),
        _ => &[],
    };
    rows.iter()
        .filter(|row| !matches!(row.get("disabled"), Some(Yaml::Bool(true))))
        .filter_map(|row| {
            let key = row.get("key").and_then(Yaml::js_string)?;
            let value = row
                .get("value")
                .and_then(Yaml::js_string)
                .unwrap_or_default();
            Some((key, value))
        })
}

fn repeated_header(headers: &[(String, String)]) -> Option<&str> {
    headers.iter().enumerate().find_map(|(index, (key, _))| {
        headers[..index]
            .iter()
            .any(|(earlier, _)| earlier == key)
            .then_some(key.as_str())
    })
}

/// Which half of a record a codec applies to.
#[derive(Clone, Copy)]
enum Part {
    Key,
    Value,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Value => "value",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Key => KEY_LABEL,
            Self::Value => VALUE_LABEL,
        }
    }

    fn subject_suffix(self) -> &'static str {
        match self {
            Self::Key => KEY_SUBJECT_SUFFIX,
            Self::Value => VALUE_SUBJECT_SUFFIX,
        }
    }
}

fn encode_message(
    machine: &Machine,
    options: &RunOptions<'_>,
    entry: &RequestEntry,
    store: &VariableStore,
    registry: Option<&Registry<'_>>,
    index: usize,
    message: &Yaml,
) -> Result<Encoded, PremanError> {
    let at = |what: String| format!("messages[{index}].{what}");
    let topic = resolve(
        &message
            .get("topic")
            .and_then(Yaml::js_string)
            .unwrap_or_default(),
        store,
        TOPIC_LABEL,
    )?;
    if topic.trim().is_empty() {
        return Err(PremanError::new(format!("{} is empty", at("topic".into())))
            .with_details(["name the topic the message is written to"]));
    }
    let mut parts = [None, None];
    let mut shown = [None, None];
    for part in [Part::Key, Part::Value] {
        let Some(authored) = message.get(part.name()) else {
            continue;
        };
        let codec = message
            .get("preman")
            .and_then(|preman| preman.get(part.name()));
        let content = resolve(
            &authored
                .get("content")
                .and_then(Yaml::js_string)
                .unwrap_or_default(),
            store,
            part.label(),
        )?;
        let (bytes, display) = encode_part(
            machine, options, entry, store, registry, &topic, part, authored, codec, &content,
        )
        .map_err(|error| {
            if error.message.starts_with("messages[") {
                error
            } else {
                PremanError::new(format!("{}: {}", at(part.name().into()), error.message))
                    .with_details(error.details)
                    .with_exit_code(error.exit_code)
            }
        })?;
        let slot = match part {
            Part::Key => 0,
            Part::Value => 1,
        };
        parts[slot] = Some(bytes);
        shown[slot] = Some(display);
    }
    let headers_shown = header_rows(message)
        .map(|(key, value)| Ok((key, resolve(&value, store, HEADER_LABEL)?)))
        .collect::<Result<Vec<_>, PremanError>>()?;
    let partition = match message.get("partition") {
        None | Some(Yaml::Null) => None,
        Some(Yaml::Num(n)) if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(i32::MAX) => {
            Some(*n as i32)
        }
        Some(other) => {
            return Err(PremanError::new(format!(
                "{} is {}, which is not a partition number",
                at("partition".into()),
                other.json_stringify()
            )));
        }
    };
    let timestamp_ms = match message.get("timestamp") {
        Some(Yaml::Num(n)) if n.fract() == 0.0 => Some(*n as i64),
        _ => None,
    };
    let [key, value] = parts;
    let [key_shown, value_shown] = shown;
    Ok(Encoded {
        record: OutgoingRecord {
            topic,
            partition,
            key,
            value,
            headers: headers_shown
                .iter()
                .map(|(key, value)| (key.clone(), value.clone().into_bytes()))
                .collect(),
            timestamp_ms,
        },
        key_shown,
        value_shown,
        headers_shown,
    })
}

/// One half of a record as bytes, and as the scripts and the window show it: parsed JSON when
/// it is JSON, the text as written otherwise.
#[allow(clippy::too_many_arguments)]
fn encode_part(
    machine: &Machine,
    options: &RunOptions<'_>,
    entry: &RequestEntry,
    store: &VariableStore,
    registry: Option<&Registry<'_>>,
    topic: &str,
    part: Part,
    authored: &Yaml,
    codec: Option<&Yaml>,
    content: &str,
) -> Result<(Vec<u8>, Json), PremanError> {
    let format = codec
        .and_then(|codec| codec.get("format"))
        .and_then(Yaml::as_str);
    let Some(format) = format else {
        let raw_type = authored
            .get("contentType")
            .and_then(Yaml::as_str)
            .unwrap_or(ContentType::Text.name());
        let content_type = ContentType::parse(raw_type).ok_or_else(|| {
            PremanError::new(format!("contentType \"{raw_type}\" is not supported"))
                .with_details([format!("supported: {}", CONTENT_TYPES.join(", "))])
        })?;
        let bytes = content_bytes(content_type, content).map_err(PremanError::new)?;
        let display = match content_type {
            ContentType::Json => {
                serde_json::from_str(content).unwrap_or_else(|_| Json::String(content.to_owned()))
            }
            _ => Json::String(content.to_owned()),
        };
        return Ok((bytes, display));
    };
    let value: Json = serde_json::from_str(content).map_err(|error| {
        PremanError::new(format!(
            "the content of a {format} {} is not JSON",
            part.name()
        ))
        .with_details([error.to_string()])
    })?;
    let codec = codec.unwrap_or(&Yaml::Null);
    let bytes = match format {
        PROTOBUF_FORMAT => {
            let proto = codec
                .get("proto")
                .and_then(Yaml::js_string)
                .ok_or_else(|| {
                    PremanError::new("a protobuf codec names no proto file").with_details([
                        "set preman.<part>.proto to the .proto that defines the message",
                    ])
                })?;
            let proto = resolve(&proto, store, PROTO_LABEL)?;
            let message = codec
                .get("message")
                .and_then(Yaml::js_string)
                .ok_or_else(|| {
                    PremanError::new("a protobuf codec names no message type").with_details([
                        "set preman.<part>.message to its full name, such as shop.v1.Order",
                    ])
                })?;
            let path = schema_path_for(&proto, &entry.file_path);
            let include_dirs = options.resources.include_dirs_for(&path);
            let schema = load_from_proto_file(&path, &include_dirs)?;
            protobuf::encode_message(&schema, &message, &value).map_err(PremanError::new)?
        }
        AVRO_FORMAT => {
            let registry = registry.ok_or_else(|| {
                PremanError::new("an avro codec needs a schema registry").with_details([
                    "set schema: {source: url, url: <registry>} on the request".to_owned(),
                ])
            })?;
            let schema_id = match codec.get("schemaId") {
                Some(Yaml::Num(n))
                    if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX) =>
                {
                    Some(*n as u32)
                }
                _ => None,
            };
            let found = match schema_id {
                Some(id) => machine.runtime.block_on(registry.by_id(id))?,
                None => {
                    let subject = match codec.get("subject").and_then(Yaml::js_string) {
                        Some(subject) => resolve(&subject, store, SUBJECT_LABEL)?,
                        None => format!("{topic}{}", part.subject_suffix()),
                    };
                    machine.runtime.block_on(registry.latest(&subject))?
                }
            };
            let datum = avro::encode_datum(&found.schema, &value).map_err(PremanError::new)?;
            avro::frame(found.id, &datum)
        }
        other => {
            return Err(
                PremanError::new(format!("preman format \"{other}\" is not supported"))
                    .with_details([format!("supported: {PROTOBUF_FORMAT}, {AVRO_FORMAT}")]),
            );
        }
    };
    Ok((bytes, value))
}

fn sent_message(message: &Encoded) -> Json {
    json!({
        "topic": message.record.topic,
        "partition": message.record.partition,
        "key": message.key_shown,
        "value": message.value_shown,
        "headers": message
            .headers_shown
            .iter()
            .map(|(key, value)| json!({ "key": key, "value": value }))
            .collect::<Vec<_>>(),
    })
}
