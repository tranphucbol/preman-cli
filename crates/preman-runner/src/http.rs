//! `runHttpRequest`: build, run the pre-request scripts, resolve, send, report.

use crate::wire::{FailureStage, SentRequest, Status};
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_http::body::BodyBytes;
use preman_http::invoke::{HttpInvokeOptions, HttpInvokeResult, NO_RESPONSE_STATUS, invoke_http};
use preman_http::request::{
    BuildHttpRequestOptions, ResolvedHttpRequest, build_live_http_request, resolve_http_request,
};
use preman_http::sse::SseFrame;
use preman_http::transport::{HttpStreamOpen, HttpStreamSink};
use preman_scripts::chain::{
    POST_SCRIPT_TYPES, PRE_SCRIPT_TYPES, Protocol, has_script_of, resolve_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, Property};
use preman_scripts::sandbox::ScriptResponse;
use preman_scripts::send::HeaderValue;
use preman_vars::interpolate::DynamicSource;
use preman_vars::store::VariableStore;
use preman_workspace::files::{ResolvedAuth, resolve_auth};
use preman_yaml::Value as Yaml;

use crate::emit::{Emitter, RequestEvents, timings};
use crate::events::{flatten_headers, sse_frame};
use crate::faker::SharedFaker;
use crate::outcome::{HttpRunOutcome, RunOutcome, RunReport};
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, field, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};

/// Stands in for a request body that is not text, so no viewer tries to show it.
const BINARY_BODY: &str = "<binary>";
const CONTENT_TYPE_HEADER: &str = "content-type";
const DURATION_TIMING: &str = "durationMs";
const HEADERS_TIMING: &str = "headersMs";
const SKIPPED_NO_RESPONSE: &str = "afterResponse scripts skipped: no response was received";

/// What the request body was before the call, for `syncFinalHttpRequest`.
enum InitialBody {
    None,
    Text(String),
    Binary,
}

/// Reads the response's declared media type, which decides how the viewer renders it.
fn content_type_of(headers: &IndexMap<String, HeaderValue>) -> Option<String> {
    match headers.get(CONTENT_TYPE_HEADER)? {
        HeaderValue::One(value) => Some(value.clone()),
        HeaderValue::Many(values) => values.first().cloned(),
    }
}

/// `syncFinalHttpRequest`: afterResponse observes the final redirect hop, generated headers
/// included.
fn sync_final_http_request(
    request: &mut LiveRequest,
    invoke: &HttpInvokeResult,
    initial: &InitialBody,
) -> Result<(), PremanError> {
    request.set_url(&invoke.final_url)?;
    request.set_method(&invoke.method)?;
    let mut entries = Vec::new();
    for (key, value) in &invoke.request_headers {
        match value {
            HeaderValue::One(value) => entries.push(Property::new(key, value)),
            HeaderValue::Many(values) => {
                entries.extend(values.iter().map(|value| Property::new(key, value)));
            }
        }
    }
    request.headers_mut().replace_all(entries);
    let replace = match initial {
        InitialBody::Binary => invoke.request_body.is_none(),
        InitialBody::Text(text) => invoke.request_body.as_deref() != Some(text.as_str()),
        InitialBody::None => invoke.request_body.is_some(),
    };
    if replace {
        *request.body_mut() = LiveBody::new(
            None,
            invoke.request_body.clone().unwrap_or_default(),
            Vec::new(),
        );
    }
    Ok(())
}

/// A stream announces itself only once the response head is in, so the decision to narrate
/// rather than wait is made by the transport and reported back through here.
struct Stream<'a> {
    events: &'a Emitter,
    streamed: bool,
    frame_total: u64,
}

impl HttpStreamSink for Stream<'_> {
    fn open(&mut self, open: HttpStreamOpen) {
        self.streamed = true;
        self.events.head(
            Status::Code(open.status_code),
            flatten_headers(&open.headers),
            timings(HEADERS_TIMING, open.headers_ms),
            true,
        );
    }

    fn frames(&mut self, frames: Vec<SseFrame>, byte_length: u64) {
        self.frame_total += u64::try_from(frames.len()).unwrap_or(u64::MAX);
        self.events
            .frames(frames.iter().map(sse_frame).collect(), byte_length);
    }
}

fn whole_ms(duration_ms: f64) -> u64 {
    duration_ms.max(0.0).round() as u64
}

fn build_options<'a>(
    request: &'a Yaml,
    auth: Option<&'a ResolvedAuth>,
    store: &'a VariableStore,
    options: &'a RunOptions<'_>,
    dynamic: &'a mut dyn DynamicSource,
) -> BuildHttpRequestOptions<'a> {
    BuildHttpRequestOptions {
        request,
        auth,
        store,
        url_override: options.url_override,
        tls_override: options.tls_override,
        files: Some(options.files),
        boundary: None,
        dynamic,
    }
}

pub(crate) fn run_http_request(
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
    let request_script_list = request_scripts(request);
    let chain = resolve_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        Protocol::Http,
    );

    let auth = resolve_auth(entry, field(request, "auth"));
    let mut live = build_live_http_request(build_options(
        request,
        auth.as_ref(),
        store,
        options,
        &mut SharedFaker,
    ))?;

    let sink = ScriptSink::new(
        &chain.scripts,
        &entry.name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Scripts edit the request as authored, `{{variables}}` and all; auth is not rendered yet.
    sink.run(
        machine,
        store,
        &mut live.request,
        &PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;

    // 2. Resolved once, after the scripts, so a variable they set is in what is sent rather than
    // in what the next run sends (decision 101).
    let ResolvedHttpRequest {
        request: mut sent_request,
        sent: built,
    } = resolve_http_request(
        &live,
        build_options(request, auth.as_ref(), store, options, &mut SharedFaker),
    )?;

    // 3. Send it. The jar is shared with the rest of the run.
    let sent_url = built.url.as_str().to_owned();
    let initial = match &built.body {
        None => InitialBody::None,
        Some(BodyBytes::Text(text)) => InitialBody::Text(text.clone()),
        Some(BodyBytes::Binary(_)) => InitialBody::Binary,
    };
    if let Some(events) = events {
        events.sent(
            format!("{} {sent_url}", built.method),
            SentRequest::Http {
                method: built.method.clone(),
                url: sent_url,
                headers: built
                    .headers
                    .iter()
                    .map(|header| (header.key.clone(), header.value.clone()))
                    .collect(),
                body: match &initial {
                    InitialBody::None => None,
                    InitialBody::Text(text) => Some(text.clone()),
                    InitialBody::Binary => Some(BINARY_BODY.to_owned()),
                },
            },
        );
    }
    // Only something watching closely enough to be shown a response in parts gets a stream
    // sink, which is what turns off the exchange timeout (decision 052).
    let mut stream = events
        .as_ref()
        .filter(|events| events.streams_http())
        .map(|events| Stream {
            events,
            streamed: false,
            frame_total: 0,
        });
    let invoke = machine.runtime.block_on(invoke_http(HttpInvokeOptions {
        url: built.url,
        method: built.method,
        headers: built.headers,
        body: built.body,
        timeout_ms: options.timeout_ms,
        jar: Some(&machine.jar),
        max_redirects: None,
        tls_certs: &options.tls_certs,
        signal: options.signal.clone(),
        stream: stream
            .as_mut()
            .map(|stream| stream as &mut dyn HttpStreamSink),
        pool: Some(&machine.pool),
    }));
    let (streamed, frame_total) = stream
        .as_ref()
        .map_or((false, 0), |stream| (stream.streamed, stream.frame_total));
    sync_final_http_request(&mut sent_request, &invoke, &initial)?;
    sent_request.freeze();
    if let Some(events) = events {
        if invoke.status_code != NO_RESPONSE_STATUS {
            // A streamed response already has its head; repeating it to attach the duration
            // would make the status flicker for no reason.
            if streamed {
                events.stream_end(frame_total, invoke.duration_ms, invoke.cut_short.clone());
            } else {
                events.head(
                    Status::Code(invoke.status_code),
                    flatten_headers(&invoke.headers),
                    timings(DURATION_TIMING, invoke.duration_ms),
                    false,
                );
            }
            events.body(|| {
                (
                    invoke.body.clone().into_bytes(),
                    content_type_of(&invoke.headers),
                )
            });
        } else {
            // No status, no headers, no body: the socket is all there is to report.
            events.failure(
                FailureStage::Transport,
                &invoke.message,
                &invoke.warnings,
                Vec::new(),
            );
        }
    }

    // 4. Post-response scripts see the same request object, now read-only.
    let mut warnings = chain.warnings.clone();
    warnings.extend(built.warnings.iter().cloned());
    warnings.extend(invoke.warnings.iter().cloned());
    if invoke.status_code == NO_RESPONSE_STATUS {
        if has_script_of(&chain.scripts, &POST_SCRIPT_TYPES) {
            warnings.push(SKIPPED_NO_RESPONSE.to_owned());
        }
    } else {
        let response = ScriptResponse::Http {
            code: i64::from(invoke.status_code),
            code_name: invoke.status_message.clone(),
            message: invoke.message.clone(),
            duration_ms: whole_ms(invoke.duration_ms),
            body: invoke.body.clone(),
            headers: invoke.headers.clone(),
        };
        sink.run(
            machine,
            store,
            &mut sent_request,
            &POST_SCRIPT_TYPES,
            Some(&response),
            ThrowPolicy::Record,
        )?;
    }

    // 5. Persist variables the scripts changed, post-response ones included.
    let persisted = persist(save, options.environment, store)?;

    let exit_code = if invoke.status_code == NO_RESPONSE_STATUS {
        Exit::Transport
    } else if !invoke.ok {
        Exit::Business
    } else if sink.failed_tests() > 0 {
        Exit::Test
    } else {
        Exit::Ok
    };

    let collected = sink.collected();
    Ok(RunOutcome::Http(Box::new(HttpRunOutcome {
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
        target: built.target,
        invoke,
    })))
}
