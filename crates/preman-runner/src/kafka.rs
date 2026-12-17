//! A `kafka-request` in producer mode: run the pre-request scripts, encode every message, write
//! them in order, run the post-response scripts against what was written (record 124).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use preman_auth::credentials::{KAFKA_AUTH_TYPES, render_sasl};
use preman_errors::{Exit, PremanError};
use preman_grpc::schema::{load_from_proto_file, schema_path_for};
use preman_http::transport::{AbortSignal, CANCELLED_MESSAGE};
use preman_kafka::content::{CONTENT_TYPES, ContentType, content_bytes, parse_json_content};
use preman_kafka::produce::COMPRESSIONS;
use preman_kafka::registry::{Registry, RegistrySchema};
use preman_kafka::{
    Compression, ConnectOptions, OutgoingRecord, Sasl, SaslMechanism, Topics, WrittenRecord, avro,
    client::SASL_MECHANISMS, connect, list_all, produce, protobuf, timed_out,
};
use preman_scripts::chain::{
    KAFKA_POST_SCRIPT_TYPES, KAFKA_PRE_SCRIPT_TYPES, KafkaMode, has_script_of,
    resolve_kafka_script_chain,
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
use crate::wire::{FailureStage, KafkaTopic, SentRequest, Status};

const MODE_FIELD: &str = "mode";
const MESSAGES_FIELD: &str = "messages";
pub(crate) const URL_FIELD: &str = "url";
const SETTINGS_FIELD: &str = "settings";
const SECURE_FIELD: &str = "secureConnection";
const STRICT_FIELD: &str = "strictSSL";
const COMPRESSION_FIELD: &str = "compression";
const ACKS_FIELD: &str = "acknowledgements";
const AUTH_FIELD: &str = "auth";
pub(crate) const TYPE_FIELD: &str = "type";
const SCHEMA_FIELD: &str = "schema";
const SOURCE_FIELD: &str = "source";
const TOPIC_FIELD: &str = "topic";
const CONTENT_FIELD: &str = "content";
const CONTENT_TYPE_FIELD: &str = "contentType";
const HEADERS_FIELD: &str = "headers";
pub(crate) const KEY_FIELD: &str = "key";
pub(crate) const VALUE_FIELD: &str = "value";
pub(crate) const DISABLED_FIELD: &str = "disabled";
pub(crate) const PARTITION_FIELD: &str = "partition";
pub(crate) const TIMESTAMP_FIELD: &str = "timestamp";
pub(crate) const PREMAN_FIELD: &str = "preman";
pub(crate) const FORMAT_FIELD: &str = "format";
pub(crate) const PROTO_FIELD: &str = "proto";
pub(crate) const MESSAGE_TYPE_FIELD: &str = "message";
const SCHEMA_ID_FIELD: &str = "schemaId";
const SUBJECT_FIELD: &str = "subject";
/// `url` may hold one variable with every bootstrap server in it, as client configs write them.
const BROKER_SEPARATOR: char = ',';
/// The SASL mechanism that sends the password as it is.
const PLAIN_MECHANISM: SaslMechanism = SaslMechanism::Plain;
/// `pm.response.code` of a produce that wrote every message.
const WRITTEN_CODE: i64 = 0;
const PRODUCER_MODE: &str = "producer";
/// The largest integer a YAML number (a JS double) holds exactly.
pub(crate) const MAX_SAFE_MS: f64 = 9_007_199_254_740_991.0;
const SUBJECT_CACHE_PREFIX: &str = "subject:";
const ID_CACHE_PREFIX: &str = "id:";
const INHERIT_AUTH: &str = "inherit";
const CONSUMER_MODE: &str = "consumer";
const BROKERS_LABEL: &str = "url";
const TOPIC_LABEL: &str = "topic";
const KEY_LABEL: &str = "key.content";
const VALUE_LABEL: &str = "value.content";
const HEADER_LABEL: &str = "headers";
const REGISTRY_LABEL: &str = "schema.url";
pub(crate) const PROTO_LABEL: &str = "preman.proto";
const SUBJECT_LABEL: &str = "preman.subject";
const URL_SOURCE: &str = "url";
const PROTOBUF_FORMAT: &str = "protobuf";
const AVRO_FORMAT: &str = "avro";
const KEY_SUBJECT_SUFFIX: &str = "-key";
const VALUE_SUBJECT_SUFFIX: &str = "-value";
/// What `pm.request.url` shows: the first broker, under a scheme the URL parser accepts.
pub(crate) const BROKER_URL_SCHEME: &str = "kafka://";
pub(crate) const DURATION_TIMING: &str = "durationMs";
const WRITTEN_STATUS: &str = "WRITTEN";
pub(crate) const JSON_CONTENT_TYPE: &str = "application/json";
/// Used when the run gives no exchange timeout: rskafka would otherwise retry for ever.
pub(crate) const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// The longest a connection may take, whatever the exchange timeout. rskafka retries a refused
/// connection until its deadline, so under the window's ten-minute request timeout a mistyped
/// broker would pass for a slow one for ten minutes.
pub(crate) const CONNECT_TIMEOUT_MS: u64 = 10_000;
/// librdkafka's acknowledgement Postman writes when it writes none.
const ALL_ACKNOWLEDGEMENTS: &str = "all";
const SKIPPED_NOT_WRITTEN: &str = "afterProduce scripts skipped: the messages were not written";
pub(crate) const URL_EDIT_IGNORED: &str =
    "pm.request.url was changed by a script; a Kafka request connects to the brokers its url names";
const INHERITED_AUTH_REMEDY: &str =
    "set auth: {type: noauth} on the request to connect without the inherited login";
const PLAIN_WITHOUT_TLS: &str = "the sasl login is plain over a connection without TLS, so the password crosses the network as written";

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
    let mode = field(request, MODE_FIELD)
        .and_then(Yaml::as_str)
        .unwrap_or_default();
    if mode == CONSUMER_MODE {
        return crate::kafka_read::run_kafka_read(machine, options, run, request, events);
    }
    let RequestRun {
        entry,
        store,
        iteration,
        iteration_count,
        save,
    } = run;
    if mode != PRODUCER_MODE {
        return Err(PremanError::new(format!(
            "\"{}\" has mode \"{mode}\"; a kafka-request is a producer or a consumer",
            entry.name
        )));
    }
    let mut messages: Vec<Yaml> = match field(request, MESSAGES_FIELD) {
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
    let chain = resolve_kafka_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        KafkaMode::Producer,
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
    let brokers_authored = string_list(field(request, URL_FIELD));
    let mut live = live_request(brokers_authored.first(), &messages[0])?;
    let url_before = live.url().to_string();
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
    if live.url().to_string() != url_before {
        warnings.push(URL_EDIT_IGNORED.to_owned());
    }
    let brokers = resolve_brokers(entry, &brokers_authored, store)?;
    let brokers_label = brokers.join(",");
    let settings = field(request, SETTINGS_FIELD);
    let compression = compression_of(settings)?;
    if let Some(acks) = field(request, ACKS_FIELD).and_then(Yaml::as_str)
        && acks != ALL_ACKNOWLEDGEMENTS
    {
        warnings.push(format!(
            "acknowledgements \"{acks}\" is written as \"all\": preman waits for every in-sync replica"
        ));
    }
    let connection = Connection::resolve(options, entry, request, store, &mut warnings)?;
    let secure = connection.secure;
    let sasl = connection.sasl.clone();
    let tls = connection.tls(options);
    let timeout_ms = connection.timeout_ms;
    let registry = connection.registry(options);

    let mut schemas = SchemaCache::new();
    let mut encoded = Vec::with_capacity(messages.len());
    let mut unencoded = None;
    for (index, message) in messages.iter().enumerate() {
        let codecs = Codecs {
            registry: registry.as_ref(),
            schemas: &mut schemas,
        };
        match encode_message(machine, options, entry, store, codecs, index, message) {
            Ok(message) => encoded.push(message),
            // The schema registry is on the network like the brokers: one that cannot be reached,
            // or a run stopped while it is asked, fails the request as an unreachable broker does.
            Err(error) if error.exit_code == Exit::Transport => {
                unencoded = Some(error);
                break;
            }
            Err(error) => return Err(error),
        }
    }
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
                read: None,
            },
        );
    }
    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);
    let connect_timeout = connection.connect_timeout();
    let records: Vec<OutgoingRecord> = encoded.iter().map(|m| m.record.clone()).collect();
    let mut written: Vec<WrittenRecord> = Vec::new();
    let result = match unencoded {
        Some(error) => Err(error),
        None => {
            let writes = async {
                let client = connect(ConnectOptions {
                    brokers: brokers.clone(),
                    tls,
                    sasl,
                    timeout: connect_timeout,
                })
                .await?;
                let mut topics = Topics::default();
                for record in records {
                    written.push(
                        produce(
                            &client,
                            &brokers_label,
                            &mut topics,
                            record,
                            compression,
                            timeout,
                        )
                        .await?,
                    );
                }
                Ok::<(), PremanError>(())
            };
            machine
                .runtime
                .block_on(until_cancelled(options.signal.as_ref(), writes))
        }
    };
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
            code: WRITTEN_CODE,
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
        consumer: false,
        tls: secure,
        written,
        read: None,
        failure,
        duration_ms,
    })))
}

/// How a Kafka request reaches its cluster, resolved once its scripts ran.
pub(crate) struct Connection {
    /// `settings.secureConnection`.
    pub(crate) secure: bool,
    pub(crate) sasl: Option<Sasl>,
    /// The run's certificates without verification, for `strictSSL: false`.
    insecure_certs: Option<TlsCertOptions>,
    pub(crate) timeout_ms: u64,
    registry_url: Option<String>,
}

impl Connection {
    /// Settings, auth, the exchange timeout and the schema registry; warnings go to `warnings`.
    pub(crate) fn resolve(
        options: &RunOptions<'_>,
        entry: &RequestEntry,
        request: &Yaml,
        store: &VariableStore,
        warnings: &mut Vec<String>,
    ) -> Result<Self, PremanError> {
        let settings = field(request, SETTINGS_FIELD);
        let secure = setting_bool(settings, SECURE_FIELD).unwrap_or(false);
        let strict = setting_bool(settings, STRICT_FIELD).unwrap_or(true);
        // Postman writes `type: inherit` where the folder's block applies; it is no block of its own.
        let own_auth = field(request, AUTH_FIELD).filter(|auth| {
            auth.get(TYPE_FIELD)
                .and_then(Yaml::as_str)
                .is_none_or(|kind| !kind.trim().eq_ignore_ascii_case(INHERIT_AUTH))
        });
        let auth = resolve_auth(entry, own_auth);
        let inherited = auth
            .as_ref()
            .filter(|auth| auth.origin.level != ScriptLevel::Request);
        let rendered = render_sasl(
            auth.as_ref().map(|auth| &auth.auth),
            store,
            &mut SharedFaker,
        )
        .map_err(|mut error| {
            // The block is not in the request's file, so the error says where to look.
            if let Some(auth) = inherited {
                error
                    .details
                    .push(format!("auth inherited from {}", auth.origin.label));
                let kind = auth
                    .auth
                    .get(TYPE_FIELD)
                    .and_then(|kind| kind.as_str())
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                if !KAFKA_AUTH_TYPES.contains(&kind.as_str()) {
                    error.details.push(INHERITED_AUTH_REMEDY.to_owned());
                }
            }
            error
        })?;
        let sasl = match rendered {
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
        if let Some(auth) = inherited {
            warnings.insert(0, format!("auth inherited from {}", auth.origin.label));
        }
        let insecure_certs = (!strict).then(|| {
            let mut certs = (*options.tls_certs).clone();
            certs.insecure = true;
            certs
        });
        if !secure
            && sasl
                .as_ref()
                .is_some_and(|sasl| sasl.mechanism == PLAIN_MECHANISM)
        {
            warnings.push(PLAIN_WITHOUT_TLS.to_owned());
        }
        let timeout_ms = match options.timeout_ms {
            0 => DEFAULT_TIMEOUT_MS,
            ms => ms,
        };
        Ok(Self {
            secure,
            sasl,
            insecure_certs,
            timeout_ms,
            registry_url: registry_url(request, store)?,
        })
    }

    pub(crate) fn certs<'a>(&'a self, options: &'a RunOptions<'_>) -> &'a TlsCertOptions {
        self.insecure_certs.as_ref().unwrap_or(&options.tls_certs)
    }

    /// How long connecting may take: the exchange timeout, at most [`CONNECT_TIMEOUT_MS`].
    pub(crate) fn connect_timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.min(CONNECT_TIMEOUT_MS))
    }

    /// The certificates to connect with, `None` without TLS.
    pub(crate) fn tls<'a>(&'a self, options: &'a RunOptions<'_>) -> Option<&'a TlsCertOptions> {
        self.secure.then(|| self.certs(options))
    }

    pub(crate) fn registry<'a>(&'a self, options: &'a RunOptions<'_>) -> Option<Registry<'a>> {
        self.registry_url.as_deref().map(|url| Registry {
            url,
            tls_certs: self.certs(options),
            timeout_ms: self.timeout_ms,
        })
    }
}

/// The topics of the cluster a Kafka request names, for a topic picker. Its scripts do not run:
/// the brokers and the login come from the file and the variables as they are.
pub(crate) fn list_topics(
    options: &RunOptions<'_>,
    entry: &RequestEntry,
    request: &Yaml,
    store: &VariableStore,
) -> Result<Vec<KafkaTopic>, PremanError> {
    let brokers = resolve_brokers(entry, &string_list(field(request, URL_FIELD)), store)?;
    let connection = Connection::resolve(options, entry, request, store, &mut Vec::new())?;
    let timeout = Duration::from_millis(connection.timeout_ms);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            PremanError::new("could not start the Kafka client").with_details([error.to_string()])
        })?;
    let label = brokers.join(",");
    let listing = async {
        let client = connect(ConnectOptions {
            brokers,
            tls: connection.tls(options),
            sasl: connection.sasl.clone(),
            timeout: connection.connect_timeout(),
        })
        .await?;
        tokio::time::timeout(timeout, list_all(&client))
            .await
            .map_err(|_| timed_out(&label, timeout))?
    };
    let listed = runtime.block_on(until_cancelled(options.signal.as_ref(), listing))?;
    Ok(listed
        .into_iter()
        .map(|(name, partitions)| KafkaTopic { name, partitions })
        .collect())
}

/// Every bootstrap server `url` names, a variable holding several split at commas.
pub(crate) fn resolve_brokers(
    entry: &RequestEntry,
    authored: &[String],
    store: &VariableStore,
) -> Result<Vec<String>, PremanError> {
    let mut brokers = Vec::new();
    for broker in authored {
        let resolved = resolve(broker, store, BROKERS_LABEL)?;
        brokers.extend(
            resolved
                .split(BROKER_SEPARATOR)
                .map(str::trim)
                .filter(|broker| !broker.is_empty())
                .map(str::to_owned),
        );
    }
    if brokers.is_empty() {
        return Err(
            PremanError::new(format!("\"{}\" names no Kafka broker", entry.name))
                .with_details(["list the bootstrap servers under url, such as localhost:9092"]),
        );
    }
    Ok(brokers)
}

/// rskafka retries until its deadline; a cancelled run must not wait that out.
pub(crate) async fn until_cancelled<T>(
    signal: Option<&AbortSignal>,
    work: impl Future<Output = Result<T, PremanError>>,
) -> Result<T, PremanError> {
    let Some(signal) = signal else {
        return work.await;
    };
    tokio::select! {
        result = work => result,
        () = signal.cancelled() => Err(PremanError::new(CANCELLED_MESSAGE).with_exit_code(Exit::Transport)),
    }
}

type SchemaCache = HashMap<String, RegistrySchema>;

/// Where Avro schemas come from, for every message of one run.
struct Codecs<'r, 'c> {
    registry: Option<&'r Registry<'r>>,
    schemas: &'c mut SchemaCache,
}

pub(crate) fn resolve(
    text: &str,
    store: &VariableStore,
    label: &str,
) -> Result<String, PremanError> {
    interpolate_strict(text, store, label, &mut Vec::new(), &mut SharedFaker)
}

pub(crate) fn string_list(value: Option<&Yaml>) -> Vec<String> {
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
        .and_then(|settings| settings.get(COMPRESSION_FIELD))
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
    let Some(schema) = field(request, SCHEMA_FIELD) else {
        return Ok(None);
    };
    if schema.get(SOURCE_FIELD).and_then(Yaml::as_str) != Some(URL_SOURCE) {
        return Ok(None);
    }
    match schema.get(URL_FIELD).and_then(Yaml::as_str) {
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
        .get(TOPIC_FIELD)
        .and_then(Yaml::js_string)
        .unwrap_or_default();
    let headers = header_rows(message)
        .map(|(key, value)| Property::new(key, value))
        .collect();
    let content = message
        .get(VALUE_FIELD)
        .and_then(|value| value.get(CONTENT_FIELD))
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
    map.insert(TOPIC_FIELD, Yaml::Str(live.method().to_owned()));
    let rows = live
        .headers()
        .enabled()
        .map(|item| {
            let mut row = preman_yaml::value::Map::new();
            row.insert(KEY_FIELD, Yaml::Str(item.key.clone()));
            row.insert(VALUE_FIELD, Yaml::Str(item.value.clone()));
            Yaml::Map(row)
        })
        .collect();
    map.insert(HEADERS_FIELD, Yaml::Seq(rows));
    let raw = live.body().raw();
    match map.get_mut(VALUE_FIELD) {
        Some(Yaml::Map(value)) => value.insert(CONTENT_FIELD, Yaml::Str(raw.to_owned())),
        _ if !raw.is_empty() => {
            let mut value = preman_yaml::value::Map::new();
            value.insert(CONTENT_FIELD, Yaml::Str(raw.to_owned()));
            map.insert(VALUE_FIELD, Yaml::Map(value));
        }
        _ => {}
    }
}

/// The enabled `headers` rows of a message, as Postman's DescriptiveKeyValues.
fn header_rows(message: &Yaml) -> impl Iterator<Item = (String, String)> + '_ {
    let rows = match message.get(HEADERS_FIELD) {
        Some(Yaml::Seq(rows)) => rows.as_slice(),
        _ => &[],
    };
    rows.iter()
        .filter(|row| !matches!(row.get(DISABLED_FIELD), Some(Yaml::Bool(true))))
        .filter_map(|row| {
            let key = row.get(KEY_FIELD).and_then(Yaml::js_string)?;
            let value = row
                .get(VALUE_FIELD)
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
    mut codecs: Codecs<'_, '_>,
    index: usize,
    message: &Yaml,
) -> Result<Encoded, PremanError> {
    let at = |what: String| format!("messages[{index}].{what}");
    let topic = resolve(
        &message
            .get(TOPIC_FIELD)
            .and_then(Yaml::js_string)
            .unwrap_or_default(),
        store,
        TOPIC_LABEL,
    )?;
    if topic.trim().is_empty() {
        return Err(
            PremanError::new(format!("{} is empty", at(TOPIC_FIELD.into())))
                .with_details(["name the topic the message is written to"]),
        );
    }
    let mut parts = [None, None];
    let mut shown = [None, None];
    for part in [Part::Key, Part::Value] {
        let Some(authored) = message.get(part.name()) else {
            continue;
        };
        let codec = message
            .get(PREMAN_FIELD)
            .and_then(|preman| preman.get(part.name()));
        let content = resolve(
            &authored
                .get(CONTENT_FIELD)
                .and_then(Yaml::js_string)
                .unwrap_or_default(),
            store,
            part.label(),
        )?;
        let (bytes, display) = encode_part(
            machine,
            options,
            entry,
            store,
            &mut codecs,
            &topic,
            part,
            authored,
            codec,
            &content,
        )
        .map_err(|error| {
            PremanError::new(format!("{}: {}", at(part.name().into()), error.message))
                .with_details(error.details)
                .with_exit_code(error.exit_code)
        })?;
        let slot = match part {
            Part::Key => 0,
            Part::Value => 1,
        };
        parts[slot] = Some(bytes);
        shown[slot] = Some(display);
    }
    let headers_shown = header_rows(message)
        .map(|(key, value)| {
            let resolved = resolve(&key, store, HEADER_LABEL)?;
            if resolved.trim().is_empty() {
                return Err(PremanError::new(format!(
                    "{} has a header named \"{key}\", which is empty once its variables resolve",
                    at(HEADERS_FIELD.into())
                )));
            }
            Ok((resolved, resolve(&value, store, HEADER_LABEL)?))
        })
        .collect::<Result<Vec<_>, PremanError>>()?;
    let partition = match message.get(PARTITION_FIELD) {
        None | Some(Yaml::Null) => None,
        Some(Yaml::Num(n)) if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(i32::MAX) => {
            Some(*n as i32)
        }
        Some(other) => {
            return Err(PremanError::new(format!(
                "{} is {}, which is not a partition number",
                at(PARTITION_FIELD.into()),
                other.json_stringify()
            )));
        }
    };
    let timestamp_ms = match message.get(TIMESTAMP_FIELD) {
        None | Some(Yaml::Null) => None,
        Some(Yaml::Num(n))
            if n.fract() == 0.0
                && *n >= 0.0
                && *n <= MAX_SAFE_MS
                && preman_kafka::produce::is_timestamp(*n as i64) =>
        {
            Some(*n as i64)
        }
        Some(other) => {
            return Err(PremanError::new(format!(
                "{} is {}, which is not a time in milliseconds since 1970",
                at(TIMESTAMP_FIELD.into()),
                other.json_stringify()
            )));
        }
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
    codecs: &mut Codecs<'_, '_>,
    topic: &str,
    part: Part,
    authored: &Yaml,
    codec: Option<&Yaml>,
    content: &str,
) -> Result<(Vec<u8>, Json), PremanError> {
    let format = codec
        .and_then(|codec| codec.get(FORMAT_FIELD))
        .and_then(Yaml::as_str);
    let Some(format) = format else {
        let raw_type = authored
            .get(CONTENT_TYPE_FIELD)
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
    let value: Json = parse_json_content(content).map_err(|error| {
        PremanError::new(format!(
            "the content of a {format} {} is not JSON",
            part.name()
        ))
        .with_details([error])
    })?;
    let codec = codec.unwrap_or(&Yaml::Null);
    let bytes = match format {
        PROTOBUF_FORMAT => {
            let proto = codec
                .get(PROTO_FIELD)
                .and_then(Yaml::js_string)
                .ok_or_else(|| {
                    PremanError::new("a protobuf codec names no proto file").with_details([
                        "set preman.<part>.proto to the .proto that defines the message",
                    ])
                })?;
            let proto = resolve(&proto, store, PROTO_LABEL)?;
            let message = codec
                .get(MESSAGE_TYPE_FIELD)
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
            let registry = codecs.registry.ok_or_else(|| {
                PremanError::new("an avro codec needs a schema registry").with_details([
                    "set schema: {source: url, url: <registry>} on the request".to_owned(),
                ])
            })?;
            let schema_id = match codec.get(SCHEMA_ID_FIELD) {
                Some(Yaml::Num(n))
                    if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX) =>
                {
                    Some(*n as u32)
                }
                _ => None,
            };
            let subject = match schema_id {
                Some(_) => None,
                None => Some(match codec.get(SUBJECT_FIELD).and_then(Yaml::js_string) {
                    Some(subject) => resolve(&subject, store, SUBJECT_LABEL)?,
                    None => format!("{topic}{}", part.subject_suffix()),
                }),
            };
            let cache_key = match (&subject, schema_id) {
                (Some(subject), _) => format!("{SUBJECT_CACHE_PREFIX}{subject}"),
                (None, id) => format!("{ID_CACHE_PREFIX}{}", id.unwrap_or_default()),
            };
            let found = match codecs.schemas.get(&cache_key) {
                Some(found) => found.clone(),
                None => {
                    let signal = options.signal.as_ref();
                    let found = match (&subject, schema_id) {
                        (Some(subject), _) => machine
                            .runtime
                            .block_on(until_cancelled(signal, registry.latest(subject)))?,
                        (None, id) => machine.runtime.block_on(until_cancelled(
                            signal,
                            registry.by_id(id.unwrap_or_default()),
                        ))?,
                    };
                    codecs.schemas.insert(cache_key, found.clone());
                    found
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

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(timeout_ms: u64) -> Connection {
        Connection {
            secure: false,
            sasl: None,
            insecure_certs: None,
            timeout_ms,
            registry_url: None,
        }
    }

    #[test]
    fn given_the_windows_long_request_timeout_when_connecting_then_a_connection_waits_at_most_the_cap()
     {
        assert_eq!(
            connection(600_000).connect_timeout(),
            Duration::from_millis(CONNECT_TIMEOUT_MS)
        );
        assert_eq!(
            connection(2_000).connect_timeout(),
            Duration::from_millis(2_000)
        );
    }
}
