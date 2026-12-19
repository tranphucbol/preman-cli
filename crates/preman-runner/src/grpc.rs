//! `runGrpcRequest`: run the pre-request scripts, resolve, call, report.

use crate::wire::{FailureStage, SentRequest, Status};
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_grpc::auth::apply_grpc_auth;
use preman_grpc::client::{InvokeOptions, InvokeResult};
use preman_grpc::message::parse_message_body;
use preman_grpc::reflection::ReflectOptions;
use preman_grpc::schema::{
    ResolveMethodOptions, ResolvedMethod, is_reflection_schema, resolve_method,
    resolve_reflected_method, split_method_path,
};
use preman_grpc::target::{GrpcTarget, ResolveTargetOptions, resolve_target};
use preman_http::headers::{KeyValue, js_trim, normalize_properties, yaml_to_json};
use preman_scripts::chain::{
    MESSAGE_SCRIPT_TYPES, POST_SCRIPT_TYPES, PRE_SCRIPT_TYPES, Protocol, has_script_of,
    resolve_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, Property, Url};
use preman_scripts::sandbox::ScriptResponse;
use preman_scripts::send::HeaderValue;
use preman_vars::interpolate::{DynamicSource, interpolate_strict};
use preman_vars::store::VariableStore;
use preman_workspace::collections::RequestEntry;
use preman_workspace::files::{ScriptLevel, resolve_auth};
use preman_yaml::Value as Yaml;

use crate::emit::{RequestEvents, timings};
use crate::events::flatten_metadata;
use crate::faker::SharedFaker;
use crate::grpc_stream::{StreamCall, StreamScripts, Streamed, run_grpc_stream, stream_warnings};
use crate::outcome::{GrpcCallHeading, GrpcRunOutcome, RunOutcome, RunReport};
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, extract_return_code, field,
    group_properties, is_business_success, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};

const METHOD_PATH_LABEL: &str = "methodPath";
const URL_LABEL: &str = "url";
const BODY_LABEL: &str = "message body";
const METADATA_LABEL: &str = "metadata";
const AFTER_SCRIPTS_BODY_LABEL: &str = "request body is not valid JSON after pre-request scripts";
const TLS_SCHEME: &str = "grpcs";
const PLAIN_SCHEME: &str = "grpc";
/// How a gRPC response is rendered for the body store, which deals in bytes.
const GRPC_CONTENT_TYPE: &str = "application/json";
const GRPC_BODY_INDENT: usize = 2;
const DURATION_TIMING: &str = "durationMs";
const SKIPPED_AFTER_TRANSPORT: &str =
    "afterResponse scripts skipped: the call failed at the transport level";

fn text<'a>(value: &'a Yaml, name: &str) -> Option<&'a str> {
    field(value, name).and_then(Yaml::as_str)
}

fn scheme(tls: bool) -> &'static str {
    if tls { TLS_SCHEME } else { PLAIN_SCHEME }
}

/// What a live run list shows as the destination of a gRPC call.
fn grpc_target_label(target: &GrpcTarget, method_path: &str) -> String {
    format!(
        "{}://{}/{method_path}",
        scheme(target.tls),
        target.authority
    )
}

fn scheme_url(target: &GrpcTarget) -> String {
    format!("{}://{}", scheme(target.tls), target.authority)
}

fn target_options(options: &RunOptions<'_>, url: String) -> ResolveTargetOptions {
    ResolveTargetOptions {
        url,
        workspace_root: options.workspace.root.clone(),
        override_url: options.url_override.map(str::to_owned),
        tls_override: options.tls_override,
        default_port: None,
    }
}

fn header_values(map: &IndexMap<String, String>) -> IndexMap<String, HeaderValue> {
    map.iter()
        .map(|(key, value)| (key.clone(), HeaderValue::One(value.clone())))
        .collect()
}

fn whole_ms(duration_ms: f64) -> u64 {
    duration_ms.max(0.0).round() as u64
}

/// Where a reflection question for `request` goes, what it carries and the method it is about:
/// the target, metadata and auth as Send resolves them, less the scripts, which only Send runs.
pub(crate) fn reflection_target(
    options: &RunOptions<'_>,
    entry: &RequestEntry,
    request: &Yaml,
    store: &VariableStore,
) -> Result<(GrpcTarget, Vec<KeyValue>, String), PremanError> {
    let dynamic: &mut dyn DynamicSource = &mut SharedFaker;
    let url = match options.url_override.filter(|url| !url.is_empty()) {
        Some(url) => url.to_owned(),
        None => {
            let raw = text(request, "url").unwrap_or_default();
            if js_trim(raw).is_empty() {
                String::new()
            } else {
                interpolate_strict(raw, store, URL_LABEL, &mut Vec::new(), dynamic)?
            }
        }
    };
    let target = resolve_target(&target_options(options, url))?;
    let method_path = interpolate_strict(
        text(request, "methodPath").unwrap_or_default(),
        store,
        METHOD_PATH_LABEL,
        &mut Vec::new(),
        dynamic,
    )?;
    let source = field(request, METADATA_LABEL).map(yaml_to_json);
    let mut metadata = Vec::new();
    for item in normalize_properties(source.as_ref(), METADATA_LABEL)? {
        let disabled = item.disabled == Some(true);
        let value = if disabled {
            item.value
        } else {
            let label = format!("{METADATA_LABEL}.{}", item.key);
            interpolate_strict(&item.value, store, &label, &mut Vec::new(), dynamic)?
        };
        metadata.push(Property {
            disabled,
            key: item.key,
            value,
            part: None,
        });
    }
    let mut live = LiveRequest::grpc(
        Url::parse(&scheme_url(&target), Vec::new())?,
        method_path.clone(),
        metadata,
        LiveBody::new(None, "", Vec::new()),
    );
    let auth = resolve_auth(entry, field(request, "auth"));
    apply_grpc_auth(
        auth.as_ref().map(|auth| &auth.auth),
        live.headers_mut(),
        store,
        dynamic,
    )?;
    let sent_metadata = live
        .headers()
        .enabled()
        .map(|item| KeyValue {
            key: item.key.to_lowercase(),
            value: item.value.clone(),
            disabled: None,
        })
        .collect();
    Ok((target, sent_metadata, method_path))
}

pub(crate) fn run_grpc_request(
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
    let dynamic: &mut dyn DynamicSource = &mut SharedFaker;
    let request_script_list = request_scripts(request);
    let chain = resolve_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        Protocol::Grpc,
    );

    // With --url the authored one is never read, so an unresolvable {{grpc_url}} must not block it.
    let override_url = options.url_override.filter(|url| !url.is_empty());
    let raw_url = match override_url {
        Some(url) => url,
        None => text(request, "url").unwrap_or_default(),
    };
    let live_url = if js_trim(raw_url).is_empty() {
        // Nothing to resolve, so where the call goes is known before the scripts run.
        let fallback = resolve_target(&target_options(options, String::new()))?;
        Url::parse(&scheme_url(&fallback), Vec::new())?
    } else {
        Url::parse_template(raw_url, Vec::new()).or_else(|error| {
            // An authored url that only parses once resolved fails as it always did.
            let url = interpolate_strict(raw_url, store, URL_LABEL, &mut Vec::new(), dynamic)?;
            Url::parse(&url, Vec::new())?;
            Err(error)
        })?
    };
    // Flattened first, so a map-shaped `metadata:` reaches the wire the same as the array form.
    let source = field(request, METADATA_LABEL).map(yaml_to_json);
    let metadata = normalize_properties(source.as_ref(), METADATA_LABEL)?
        .into_iter()
        .map(|entry| Property {
            disabled: entry.disabled == Some(true),
            key: entry.key,
            value: entry.value,
            part: None,
        })
        .collect();
    let content = field(request, "message")
        .and_then(|message| text(message, "content"))
        .unwrap_or_default();
    let mut live = LiveRequest::grpc(
        live_url,
        text(request, "methodPath").unwrap_or_default(),
        metadata,
        LiveBody::new(None, content, Vec::new()),
    );
    // What the scripts are about to be handed, so anything else is theirs.
    let url_as_built = live.url().to_string();

    let request_name = text(request, "name").unwrap_or(&entry.name);
    let sink = ScriptSink::new(
        &chain.scripts,
        request_name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Scripts edit the call as authored, `{{variables}}` and all; auth is not rendered yet.
    sink.run(
        machine,
        store,
        &mut live,
        &PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;

    // 2. Resolved once, after the scripts, as Postman does (decision 101).
    let method_path = interpolate_strict(
        live.method(),
        store,
        METHOD_PATH_LABEL,
        &mut Vec::new(),
        dynamic,
    )?;
    let scripted_url = live.url().to_string();
    let (url_text, target) = if scripted_url == url_as_built {
        let url = if override_url.is_some() || js_trim(raw_url).is_empty() {
            raw_url.to_owned()
        } else {
            interpolate_strict(raw_url, store, URL_LABEL, &mut Vec::new(), dynamic)?
        };
        let target = resolve_target(&target_options(options, url.clone()))?;
        (url, target)
    } else {
        let url = interpolate_strict(&scripted_url, store, URL_LABEL, &mut Vec::new(), dynamic)?;
        let mut target = resolve_target(&ResolveTargetOptions {
            override_url: None,
            ..target_options(options, url.clone())
        })?;
        // A script that rewrote the url to where it already pointed has not moved the call.
        let authored = match override_url {
            Some(url) => Some(url.to_owned()),
            None => interpolate_strict(raw_url, store, URL_LABEL, &mut Vec::new(), dynamic).ok(),
        };
        if let Some(authored) =
            authored.and_then(|url| resolve_target(&target_options(options, url)).ok())
            && authored.authority == target.authority
            && authored.tls == target.tls
        {
            target.source = authored.source;
        }
        (url, target)
    };
    let sent_url = if js_trim(&url_text).is_empty() {
        scheme_url(&target)
    } else {
        url_text
    };
    let mut metadata = Vec::new();
    for item in live.headers().all() {
        let value = if item.disabled {
            item.value.clone()
        } else {
            let label = format!("{METADATA_LABEL}.{}", item.key);
            interpolate_strict(&item.value, store, &label, &mut Vec::new(), dynamic)?
        };
        metadata.push(Property {
            value,
            ..item.clone()
        });
    }
    let raw = interpolate_strict(
        live.body().raw(),
        store,
        BODY_LABEL,
        &mut Vec::new(),
        dynamic,
    )?;
    let mut live = LiveRequest::grpc(
        Url::parse(&sent_url, Vec::new())?,
        method_path,
        metadata,
        LiveBody::new(None, &raw, Vec::new()),
    );

    // Rendered last, as Postman's signers run: metadata of the same name gives way to the block.
    let auth = resolve_auth(entry, field(request, "auth"));
    let mut auth_warnings = apply_grpc_auth(
        auth.as_ref().map(|auth| &auth.auth),
        live.headers_mut(),
        store,
        dynamic,
    )?;
    if let Some(auth) = auth
        .as_ref()
        .filter(|auth| auth.origin.level != ScriptLevel::Request)
    {
        auth_warnings.insert(0, format!("auth inherited from {}", auth.origin.label));
    }

    let sent_metadata: Vec<KeyValue> = live
        .headers()
        .enabled()
        .map(|item| KeyValue {
            key: item.key.to_lowercase(),
            value: item.value.clone(),
            disabled: None,
        })
        .collect();
    let metadata = group_properties(
        sent_metadata
            .iter()
            .map(|item| (item.key.as_str(), item.value.as_str())),
    );
    let sent_message = parse_message_body(live.body().raw(), AFTER_SCRIPTS_BODY_LABEL)?;

    // 2. Resolve schema and target from the possibly changed route.
    // `--proto` replaces the request's schema outright: falling back to its descriptor would send
    // with a schema the user just said not to use.
    let overridden = options.schema_override;
    let reflect = overridden.reflect
        || (overridden.proto.is_none() && is_reflection_schema(field(request, "schema")));
    let method = if reflect {
        reflect_method(machine, options, &target, &sent_metadata, live.method())?
    } else {
        let descriptor = match overridden.proto {
            Some(_) => None,
            None => field(request, "methodDescriptor").map(yaml_to_json),
        };
        let include_dirs_for =
            |spec: &str| overridden.include_dirs(options.resources.include_dirs_for(spec));
        resolve_method(&ResolveMethodOptions {
            request_file_path: &entry.file_path,
            schema_location: overridden
                .proto
                .as_deref()
                .or_else(|| field(request, "schema").and_then(|schema| text(schema, "location"))),
            method_descriptor: descriptor.as_ref(),
            method_path: live.method(),
            include_dirs_for: &include_dirs_for,
            prefer_descriptor: options.prefer_descriptor,
        })?
    };
    let streaming = method.definition.request_stream || method.definition.response_stream;

    let method_path = live.method().to_owned();

    // 3. Invoke. The metadata rides along so the console shows what a gRPC call sent the way
    // it shows an HTTP call's headers.
    if let Some(events) = events {
        events.sent(
            grpc_target_label(&target, &method_path),
            SentRequest::Grpc {
                method_path: method_path.clone(),
                metadata: sent_metadata
                    .iter()
                    .map(|item| (item.key.clone(), item.value.clone()))
                    .collect(),
                message: sent_message.clone(),
            },
        );
    }
    // What is sent is settled; an `onMessage` of a stream reads it as `afterResponse` does.
    live.freeze();
    let (invoke, stream) = if streaming {
        if let Some(events) = events {
            events.grpc_stream_opening(&GrpcCallHeading {
                path: entry.path.clone(),
                method_path: method_path.clone(),
                target: target.clone(),
                schema_source: method.source,
            });
        }
        let Streamed { invoke, stream } = run_grpc_stream(
            machine,
            options,
            &StreamCall {
                target: &target,
                method: &method,
                metadata: &sent_metadata,
                message: &sent_message,
            },
            StreamScripts {
                sink: &sink,
                store,
                live: &mut live,
            },
            events,
        )?;
        (invoke, Some(stream))
    } else {
        (
            invoke_unary(
                machine,
                options,
                &target,
                &method,
                &sent_metadata,
                &sent_message,
                events,
            )?,
            None,
        )
    };
    // 4. Post-response scripts, where the `pm.test` assertions live.
    let mut warnings = chain.warnings.clone();
    warnings.extend(auth_warnings);
    warnings.extend(method.warnings.iter().cloned());
    warnings.extend(invoke.warnings.iter().cloned());
    warnings.extend(stream.iter().flat_map(stream_warnings));
    // A cancelled stream is a finished one: its scripts run on what arrived (decision 9).
    let finished = invoke.ok || stream.as_ref().is_some_and(|stream| stream.cancelled);
    if finished {
        let response = ScriptResponse::Grpc {
            code: invoke.code as i64,
            code_name: invoke.code_name.clone(),
            message: invoke.message.clone(),
            duration_ms: whole_ms(invoke.duration_ms),
            response: invoke.response.clone(),
            messages: stream.as_ref().map(|stream| stream.kept.clone()),
            metadata: header_values(&invoke.metadata),
            trailers: header_values(&invoke.trailers),
        };
        // A stream ran `onMessage` once per message as it came.
        let chains: &[&[&str]] = if stream.is_some() {
            &[&POST_SCRIPT_TYPES]
        } else {
            &[&MESSAGE_SCRIPT_TYPES, &POST_SCRIPT_TYPES]
        };
        for types in chains {
            sink.run(
                machine,
                store,
                &mut live,
                types,
                Some(&response),
                ThrowPolicy::Record,
            )?;
        }
    } else if has_script_of(&chain.scripts, &POST_SCRIPT_TYPES) {
        warnings.push(SKIPPED_AFTER_TRANSPORT.to_owned());
    }

    // 5. Persist variables the scripts changed, post-response ones included.
    let persisted = persist(save, options.environment, store)?;

    let last = match &stream {
        Some(stream) => stream.kept.last(),
        None => invoke.response.as_ref(),
    };
    let return_code = extract_return_code(last);
    let exit_code = if !finished {
        Exit::Transport
    } else if return_code.is_some() && !is_business_success(return_code.as_deref()) {
        Exit::Business
    } else if sink.failed_tests() > 0 {
        Exit::Test
    } else {
        Exit::Ok
    };

    let collected = sink.collected();
    Ok(RunOutcome::Grpc(Box::new(GrpcRunOutcome {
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
        method_path,
        target,
        schema_source: method.source,
        sent_message,
        metadata,
        invoke,
        return_code,
        stream,
    })))
}

/// The method as the server describes it (decision 16), asked with the metadata the call itself
/// carries, auth included (decision 17). The schema lives in the run's cache and nowhere else.
fn reflect_method(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    target: &GrpcTarget,
    sent_metadata: &[KeyValue],
    method_path: &str,
) -> Result<ResolvedMethod, PremanError> {
    let (service, _) = split_method_path(method_path)?;
    let schema = machine
        .runtime
        .block_on(machine.grpc.reflect(
            ReflectOptions {
                authority: &target.authority,
                tls: target.tls,
                metadata: sent_metadata,
                timeout_ms: options.timeout_ms,
                tls_certs: &options.tls_certs,
                signal: options.signal.as_ref(),
            },
            &service,
        ))
        .map_err(PremanError::from)?;
    resolve_reflected_method(&schema, method_path)
}

/// The unary call, and the events of its one answer.
fn invoke_unary(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    target: &GrpcTarget,
    method: &ResolvedMethod,
    sent_metadata: &[KeyValue],
    sent_message: &serde_json::Value,
    events: &RequestEvents,
) -> Result<InvokeResult, PremanError> {
    let invoke = machine
        .runtime
        .block_on(machine.grpc.invoke_unary(InvokeOptions {
            authority: &target.authority,
            tls: target.tls,
            method: &method.definition,
            message: sent_message,
            metadata: sent_metadata,
            timeout_ms: options.timeout_ms,
            tls_certs: &options.tls_certs,
            signal: options.signal.as_ref(),
        }))
        .map_err(PremanError::new)?;
    if let Some(events) = events {
        // Metadata only: trailers arrive after the message, and on a success the batch outcome
        // is the only thing that carries them.
        events.head(
            Status::Name(invoke.code_name.clone()),
            flatten_metadata(&invoke.metadata),
            timings(DURATION_TIMING, invoke.duration_ms),
            false,
        );
        if invoke.ok {
            events.body(|| {
                let json = preman_protobuf::json::stringify(
                    invoke.response.as_ref().unwrap_or(&serde_json::Value::Null),
                    GRPC_BODY_INDENT,
                );
                (json.into_bytes(), Some(GRPC_CONTENT_TYPE.to_owned()))
            });
        } else {
            // A rejection is where servers attach structured detail, so this path does put
            // the trailers on the wire.
            events.failure(
                FailureStage::Transport,
                &invoke.message,
                &invoke.warnings,
                flatten_metadata(&invoke.trailers),
            );
        }
    }

    Ok(invoke)
}
