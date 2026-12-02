//! `runGrpcRequest`: resolve, run the pre-request scripts, resolve again, call, report.

use crate::wire::{FailureStage, SentRequest, Status};
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_grpc::auth::apply_grpc_auth;
use preman_grpc::client::InvokeOptions;
use preman_grpc::message::parse_message_body;
use preman_grpc::schema::{ResolveMethodOptions, resolve_method};
use preman_grpc::target::{GrpcTarget, ResolveTargetOptions, resolve_target};
use preman_http::headers::{KeyValue, js_trim, normalize_properties, yaml_to_json};
use preman_scripts::chain::{
    MESSAGE_SCRIPT_TYPES, POST_SCRIPT_TYPES, PRE_SCRIPT_TYPES, Protocol, has_script_of,
    resolve_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, NewProperty, Property, PropertyList, Url};
use preman_scripts::sandbox::ScriptResponse;
use preman_scripts::send::HeaderValue;
use preman_vars::interpolate::DynamicSource;
use preman_vars::template::{
    Entry, EntryList, Template, TemplateOptions, resolve_list, resolve_list_again,
};
use preman_workspace::files::{ScriptLevel, resolve_auth};
use preman_yaml::Value as Yaml;

use crate::emit::{RequestEvents, timings};
use crate::events::flatten_metadata;
use crate::faker::SharedFaker;
use crate::outcome::{GrpcRunOutcome, RunOutcome, RunReport};
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, extract_return_code, field,
    group_properties, is_business_success, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};

/// The url and the method path are read before the second resolution can rescue them - one has
/// to name a host, the other a method in a schema - so they still fail on the first.
const STRICT_FIRST_PASS: TemplateOptions = TemplateOptions { strict: true };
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

/// The metadata list seen as what `resolve_list_again` writes back to.
struct Metadata<'a>(&'a mut PropertyList);

impl EntryList for Metadata<'_> {
    fn all(&self) -> Vec<Entry> {
        self.0
            .all()
            .iter()
            .map(|property| Entry {
                key: property.key.clone(),
                value: property.value.clone(),
                disabled: property.disabled.then_some(true),
            })
            .collect()
    }

    fn upsert(&mut self, entry: Entry) {
        // Not frozen before the call, so the upsert cannot fail.
        let _ = self.0.upsert(NewProperty {
            key: Some(entry.key),
            value: entry.value,
            disabled: entry.disabled == Some(true),
        });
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

    let mut method_path_template = Template::new(
        text(request, "methodPath").unwrap_or_default(),
        store,
        "methodPath",
        STRICT_FIRST_PASS,
        dynamic,
    )?;
    // With --url the authored one is never read, so an unresolvable {{grpc_url}} must not block it.
    let override_url = options.url_override.filter(|url| !url.is_empty());
    let mut url_template = match override_url {
        Some(_) => None,
        None => Some(Template::new(
            text(request, "url").unwrap_or_default(),
            store,
            "url",
            STRICT_FIRST_PASS,
            dynamic,
        )?),
    };
    let authored_url = match (&url_template, options.url_override) {
        (Some(template), _) => template.resolved().to_owned(),
        (None, url) => url.unwrap_or_default().to_owned(),
    };
    let initial_target = resolve_target(&ResolveTargetOptions {
        url: authored_url.clone(),
        workspace_root: options.workspace.root.clone(),
        override_url: options.url_override.map(str::to_owned),
        tls_override: options.tls_override,
        default_port: None,
    })?;
    let live_url_text = if js_trim(&authored_url).is_empty() {
        format!(
            "{}://{}",
            scheme(initial_target.tls),
            initial_target.authority
        )
    } else {
        authored_url
    };
    // Flattened first, so a map-shaped `metadata:` reaches the wire the same as the array form.
    let source = field(request, METADATA_LABEL).map(yaml_to_json);
    let mut authored = resolve_list(
        &normalize_properties(source.as_ref(), METADATA_LABEL)?,
        store,
        |key| format!("{METADATA_LABEL}.{key}"),
        dynamic,
    )?;
    let content = field(request, "message")
        .and_then(|message| text(message, "content"))
        .unwrap_or_default();
    let mut body_template = Template::new(
        content,
        store,
        "message body",
        TemplateOptions::default(),
        dynamic,
    )?;
    let properties = authored
        .entries
        .iter()
        .map(|entry| Property {
            key: entry.key.clone(),
            value: entry.value.clone(),
            disabled: entry.disabled == Some(true),
        })
        .collect();
    let mut live = LiveRequest::grpc(
        Url::parse(&live_url_text, Vec::new())?,
        method_path_template.resolved(),
        properties,
        LiveBody::new(None, body_template.resolved(), Vec::new()),
    );
    // What the scripts are about to be handed, so anything else is theirs and stays theirs.
    let url_as_built = live.url().to_string();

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

    let request_name = text(request, "name").unwrap_or(&entry.name);
    let sink = ScriptSink::new(
        &chain.scripts,
        request_name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Pre-request scripts edit the already-resolved request in place.
    sink.run(
        machine,
        store,
        &mut live,
        &PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;

    // 1b. Resolve it again, now that they have had their say (decision 039).
    let method_path = method_path_template.send(live.method(), store, dynamic)?;
    live.set_method(&method_path)?;
    if let Some(template) = &mut url_template
        && live.url().to_string() == url_as_built
    {
        let resent = template.resend(store, dynamic)?;
        if resent != template.resolved() {
            *live.url_mut() = Url::parse(&resent, Vec::new())?;
        }
    }
    resolve_list_again(
        &mut Metadata(live.headers_mut()),
        &mut authored.templates,
        store,
        dynamic,
    )?;
    let raw = body_template.send(live.body().raw(), store, dynamic)?;
    live.body_mut().set_raw(&raw)?;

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
    let descriptor = match overridden.proto {
        Some(_) => None,
        None => field(request, "methodDescriptor").map(yaml_to_json),
    };
    let include_dirs_for =
        |spec: &str| overridden.include_dirs(options.resources.include_dirs_for(spec));
    let method = resolve_method(&ResolveMethodOptions {
        request_file_path: &entry.file_path,
        schema_location: overridden
            .proto
            .as_deref()
            .or_else(|| field(request, "schema").and_then(|schema| text(schema, "location"))),
        method_descriptor: descriptor.as_ref(),
        method_path: live.method(),
        include_dirs_for: &include_dirs_for,
        prefer_descriptor: options.prefer_descriptor,
    })?;

    let changed_url = live.url().to_string();
    let resolved_target = resolve_target(&ResolveTargetOptions {
        url: changed_url.clone(),
        workspace_root: options.workspace.root.clone(),
        override_url: None,
        tls_override: options.tls_override,
        default_port: None,
    })?;
    let target = if changed_url == Url::parse(&live_url_text, Vec::new())?.to_string() {
        GrpcTarget {
            source: initial_target.source,
            ..resolved_target
        }
    } else {
        resolved_target
    };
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
    let invoke = machine
        .runtime
        .block_on(machine.grpc.invoke_unary(InvokeOptions {
            authority: &target.authority,
            tls: target.tls,
            method: &method.definition,
            message: &sent_message,
            metadata: &sent_metadata,
            timeout_ms: options.timeout_ms,
            tls_certs: &options.tls_certs,
            signal: options.signal.as_ref(),
        }))
        .map_err(PremanError::new)?;
    live.freeze();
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

    // 4. Post-response scripts, where the `pm.test` assertions live.
    let mut warnings = chain.warnings.clone();
    warnings.extend(auth_warnings);
    warnings.extend(method.warnings.iter().cloned());
    warnings.extend(invoke.warnings.iter().cloned());
    if invoke.ok {
        let response = ScriptResponse::Grpc {
            code: invoke.code as i64,
            code_name: invoke.code_name.clone(),
            message: invoke.message.clone(),
            duration_ms: whole_ms(invoke.duration_ms),
            response: invoke.response.clone(),
            metadata: header_values(&invoke.metadata),
            trailers: header_values(&invoke.trailers),
        };
        for types in [&MESSAGE_SCRIPT_TYPES[..], &POST_SCRIPT_TYPES[..]] {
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

    let return_code = extract_return_code(invoke.response.as_ref());
    let exit_code = if !invoke.ok {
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
    })))
}
