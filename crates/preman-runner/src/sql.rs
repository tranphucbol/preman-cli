//! A `sql-request` (record 131): run the pre-request scripts, find the connection, place the
//! query's tokens, run the one statement, then the post-response scripts against its rows.

use std::path::PathBuf;
use std::time::Instant;

use preman_errors::{Exit, PremanError};
use preman_http::transport::CANCELLED_MESSAGE;
use preman_scripts::chain::{
    POST_SCRIPT_TYPES, PRE_SCRIPT_TYPES, Protocol, has_script_of, resolve_script_chain,
};
use preman_scripts::live::{LiveBody, LiveRequest, Url};
use preman_scripts::sandbox::ScriptResponse;
use preman_sql::{
    Cancel, DEFAULT_ROW_LIMIT, DEFAULT_TIMEOUT_MS, Dialect, Ending, Param, Query, Settings,
    SqlResult, WriteMode, mask_password,
};
use preman_workspace::connections::load_connections;
use preman_yaml::Value as Yaml;
use serde_json::Value as Json;

use crate::emit::{RequestEvents, timings};
use crate::kafka::{DURATION_TIMING, resolve};
use crate::outcome::{RunOutcome, RunReport, SqlRunOutcome};
use crate::run::SqlWrites;
use crate::runner::{
    Machine, RequestRun, RunOptions, ancestor_scripts, field, persist, request_scripts,
};
use crate::scripts::{ScriptSink, ThrowPolicy};
use crate::wire::{
    FailureLocation, FailureStage, HeaderPairs, ResponseFailure, SentRequest, Status,
};

const CONNECTION_FIELD: &str = "connection";
const QUERY_FIELD: &str = "query";
const SETTINGS_FIELD: &str = "settings";
const ROW_LIMIT_FIELD: &str = "rowLimit";
const TIMEOUT_FIELD: &str = "queryTimeoutMs";
const MUTATIONS_FIELD: &str = "mutationsEnabled";
const SCHEMA_FIELD: &str = "schema";
const CONNECTION_LABEL: &str = "connection";
const QUERY_LABEL: &str = "query";
/// What `pm.request.url` shows: the connection's name under a scheme the URL parser accepts.
/// A SQL request has no url of its own, and scripts written for HTTP read one.
const CONNECTION_URL_SCHEME: &str = "sql://";
/// `pm.request.method`, and the verb the history and the run list show.
pub(crate) const SQL_METHOD: &str = "SQL";
/// `pm.response.code` of a statement the server ran.
const RAN_CODE: i64 = 0;
const OK_STATUS: &str = "OK";
const ROLLED_BACK_STATUS: &str = "ROLLED BACK";
const COMMITTED_STATUS: &str = "COMMITTED";
const OPEN_STATUS: &str = "OPEN";
/// The status of a statement that did not run.
pub(crate) const ERROR_STATUS: &str = "ERROR";
const MS_PER_SECOND: f64 = 1000.0;
const SKIPPED_NOT_RUN: &str = "test scripts skipped: the statement did not run";
const READ_ONLY_HERE: &str =
    "settings.mutationsEnabled is ignored here: this run is read-only, so a write is refused";
const ROLLED_BACK_NOTE: &str =
    "the transaction rolled back, so nothing changed; run with --commit to keep the change";

pub(crate) fn run_sql_request(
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
    let connection_authored = field(request, CONNECTION_FIELD)
        .and_then(Yaml::as_str)
        .unwrap_or_default()
        .to_owned();
    let query_authored = field(request, QUERY_FIELD)
        .and_then(Yaml::as_str)
        .unwrap_or_default()
        .to_owned();

    let request_script_list = request_scripts(request);
    let chain = resolve_script_chain(
        &ancestor_scripts(entry),
        request_script_list.as_deref(),
        Protocol::Sql,
    );
    let sink = ScriptSink::new(
        &chain.scripts,
        &entry.name,
        options,
        iteration,
        iteration_count,
        events,
    );

    // 1. Scripts see the query as authored, as the raw body of a request whose method is `SQL`:
    // `pm.request.body.raw` is where a script written for HTTP already looks, and an edit to it
    // is the query that runs.
    let mut live = live_request(&connection_authored, &query_authored)?;
    sink.run(
        machine,
        store,
        &mut live,
        &PRE_SCRIPT_TYPES,
        None,
        ThrowPolicy::Propagate,
    )?;
    let query_text = live.body().raw().to_owned();

    // 2. Find the connection and place the tokens, after the scripts, so a variable they set is
    // in what runs.
    let mut warnings = chain.warnings.clone();
    let connections = load_connections(&options.workspace.root)?;
    let name = resolve(&connection_authored, store, CONNECTION_LABEL)?;
    let connection = connections.named(&name)?;
    let url = resolve(&connection.url, store, CONNECTION_LABEL)?;
    let dialect = Dialect::of_url(&url)?;
    let bound = preman_sql::bind::bind(&query_text, dialect, &mut |token| {
        resolve(token, store, QUERY_LABEL)
    })?;
    let settings = settings_of(field(request, SETTINGS_FIELD));
    let mutations = field(request, SETTINGS_FIELD)
        .and_then(|settings| field(settings, MUTATIONS_FIELD))
        .is_some_and(|value| matches!(value, Yaml::Bool(true)));
    let write = write_mode(mutations, options.sql_writes);
    if mutations && options.sql_writes == SqlWrites::Refuse {
        warnings.push(READ_ONLY_HERE.to_owned());
    }
    let shown_url = mask_password(&url);
    let params: Vec<Json> = bound.params.iter().map(param_json).collect();
    let sent_sql = bound.sql.clone();

    // 3. Run it.
    if let Some(events) = events {
        events.sent(
            format!("{SQL_METHOD} {name}"),
            SentRequest::Sql {
                connection: name.clone(),
                url: shown_url.clone(),
                query: sent_sql.clone(),
                params: params.clone(),
            },
        );
    }
    let query = Query {
        url,
        base_dir: PathBuf::from(&connections.base_dir),
        bound,
        settings,
        write,
        tls: (*options.tls_certs).clone(),
    };
    let signal = options.signal.clone();
    let cancel: Cancel<'_> = Box::pin(async move {
        match signal {
            Some(signal) => signal.cancelled().await,
            None => std::future::pending::<()>().await,
        }
        PremanError::new(CANCELLED_MESSAGE).with_exit_code(Exit::Transport)
    });
    let started = Instant::now();
    let result = machine.runtime.block_on(preman_sql::run(query, cancel));
    let (result, failure) = match result {
        Ok(result) => (Some(result), None),
        Err(error) => (None, Some(error)),
    };
    let duration_ms = result.as_ref().map_or_else(
        || started.elapsed().as_secs_f64() * MS_PER_SECOND,
        |result| result.duration_ms as f64,
    );
    if let Some(result) = &result {
        if result.truncated {
            warnings.push(truncated_note(result));
        }
        if result.ending == Ending::RolledBack && options.sql_writes == SqlWrites::RollBack {
            warnings.push(ROLLED_BACK_NOTE.to_owned());
        }
    }
    if let Some(events) = events {
        match (&result, &failure) {
            (Some(result), _) => {
                events.head(
                    Status::Name(status_of(result.ending).to_owned()),
                    Vec::new(),
                    timings(DURATION_TIMING, duration_ms),
                    false,
                );
                events.body(|| {
                    (
                        serde_json::to_vec(&result.body()).unwrap_or_default(),
                        Some(preman_sql::CONTENT_TYPE.to_owned()),
                    )
                });
            }
            (None, Some(error)) => {
                // The database answered, so the pane shows its status rather than "no response".
                if error.exit_code == Exit::Business {
                    events.head(
                        Status::Name(ERROR_STATUS.to_owned()),
                        Vec::new(),
                        timings(DURATION_TIMING, duration_ms),
                        false,
                    );
                }
                events.failure_with(statement_failure(error, &entry.file));
            }
            (None, None) => {}
        }
    }

    // 4. Post-response scripts see the rows, one object each, as `pm.response.json()`.
    match &result {
        None => {
            if has_script_of(&chain.scripts, &POST_SCRIPT_TYPES) {
                warnings.push(SKIPPED_NOT_RUN.to_owned());
            }
        }
        Some(result) => {
            let response = ScriptResponse::Sql {
                code: RAN_CODE,
                code_name: status_of(result.ending).to_owned(),
                message: summary(result),
                duration_ms: result.duration_ms,
                records: match result.records() {
                    Json::Array(records) => records,
                    _ => Vec::new(),
                },
                result: result.body(),
            };
            live.freeze();
            sink.run(
                machine,
                store,
                &mut live,
                &POST_SCRIPT_TYPES,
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
    Ok(RunOutcome::Sql(Box::new(SqlRunOutcome {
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
        connection: name,
        url: shown_url,
        dialect,
        query: sent_sql,
        params,
        result,
        failure,
        duration_ms,
    })))
}

fn live_request(connection: &str, query: &str) -> Result<LiveRequest, PremanError> {
    let url = Url::parse_template(&format!("{CONNECTION_URL_SCHEME}{connection}"), Vec::new())?;
    Ok(LiveRequest::http(
        url,
        SQL_METHOD,
        Vec::new(),
        LiveBody::new(None, query, Vec::new()),
    ))
}

/// A YAML number that is a whole, non-negative count.
fn count(value: Option<&Yaml>) -> Option<u64> {
    let Yaml::Num(number) = value? else {
        return None;
    };
    let number = *number;
    (number.is_finite() && number >= 0.0 && number.fract() == 0.0).then_some(number as u64)
}

fn settings_of(settings: Option<&Yaml>) -> Settings {
    let read = |name: &str| settings.and_then(|settings| field(settings, name));
    Settings {
        row_limit: count(read(ROW_LIMIT_FIELD)).unwrap_or(DEFAULT_ROW_LIMIT),
        timeout_ms: count(read(TIMEOUT_FIELD)).unwrap_or(DEFAULT_TIMEOUT_MS),
        schema: read(SCHEMA_FIELD)
            .and_then(Yaml::as_str)
            .filter(|schema| !schema.is_empty())
            .map(str::to_owned),
    }
}

fn write_mode(mutations: bool, writes: SqlWrites) -> WriteMode {
    if !mutations {
        return WriteMode::ReadOnly;
    }
    match writes {
        SqlWrites::RollBack => WriteMode::Rollback,
        SqlWrites::Commit => WriteMode::Commit,
        SqlWrites::Hold => WriteMode::Hold,
        SqlWrites::Refuse => WriteMode::ReadOnly,
    }
}

fn param_json(param: &Param) -> Json {
    match param {
        Param::Text(text) => Json::String(text.clone()),
        Param::Integer(number) => Json::from(*number),
    }
}

/// The status the response line, the history and `pm.response.status` show.
pub(crate) fn status_of(ending: Ending) -> &'static str {
    match ending {
        Ending::ReadOnly => OK_STATUS,
        Ending::RolledBack => ROLLED_BACK_STATUS,
        Ending::Committed => COMMITTED_STATUS,
        Ending::Held { .. } => OPEN_STATUS,
    }
}

/// `pm.response.message`: what the statement did, in a few words.
fn summary(result: &SqlResult) -> String {
    match result.rows_affected {
        Some(changed) if result.columns.is_empty() => {
            plural(changed, "row changed", "rows changed")
        }
        _ => plural(result.rows.len() as u64, "row", "rows"),
    }
}

fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("{count} {one}")
    } else {
        format!("{count} {many}")
    }
}

fn truncated_note(result: &SqlResult) -> String {
    format!(
        "the result has more rows than the {} kept; raise settings.rowLimit, or narrow the query",
        result.rows.len()
    )
}

/// The server's refusal, pointing at the line of the query it names. `file` is the request's,
/// and `line` and `column` count within its `query`, which is what an editor marks.
fn statement_failure(error: &PremanError, file: &str) -> ResponseFailure {
    ResponseFailure {
        stage: FailureStage::Transport,
        message: error.message.clone(),
        details: error.details.clone(),
        trailers: HeaderPairs::new(),
        location: error.location().map(|at| FailureLocation {
            file: file.to_owned(),
            line: at.line,
            column: at.column,
            excerpt: None,
        }),
        suggestion: None,
    }
}
