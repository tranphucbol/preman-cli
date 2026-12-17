//! A `kafka-request` in consumer mode: run the pre-request scripts, read the topics without a
//! consumer group until the read stops, run the post-response scripts against what it kept
//! (record 124). Nothing runs while the read is open; the window gets the kept records in
//! batches through the run's events.

use std::sync::Arc;
use std::time::{Duration, Instant};

use preman_errors::{Exit, PremanError};
use preman_grpc::schema::{load_from_proto_file, schema_path_for};
use preman_http::transport::{AbortSignal, CANCELLED_MESSAGE};
use preman_kafka::consume::{
    KeptRead, MessageBatch, PartitionCount, READ_BODY_BYTES, READ_BODY_MESSAGES, ReadContext,
    ReadFilter, ReadLimits, ReadRequest, ReadSink, ReadTopic, StartAt, StopAfter, StopReason, read,
    time_label,
};
use preman_kafka::decode::{
    AVRO_FORMAT, BASE64_FORMAT, Format, HEX_FORMAT, JSON_FORMAT, PROTOBUF_FORMAT, READ_FORMATS,
    TEXT_FORMAT,
};
use preman_kafka::ring::{Preview, ReadMessage};
use preman_kafka::spill::{Spill, SpillDir, SpillLimits, sweep};
use preman_kafka::{ConnectOptions, Topics, connect};
use preman_scripts::chain::{
    KAFKA_CONSUME_POST_SCRIPT_TYPES, KAFKA_CONSUME_PRE_SCRIPT_TYPES, KAFKA_MESSAGE_SCRIPT_TYPE,
    KafkaMode, has_script_of, resolve_kafka_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, Url};
use preman_scripts::sandbox::{ReadCounts, ScriptResponse};
use preman_vars::store::VariableStore;
use preman_workspace::collections::RequestEntry;
use preman_yaml::Value as Yaml;
use serde_json::{Value as Json, json};

use crate::emit::{Emitter, RequestEvents, timings};
use crate::kafka::{
    BROKER_URL_SCHEME, CONNECT_TIMEOUT_MS, Connection, DEFAULT_TIMEOUT_MS, DISABLED_FIELD,
    DURATION_TIMING, FORMAT_FIELD, JSON_CONTENT_TYPE, KEY_FIELD, MAX_SAFE_MS, MESSAGE_TYPE_FIELD,
    PREMAN_FIELD, PROTO_FIELD, PROTO_LABEL, TIMESTAMP_FIELD, TYPE_FIELD, URL_EDIT_IGNORED,
    URL_FIELD, VALUE_FIELD, resolve, resolve_brokers, string_list, until_cancelled,
};
use crate::outcome::{KafkaPartitionRead, KafkaRead, KafkaRunOutcome, RunOutcome, RunReport};
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, field, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};
use crate::wire::{
    FailureStage, KafkaHeaderRow, KafkaMessageRow, KafkaPartitionCount, KafkaPreview, SentRequest,
    Status,
};

const TOPICS_FIELD: &str = "topics";
const NAME_FIELD: &str = "name";
const PARTITIONS_FIELD: &str = "partitions";
const START_OFFSET_FIELD: &str = "startOffset";
const END_OFFSET_FIELD: &str = "endOffset";
const START_POSITION_FIELD: &str = "startPosition";
const STOP_AFTER_FIELD: &str = "stopAfter";
const MAX_RECORDS_FIELD: &str = "maxRecords";
const MAX_DURATION_FIELD: &str = "maxDurationMs";
const IDLE_FIELD: &str = "idleMs";
const END_POSITION_FIELD: &str = "endPosition";
const FILTER_FIELD: &str = "filter";
const VALUE_CONTAINS_FIELD: &str = "valueContains";
const BEGINNING_START: &str = "beginning";
const END_START: &str = "end";
const TIMESTAMP_START: &str = "timestamp";
/// preman's start position: the time the run began, so a flow that produced can read the reply.
pub(crate) const RUN_START: &str = "run-start";
/// preman's stop condition: read until the time runs out.
pub(crate) const NEVER_STOP: &str = "never";
const EARLIEST_LABEL: &str = "earliest";
const LATEST_LABEL: &str = "latest";
const TOPIC_LABEL: &str = "topics.name";
const OFFSET_LABEL: &str = "topics.offset";
const PARTITIONS_REMEDY: &str = "list partitions as whole numbers from 0, such as partitions: [0, 1], or leave the list out to read every partition";
const MAX_RECORDS_LABEL: &str = "stopAfter.maxRecords";
const MAX_DURATION_LABEL: &str = "stopAfter.maxDurationMs";
const IDLE_LABEL: &str = "stopAfter.idleMs";
const START_TIMESTAMP_LABEL: &str = "startPosition.timestamp";
const END_TIMESTAMP_LABEL: &str = "stopAfter.endPosition.timestamp";
const A_COUNT: &str = "a count of records";
const A_SPAN: &str = "a time in milliseconds";
const A_TIME: &str = "a time in milliseconds since 1970";
/// What makes a Postman topic name a regular expression.
const TOPIC_PATTERN_START: char = '^';
const TOPIC_PATTERN_REMEDY: &str = "name each topic to read under topics, such as - name: orders";
const FILTER_KEY_LABEL: &str = "preman.filter.key";
const FILTER_VALUE_LABEL: &str = "preman.filter.valueContains";
/// What Postman reads when `stopAfter.maxRecords` is absent.
pub(crate) const POSTMAN_MAX_RECORDS: u64 = 1_000;
/// How long a read without `stopAfter.maxDurationMs` runs.
pub(crate) const DEFAULT_READ_MS: u64 = 30_000;
/// The longest any read runs, whatever the file or the run asks (record 124).
pub(crate) const READ_CEILING_MS: u64 = 30 * 60 * 1_000;
/// `pm.response.code` of a read that stopped as asked.
const READ_CODE: i64 = 0;
const READ_STATUS: &str = "READ";
const MESSAGE_SCRIPTS_NOT_RUN: &str = "onIncomingMessage scripts are not run: preman runs no script while a read is open; pm.response.messages holds what it kept";
const SKIPPED_NOT_READ: &str = "afterConsume scripts skipped: the read never started";
const SKIPPED_CANCELLED: &str = "afterConsume scripts skipped: the run was stopped";
const SPILL_UNAVAILABLE: &str = "whole records are not kept on disk for this read";

/// Settings, the way a read runs them.
struct ReadPlan {
    request: ReadRequest,
    start_label: String,
    duration_ms: u64,
    max_records: Option<u64>,
}

pub(crate) fn run_kafka_read(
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
    let mut topics = authored_topics(request)?;
    if topics.is_empty() {
        return Err(
            PremanError::new(format!("\"{}\" reads no topic", entry.name))
                .with_details(["add a topic under topics, such as - name: orders"]),
        );
    }

    let request_script_list = request_scripts(request);
    let chain = resolve_kafka_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        KafkaMode::Consumer,
    );
    let sink = ScriptSink::new(
        &chain.scripts,
        &entry.name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Scripts see the first topic and the first broker as authored, and may change the topic.
    let brokers_authored = string_list(field(request, URL_FIELD));
    let url = Url::parse_template(
        &format!(
            "{BROKER_URL_SCHEME}{}",
            brokers_authored.first().map_or("", String::as_str)
        ),
        Vec::new(),
    )?;
    let mut live = LiveRequest::kafka(
        url,
        topics[0].name.clone(),
        Vec::new(),
        LiveBody::new(None, String::new(), Vec::new()),
    );
    let url_before = live.url().to_string();
    sink.run(
        machine,
        store,
        &mut live,
        &KAFKA_CONSUME_PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;
    live.method().clone_into(&mut topics[0].name);

    // 2. Resolve, after the scripts, so a variable they set is in what is read.
    let mut warnings = chain.warnings.clone();
    if live.url().to_string() != url_before {
        warnings.push(URL_EDIT_IGNORED.to_owned());
    }
    if has_script_of(&chain.scripts, &[KAFKA_MESSAGE_SCRIPT_TYPE]) {
        warnings.push(MESSAGE_SCRIPTS_NOT_RUN.to_owned());
    }
    let brokers = resolve_brokers(entry, &brokers_authored, store)?;
    let brokers_label = brokers.join(",");
    let connection = Connection::resolve(options, entry, request, store, &mut warnings)?;
    let plan = read_plan(
        machine.started_ms,
        options,
        request,
        store,
        topics,
        &mut warnings,
    )?;
    let topic_names: Vec<String> = plan.request.topics.iter().map(|t| t.name.clone()).collect();
    let registry = connection.registry(options);
    let decoder = preman_kafka::decode::Decoder::new(
        codec(
            options,
            entry,
            store,
            request,
            KEY_FIELD,
            registry.is_some(),
        )?,
        codec(
            options,
            entry,
            store,
            request,
            VALUE_FIELD,
            registry.is_some(),
        )?,
    );

    if let Some(events) = events {
        events.sent(
            format!("CONSUME {brokers_label}"),
            SentRequest::Kafka {
                brokers: brokers.clone(),
                messages: Vec::new(),
                read: Some(sent_read(&plan)),
            },
        );
    }

    // 3. Read until a stop condition holds, on one connection.
    let spill = open_spill(machine, &mut warnings);
    let mut stream = events.as_ref().map(|events| Stream { events });
    let timeout = Duration::from_millis(connection.timeout_ms);
    let started = Instant::now();
    // One deadline for connecting, opening the partitions and reading (record 124): each step
    // gets what the ones before it left.
    let deadline = started + timeout.max(Duration::from_millis(plan.duration_ms));
    let reading = async {
        let client = until_cancelled(
            options.signal.as_ref(),
            connect(ConnectOptions {
                brokers: brokers.clone(),
                tls: connection.tls(options),
                sasl: connection.sasl.clone(),
                timeout: connection.connect_timeout(),
            }),
        )
        .await?;
        let mut cluster_topics = Topics::default();
        read(
            ReadContext {
                client: &client,
                brokers: &brokers_label,
                topics: &mut cluster_topics,
                registry: registry.as_ref(),
                decoder,
                spill,
                sink: stream.as_mut().map(|stream| stream as &mut dyn ReadSink),
                cancel: options.signal.as_ref(),
                limits: ReadLimits::default(),
            },
            within(&plan.request, deadline, Instant::now()),
        )
        .await
    };
    let result = machine.runtime.block_on(reading);
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;

    let (kafka_read, failure) = match result {
        Err(error) => (None, Some(error)),
        Ok(outcome) => {
            if let Some(events) = &events {
                events.kafka_read_end(outcome.reason.name(), outcome.scanned, outcome.matched);
            }
            warnings.extend(outcome.warnings.iter().cloned());
            let body = outcome.body(READ_BODY_MESSAGES, READ_BODY_BYTES);
            let in_body = u64::try_from(body.messages).unwrap_or(u64::MAX);
            if body.left_out > 0 {
                warnings.push(format!(
                    "{} older messages left out of the response; scripts and the report see the newest {in_body}",
                    body.left_out
                ));
            }
            let kept = in_body + body.left_out;
            let failure = read_failure(&plan, &topic_names, outcome.reason, kept, &outcome);
            if failure.is_none()
                && let Some(wanted) = plan.max_records
                && kept < wanted
                && outcome.reason == StopReason::Timeout
            {
                warnings.push(format!(
                    "kept {kept} of {wanted} messages before the read stopped ({})",
                    outcome.reason.name()
                ));
            }
            let read = KafkaRead {
                start: plan.start_label.clone(),
                reason: outcome.reason.name(),
                scanned: outcome.scanned,
                matched: outcome.matched,
                body: body.json.into(),
                in_body,
                left_out: body.left_out,
                partitions: outcome
                    .partitions
                    .iter()
                    .map(|partition| KafkaPartitionRead {
                        topic: partition.topic.clone(),
                        partition: partition.partition,
                        start_offset: partition.start_offset,
                        next_offset: partition.next_offset,
                        high_watermark: partition.high_watermark,
                        scanned: partition.scanned,
                        matched: partition.matched,
                    })
                    .collect(),
            };
            (Some(read), failure)
        }
    };

    if let Some(events) = events {
        match (&failure, &kafka_read) {
            (None, Some(read)) => {
                events.head(
                    Status::Name(READ_STATUS.to_owned()),
                    Vec::new(),
                    timings(DURATION_TIMING, duration_ms),
                    false,
                );
                events.body(|| {
                    (
                        read.body.as_bytes().to_vec(),
                        Some(JSON_CONTENT_TYPE.to_owned()),
                    )
                });
            }
            (Some(error), _) => {
                events.failure(
                    FailureStage::Transport,
                    &error.message,
                    &error.details,
                    Vec::new(),
                );
            }
            (None, None) => {}
        }
    }

    // 4. Post-response scripts see what the read kept, every message as `pm.response.json()`.
    match &kafka_read {
        None => {
            if has_script_of(&chain.scripts, &KAFKA_CONSUME_POST_SCRIPT_TYPES) {
                // A stop while connecting also leaves no read; it is still a stop.
                let stopped = options.signal.as_ref().is_some_and(AbortSignal::aborted);
                warnings.push(
                    if stopped {
                        SKIPPED_CANCELLED
                    } else {
                        SKIPPED_NOT_READ
                    }
                    .to_owned(),
                );
            }
        }
        // A stopped run does not go on to its scripts, whose side requests nobody asked for.
        Some(read) if read.reason == StopReason::Cancelled.name() => {
            if has_script_of(&chain.scripts, &KAFKA_CONSUME_POST_SCRIPT_TYPES) {
                warnings.push(SKIPPED_CANCELLED.to_owned());
            }
        }
        Some(read) => {
            let response = ScriptResponse::KafkaRead {
                code: READ_CODE,
                code_name: READ_STATUS.to_owned(),
                message: format!(
                    "{} kept of {} read, stopped by {}",
                    read.matched, read.scanned, read.reason
                ),
                duration_ms: duration_ms.max(0.0).round() as u64,
                body: Arc::clone(&read.body),
                read: ReadCounts {
                    scanned: read.scanned,
                    kept: read.matched,
                    in_response: read.in_body,
                    left_out: read.left_out,
                },
            };
            live.freeze();
            sink.run(
                machine,
                store,
                &mut live,
                &KAFKA_CONSUME_POST_SCRIPT_TYPES,
                Some(&response),
                ThrowPolicy::Record,
            )?;
        }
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
        topics: topic_names,
        consumer: true,
        tls: connection.secure,
        written: Vec::new(),
        read: kafka_read,
        failure,
        duration_ms,
    })))
}

/// A topic as the file names it, before variables.
struct AuthoredTopic {
    name: String,
    partitions: Option<Vec<i32>>,
    start_offset: Option<String>,
    end_offset: Option<String>,
}

/// The enabled `topics` entries; Postman leaves out a disabled one. A `partitions` list must
/// name partitions, as Postman's schema says, so a read never quietly reads none of them.
fn authored_topics(request: &Yaml) -> Result<Vec<AuthoredTopic>, PremanError> {
    let Some(Yaml::Seq(items)) = field(request, TOPICS_FIELD) else {
        return Ok(Vec::new());
    };
    let mut topics = Vec::new();
    for item in items
        .iter()
        .filter(|item| !matches!(item.get(DISABLED_FIELD), Some(Yaml::Bool(true))))
    {
        let Some(name) = item.get(NAME_FIELD).and_then(Yaml::js_string) else {
            continue;
        };
        let partitions = match item.get(PARTITIONS_FIELD) {
            Some(Yaml::Seq(values)) => {
                let listed: Vec<i32> = values
                    .iter()
                    .map(|value| {
                        whole_number(value)
                            .and_then(|number| i32::try_from(number).ok())
                            .filter(|number| *number >= 0)
                            .ok_or_else(|| not_a_partition(&name, value))
                    })
                    .collect::<Result<_, _>>()?;
                if listed.is_empty() {
                    return Err(
                        PremanError::new(format!("topic \"{name}\" lists no partition"))
                            .with_details([PARTITIONS_REMEDY]),
                    );
                }
                Some(listed)
            }
            _ => None,
        };
        topics.push(AuthoredTopic {
            name,
            partitions,
            start_offset: item.get(START_OFFSET_FIELD).and_then(Yaml::js_string),
            end_offset: item.get(END_OFFSET_FIELD).and_then(Yaml::js_string),
        });
    }
    Ok(topics)
}

fn not_a_partition(topic: &str, value: &Yaml) -> PremanError {
    let shown = value.js_string().unwrap_or_else(|| format!("{value:?}"));
    PremanError::new(format!(
        "topic \"{topic}\" lists {shown}, which is not a partition"
    ))
    .with_details([PARTITIONS_REMEDY])
}

fn read_plan(
    run_started_ms: i64,
    options: &RunOptions<'_>,
    request: &Yaml,
    store: &VariableStore,
    authored: Vec<AuthoredTopic>,
    warnings: &mut Vec<String>,
) -> Result<ReadPlan, PremanError> {
    let mut topics = Vec::with_capacity(authored.len());
    for topic in authored {
        let name = resolve(&topic.name, store, TOPIC_LABEL)?;
        // Postman reads a name that starts with `^` as a regular expression over topic names.
        if name.starts_with(TOPIC_PATTERN_START) {
            return Err(PremanError::new(format!(
                "topic \"{name}\" is a pattern; preman does not support topic patterns"
            ))
            .with_details([TOPIC_PATTERN_REMEDY]));
        }
        topics.push(ReadTopic {
            name,
            partitions: topic.partitions,
            start_offset: offset(topic.start_offset.as_deref(), store)?,
            end_offset: offset(topic.end_offset.as_deref(), store)?,
        });
    }
    let preman = field(request, PREMAN_FIELD);
    let position = field(request, START_POSITION_FIELD);
    let (start, start_label) = if preman
        .and_then(|preman| preman.get(START_POSITION_FIELD))
        .and_then(Yaml::as_str)
        == Some(RUN_START)
    {
        (StartAt::Timestamp(run_started_ms), RUN_START.to_owned())
    } else {
        match position
            .and_then(|position| position.get(TYPE_FIELD))
            .and_then(Yaml::as_str)
        {
            Some(BEGINNING_START) => (StartAt::Earliest, EARLIEST_LABEL.to_owned()),
            Some(TIMESTAMP_START) => {
                let at =
                    whole_at_least(position, TIMESTAMP_FIELD, START_TIMESTAMP_LABEL, 0, A_TIME)?
                        .ok_or_else(|| {
                            PremanError::new("startPosition is a timestamp with no time")
                                .with_details(["set startPosition.timestamp to epoch milliseconds"])
                        })?;
                (StartAt::Timestamp(at), time_label(at))
            }
            Some(END_START) | None => (StartAt::Latest, LATEST_LABEL.to_owned()),
            Some(other) => {
                return Err(PremanError::new(format!(
                    "startPosition \"{other}\" is not one preman reads from"
                ))
                .with_details(["use beginning, end or timestamp"]));
            }
        }
    };

    let filter = preman.and_then(|preman| preman.get(FILTER_FIELD));
    let filter = ReadFilter {
        key: optional_text(filter, KEY_FIELD, store, FILTER_KEY_LABEL)?,
        value_contains: optional_text(filter, VALUE_CONTAINS_FIELD, store, FILTER_VALUE_LABEL)?,
    };

    let stop = field(request, STOP_AFTER_FIELD);
    let never = preman
        .and_then(|preman| preman.get(STOP_AFTER_FIELD))
        .and_then(Yaml::as_str)
        == Some(NEVER_STOP);
    let authored_max = whole_at_least(stop, MAX_RECORDS_FIELD, MAX_RECORDS_LABEL, 1, A_COUNT)?
        .map(|n| u64::try_from(n).unwrap_or(0));
    if never && authored_max.is_some() {
        warnings.push(
            "stopAfter.maxRecords is ignored: preman.stopAfter is never, so the read runs until its time is up"
                .to_owned(),
        );
    }
    let max_records = (!never).then(|| authored_max.unwrap_or(POSTMAN_MAX_RECORDS));
    // 0 stays "not set", as before: only a value no limit can be is refused.
    let max_duration = whole_at_least(stop, MAX_DURATION_FIELD, MAX_DURATION_LABEL, 0, A_SPAN)?
        .and_then(|ms| u64::try_from(ms).ok())
        .filter(|ms| *ms > 0);
    let idle = whole_at_least(stop, IDLE_FIELD, IDLE_LABEL, 0, A_SPAN)?
        .and_then(|ms| u64::try_from(ms).ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    let end_timestamp = whole_at_least(
        stop.and_then(|stop| stop.get(END_POSITION_FIELD)),
        TIMESTAMP_FIELD,
        END_TIMESTAMP_LABEL,
        0,
        A_TIME,
    )?;

    // The read's own limit, then the run's per-request deadline, then the ceiling.
    let mut duration_ms = max_duration.unwrap_or(DEFAULT_READ_MS);
    if never && max_duration.is_none() {
        duration_ms = match options.timeout_ms {
            0 => DEFAULT_TIMEOUT_MS,
            ms => ms,
        };
        warnings.push(format!(
            "preman.stopAfter is never and stopAfter.maxDurationMs is not set: the read stops after {duration_ms} ms"
        ));
    }
    if options.timeout_ms > 0 && options.timeout_ms < duration_ms {
        if max_duration.is_some() {
            warnings.push(format!(
                "stopAfter.maxDurationMs is {duration_ms} ms, past the request timeout: the read stops after {} ms",
                options.timeout_ms
            ));
        }
        duration_ms = options.timeout_ms;
    }
    if duration_ms > READ_CEILING_MS {
        warnings.push(format!(
            "a read runs at most {READ_CEILING_MS} ms; this one stops then"
        ));
        duration_ms = READ_CEILING_MS;
    }
    // Opening a partition connects to its leader, a login of its own, so it has connecting's cap.
    let connect_ms = match options.timeout_ms {
        0 => DEFAULT_TIMEOUT_MS,
        ms => ms,
    }
    .min(CONNECT_TIMEOUT_MS);

    Ok(ReadPlan {
        request: ReadRequest {
            topics,
            start,
            filter,
            stop: StopAfter {
                max_records,
                idle,
                end_timestamp,
            },
            duration: Duration::from_millis(duration_ms),
            connect_timeout: Duration::from_millis(connect_ms),
        },
        start_label,
        duration_ms,
        max_records,
    })
}

/// `request` with no step past `deadline`: opening and reading get what connecting left.
fn within(request: &ReadRequest, deadline: Instant, now: Instant) -> ReadRequest {
    let left = deadline.saturating_duration_since(now);
    let mut request = request.clone();
    request.connect_timeout = request.connect_timeout.min(left);
    request.duration = request.duration.min(left);
    request
}

/// `parent.name` as a whole number of at least `min`, `None` when it is absent or null. Any
/// other value is refused, so a limit the file meant is never read as no limit.
fn whole_at_least(
    parent: Option<&Yaml>,
    name: &str,
    label: &str,
    min: i64,
    what: &str,
) -> Result<Option<i64>, PremanError> {
    let Some(value) = parent.and_then(|parent| parent.get(name)) else {
        return Ok(None);
    };
    if matches!(value, Yaml::Null) {
        return Ok(None);
    }
    whole_number(value)
        .filter(|number| *number >= min)
        .map(Some)
        .ok_or_else(|| {
            PremanError::new(format!(
                "{label} is {}, which is not {what}",
                value.json_stringify()
            ))
            .with_details([format!(
                "set {label} to a whole number, {min} or more, or leave it out"
            )])
        })
}

/// A number YAML holds exactly, as an integer.
fn whole_number(value: &Yaml) -> Option<i64> {
    let Yaml::Num(n) = *value else {
        return None;
    };
    (n.fract() == 0.0 && n.abs() <= MAX_SAFE_MS).then_some(n as i64)
}

/// Postman writes an offset as a string of digits; preman also takes a `{{variable}}` in it.
fn offset(authored: Option<&str>, store: &VariableStore) -> Result<Option<i64>, PremanError> {
    let Some(authored) = authored else {
        return Ok(None);
    };
    let resolved = resolve(authored, store, OFFSET_LABEL)?;
    let trimmed = resolved.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<i64>()
        .ok()
        .filter(|offset| *offset >= 0)
        .map(Some)
        .ok_or_else(|| {
            PremanError::new(format!("offset \"{trimmed}\" is not an offset"))
                .with_details(["an offset is a whole number, 0 or more"])
        })
}

fn optional_text(
    parent: Option<&Yaml>,
    name: &str,
    store: &VariableStore,
    label: &str,
) -> Result<Option<String>, PremanError> {
    parent
        .and_then(|parent| parent.get(name))
        .and_then(Yaml::js_string)
        .filter(|text| !text.is_empty())
        .map(|text| resolve(&text, store, label))
        .transpose()
}

/// How `preman.key` or `preman.value` asks the part to be read back; as the bytes look when
/// neither does.
fn codec(
    options: &RunOptions<'_>,
    entry: &RequestEntry,
    store: &VariableStore,
    request: &Yaml,
    part: &str,
    has_registry: bool,
) -> Result<Format, PremanError> {
    let Some(codec) = field(request, PREMAN_FIELD).and_then(|preman| preman.get(part)) else {
        return Ok(Format::Auto);
    };
    let format = codec
        .get(FORMAT_FIELD)
        .and_then(Yaml::as_str)
        .unwrap_or_default();
    Ok(match format {
        TEXT_FORMAT => Format::Text,
        JSON_FORMAT => Format::Json,
        HEX_FORMAT => Format::Hex,
        BASE64_FORMAT => Format::Base64,
        AVRO_FORMAT => {
            if !has_registry {
                return Err(PremanError::new("an avro codec needs a schema registry")
                    .with_details([
                        "set schema: {source: url, url: <registry>} on the request".to_owned()
                    ]));
            }
            Format::Avro
        }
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
            if schema.pool().get_message_by_name(&message).is_none() {
                return Err(PremanError::new(format!(
                    "message type \"{message}\" is not in {proto}"
                )));
            }
            Format::Protobuf {
                schema: Arc::new(schema),
                message,
            }
        }
        other => {
            return Err(PremanError::new(format!(
                "preman.{part}.format \"{other}\" is not a format"
            ))
            .with_details([format!("formats: {}", READ_FORMATS.join(", "))]));
        }
    })
}

/// The run's spill directory, made by its first read: a read without one keeps previews only.
fn open_spill(machine: &mut Machine, warnings: &mut Vec<String>) -> Option<Spill> {
    if machine.spill.is_none() {
        let base = std::env::temp_dir();
        sweep(&base);
        machine.spill = Some(SpillDir::for_process(&base));
    }
    let dir = machine.spill.as_ref()?;
    match dir.open(SpillLimits::default()) {
        Ok(spill) => Some(spill),
        Err(error) => {
            warnings.push(format!("{SPILL_UNAVAILABLE}: {error}"));
            None
        }
    }
}

/// What a read that stopped without what it was asked for failed with.
fn read_failure(
    plan: &ReadPlan,
    topics: &[String],
    reason: StopReason,
    kept: u64,
    outcome: &preman_kafka::consume::ReadOutcome,
) -> Option<PremanError> {
    match reason {
        StopReason::Cancelled => {
            Some(PremanError::new(CANCELLED_MESSAGE).with_exit_code(Exit::Transport))
        }
        StopReason::Timeout | StopReason::Idle if kept == 0 => {
            let filtered =
                plan.request.filter.key.is_some() || plan.request.filter.value_contains.is_some();
            let what = if filtered {
                "no message matched"
            } else {
                "no message arrived"
            };
            let when = match reason {
                StopReason::Idle => "before the read went idle".to_owned(),
                _ => format!("within {} ms", plan.duration_ms),
            };
            Some(
                PremanError::new(format!("{what} on {} {when}", topics.join(", ")))
                    .with_exit_code(Exit::Transport)
                    .with_details([format!(
                        "read {} messages from {} partitions, starting at {}",
                        outcome.scanned,
                        outcome.partitions.len(),
                        plan.start_label
                    )]),
            )
        }
        _ => None,
    }
}

/// What the window and history show the read asked for.
fn sent_read(plan: &ReadPlan) -> Json {
    let request = &plan.request;
    json!({
        "topics": request.topics.iter().map(|topic| topic.name.as_str()).collect::<Vec<_>>(),
        "startPosition": plan.start_label,
        "filter": {
            "key": request.filter.key,
            "valueContains": request.filter.value_contains,
        },
        "stopAfter": {
            "maxRecords": plan.max_records.map_or(json!(NEVER_STOP), Json::from),
            "maxDurationMs": plan.duration_ms,
        },
    })
}

/// Hands each batch of kept records to the run's events.
struct Stream<'e> {
    events: &'e Emitter,
}

impl ReadSink for Stream<'_> {
    fn opened(&mut self, kept: &KeptRead, partitions: &[PartitionCount]) {
        self.events
            .kafka_read_start(kept, partitions.iter().map(partition_count).collect());
    }

    fn messages(&mut self, batch: MessageBatch) {
        let rows = batch.messages.iter().map(message_row).collect();
        self.events.kafka_messages(
            rows,
            batch.skipped,
            batch.scanned,
            batch.matched,
            batch.partitions.iter().map(partition_count).collect(),
        );
    }
}

fn partition_count(count: &PartitionCount) -> KafkaPartitionCount {
    KafkaPartitionCount {
        topic: count.topic.to_string(),
        partition: count.partition,
        scanned: count.scanned,
        matched: count.matched,
    }
}

fn preview_row(preview: &Preview) -> KafkaPreview {
    KafkaPreview {
        text: preview.text.clone(),
        format: preview.format.to_owned(),
        truncated: preview.truncated,
        byte_length: u64::try_from(preview.byte_length).unwrap_or(u64::MAX),
        error: preview.error.clone(),
    }
}

pub(crate) fn message_row(message: &ReadMessage) -> KafkaMessageRow {
    KafkaMessageRow {
        seq: message.seq,
        topic: message.topic.to_string(),
        partition: message.partition,
        offset: message.offset,
        timestamp_ms: message.timestamp_ms,
        key: message.key.as_ref().map(preview_row),
        value: message.value.as_ref().map(preview_row),
        headers: message
            .headers
            .iter()
            .map(|(key, value)| KafkaHeaderRow {
                key: key.clone(),
                value: preview_row(value),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_TIMEOUT: Duration = Duration::from_millis(1_000);

    fn plan(duration: Duration) -> ReadRequest {
        ReadRequest {
            topics: Vec::new(),
            start: StartAt::Earliest,
            filter: ReadFilter::default(),
            stop: StopAfter::default(),
            duration,
            connect_timeout: REQUEST_TIMEOUT,
        }
    }

    #[test]
    fn given_a_slow_connect_when_the_read_starts_then_it_gets_only_what_the_deadline_left() {
        let started = Instant::now();
        let deadline = started + REQUEST_TIMEOUT;
        let connected = started + Duration::from_millis(700);

        let request = within(&plan(REQUEST_TIMEOUT), deadline, connected);

        assert_eq!(request.duration, Duration::from_millis(300));
        assert_eq!(request.connect_timeout, Duration::from_millis(300));
    }

    #[test]
    fn given_a_short_read_when_the_deadline_is_far_then_its_own_duration_holds() {
        let started = Instant::now();
        let short = Duration::from_millis(200);

        let request = within(&plan(short), started + REQUEST_TIMEOUT, started);

        assert_eq!(request.duration, short);
        assert_eq!(request.connect_timeout, REQUEST_TIMEOUT);
    }

    #[test]
    fn given_a_connect_past_the_deadline_when_the_read_starts_then_nothing_is_left() {
        let started = Instant::now();

        let request = within(
            &plan(REQUEST_TIMEOUT),
            started + REQUEST_TIMEOUT,
            started + REQUEST_TIMEOUT * 2,
        );

        assert_eq!(request.duration, Duration::ZERO);
        assert_eq!(request.connect_timeout, Duration::ZERO);
    }
}
