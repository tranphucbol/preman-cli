//! The connections of `.postman/connections.yaml` as the app edits them (record 134): where each
//! one points in an environment, its edits, one test that connects and reads the version, the
//! requests that name it, and moving a literal password into a personal environment.

use std::path::PathBuf;

use preman_errors::{Exit, PremanError};
use preman_sql_url::{UrlParts, escape, masked, parse, password_variable, token_name, token_names};
use preman_tls::certs::TlsCertOptions;
use preman_vars::interpolate::interpolate;
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::collections::list_requests;
use preman_workspace::connections::{self as file, Connection, load_connections};
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::environments::{
    EnvironmentEntry, find_environment, load_globals, save_environment_values,
};
use preman_workspace::request_file::SQL_KIND;
use preman_workspace::text::read_utf8;
use preman_yaml::Value;
use preman_yaml::parse::{Mode, parse as parse_yaml};
use serde::Serialize;

const CONNECTION_FIELD: &str = "connection";
/// How long a test waits for the server before it calls the connection unreachable.
const TEST_TIMEOUT_MS: u64 = 10_000;
/// The server codes that mean the credentials were refused, so the password is the one to blame.
const AUTH_CODES: [&str; 3] = ["1045", "28P01", "28000"];
/// The layers a connection's url reads outside a request, lowest precedence first.
const URL_SCOPES: [Scope; 2] = [Scope::Globals, Scope::Environment];

/// Where a `{{variable}}` takes its value from, for the page to name the layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableSource {
    pub token: String,
    /// `globals`, `collection` or `environment`; absent when no layer sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
    /// The environment's name when `scope` is `environment`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// The environment lives outside the checkout (record 061).
    pub personal: bool,
}

/// A connection read in an environment: what the sidebar and the picker show for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionPlace {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// As written, the password masked.
    pub url: String,
    /// The database the resolved url names, as a slug (`mysql`, `tidb`, `postgres`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<&'static str>,
    /// `host:port`, or the file of a SQLite connection, once the environment's values are in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The variables no layer sets, so the url does not resolve.
    pub missing: Vec<String>,
}

/// One connection as its tab edits it: the url as written, password included, since the tab
/// writes it back; the page masks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDetail {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub url: String,
    /// Where each `{{variable}}` of the url takes its value in the environment.
    pub variables: Vec<VariableSource>,
}

/// What one test of a connection found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub ok: bool,
    pub duration_ms: u64,
    /// `MySQL 8.4.13`, `TiDB v8.5.1`, `Postgres 16.4`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// The resolved url, password masked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reached: Option<String>,
    /// `TLS 1.3, certificate matches host`, or `Off`; absent for a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls: Option<String>,
    /// The server's message, or why it could not be reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The line under the message: the server's code (`MySQL 1045, SQLSTATE 28000`) when it
    /// refused, the cause when it was not reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The url field a failure points at when a variable fills it: `password`, `host`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<VariableSource>,
}

/// A SQL request that reaches a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionUse {
    /// The request's node id: its file relative to the workspace root.
    pub id: String,
    pub name: String,
    pub collection: String,
    /// `collection/folder`, the request's own name left off.
    pub location: String,
    /// The variable it names the connection through; absent when it names it as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
}

/// The layers a url of a connection reads: globals and the environment.
struct Layers {
    ws: Workspace,
    env: Option<EnvironmentEntry>,
    store: VariableStore,
}

fn layers(root: &str, environment: Option<&str>) -> Result<Layers, PremanError> {
    let ws = require_workspace(root)?;
    let env = match environment {
        Some(name) => Some(
            find_environment(&ws, name)?
                .ok_or_else(|| PremanError::new(format!("environment \"{name}\" not found")))?,
        ),
        None => None,
    };
    let mut store = VariableStore::new().with_scope(Scope::Globals, load_globals(&ws)?);
    if let Some(env) = &env {
        store = store.with_scope(Scope::Environment, env.values.clone());
    }
    Ok(Layers { ws, env, store })
}

fn source(layers: &Layers, store: &VariableStore, scopes: &[Scope], token: &str) -> VariableSource {
    let scope = scopes
        .iter()
        .rev()
        .find(|scope| store.get_in(**scope, token).is_some())
        .copied();
    let env = layers
        .env
        .as_ref()
        .filter(|_| scope == Some(Scope::Environment));
    VariableSource {
        token: token.to_owned(),
        scope: scope.map(Scope::name),
        environment: env.map(|env| env.name.clone()),
        personal: env.is_some_and(|env| env.personal),
    }
}

/// `text` with the store's values in it, and the names no layer sets.
fn resolve(store: &VariableStore, text: &str) -> Result<(String, Vec<String>), PremanError> {
    let mut draw = |_: &str| Ok(String::new());
    let result = interpolate(text, store, &mut Vec::new(), &mut draw)?;
    Ok((result.text, result.missing))
}

fn place_of(parts: &UrlParts) -> Option<String> {
    if parts.database.is_some_and(|database| database.is_file()) {
        return (!parts.file.is_empty()).then(|| parts.file.clone());
    }
    if parts.host.is_empty() {
        return None;
    }
    Some(if parts.port.is_empty() {
        parts.host.clone()
    } else {
        format!("{}:{}", parts.host, parts.port)
    })
}

/// Every connection, in the file's order, read in `environment`.
pub fn places(root: &str, environment: Option<&str>) -> Result<Vec<ConnectionPlace>, PremanError> {
    let connections = load_connections(root)?;
    let layers = layers(root, environment)?;
    connections
        .list
        .iter()
        .map(|connection| {
            let (url, missing) = resolve(&layers.store, &connection.url)?;
            let parts = missing.is_empty().then(|| parse(&url)).flatten();
            Ok(ConnectionPlace {
                name: connection.name.clone(),
                label: connection.label.clone(),
                url: masked(&connection.url),
                database: parts
                    .as_ref()
                    .and_then(|parts| parts.database)
                    .map(|database| database.slug()),
                place: parts.as_ref().and_then(place_of),
                missing,
            })
        })
        .collect()
}

/// The connection `name`, its url as written and where each variable in it comes from.
pub fn read(
    root: &str,
    name: &str,
    environment: Option<&str>,
) -> Result<ConnectionDetail, PremanError> {
    let connections = load_connections(root)?;
    let connection = connections.named(name)?;
    let layers = layers(root, environment)?;
    Ok(ConnectionDetail {
        name: connection.name.clone(),
        label: connection.label.clone(),
        url: connection.url.clone(),
        variables: token_names(&connection.url)
            .iter()
            .map(|token| source(&layers, &layers.store, &URL_SCOPES, token))
            .collect(),
    })
}

/// Creates the connection, or replaces `previous` with it (a rename when the names differ).
pub fn save(
    root: &str,
    previous: Option<&str>,
    name: &str,
    url: &str,
    label: Option<&str>,
) -> Result<(), PremanError> {
    file::save_connection(
        root,
        previous,
        &Connection {
            name: name.to_owned(),
            url: url.to_owned(),
            label: label
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned),
        },
    )
}

/// A copy of `name` under a free name, which is the answer.
pub fn duplicate(root: &str, name: &str) -> Result<String, PremanError> {
    file::duplicate_connection(root, name)
}

pub fn delete(root: &str, name: &str) -> Result<(), PremanError> {
    file::delete_connection(root, name)
}

/// The url field a failure of `code` points at, and the variable that fills it in `url`.
/// Where the test went, password masked: the TLS facts read on their own row, so the query that
/// asked for them is left off.
fn where_reached(resolved: &str) -> String {
    parse(resolved).map_or_else(
        || masked(resolved),
        |mut parts| {
            parts.clear_params();
            parts.masked()
        },
    )
}

fn blamed(url: &str, code: Option<&str>, refused: bool) -> Option<(&'static str, String)> {
    let parts = parse(url)?;
    let credentials = code.is_some_and(|code| AUTH_CODES.iter().any(|auth| code.contains(auth)));
    let field = if credentials {
        ("password", &parts.password)
    } else if !refused {
        ("host", &parts.host)
    } else {
        return None;
    };
    token_name(field.1).map(|token| (field.0, token.to_owned()))
}

/// Connects once to `url` read in `environment`, with the driver a run uses, reads the server's
/// version and closes. Nothing else runs on the server.
pub fn test(
    root: &str,
    url: &str,
    environment: Option<&str>,
) -> Result<ConnectionTest, PremanError> {
    let connections = load_connections(root)?;
    let layers = layers(root, environment)?;
    let (resolved, missing) = resolve(&layers.store, url)?;
    if let Some(token) = missing.first() {
        let where_ = layers.env.as_ref().map_or_else(
            || "with no environment selected".to_owned(),
            |env| format!("in {}", env.name),
        );
        return Ok(ConnectionTest {
            ok: false,
            duration_ms: 0,
            server: None,
            reached: None,
            tls: None,
            message: Some(format!("{token} is not set {where_}")),
            detail: None,
            field: None,
            variable: Some(source(&layers, &layers.store, &URL_SCOPES, token)),
        });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            PremanError::new("could not start the connection test")
                .with_details([error.to_string()])
        })?;
    let outcome = runtime.block_on(preman_sql::probe(
        resolved.clone(),
        PathBuf::from(&connections.base_dir),
        TlsCertOptions::default(),
        TEST_TIMEOUT_MS,
        Box::pin(std::future::pending()),
    ));
    let reached = Some(where_reached(&resolved));
    Ok(match outcome.result {
        Ok(probe) => ConnectionTest {
            ok: true,
            duration_ms: outcome.duration_ms,
            server: Some(probe.server),
            reached,
            tls: probe.tls.as_ref().map(preman_sql::TlsFacts::describe),
            message: None,
            detail: None,
            field: None,
            variable: None,
        },
        Err(error) => {
            let refused = error.exit_code == Exit::Business;
            let detail = error.details.first().cloned();
            let blame = blamed(url, refused.then_some(detail.as_deref()).flatten(), refused);
            ConnectionTest {
                ok: false,
                duration_ms: outcome.duration_ms,
                server: None,
                reached,
                tls: None,
                message: Some(error.message),
                detail,
                field: blame.as_ref().map(|(field, _)| *field),
                variable: blame
                    .map(|(_, token)| source(&layers, &layers.store, &URL_SCOPES, &token)),
            }
        }
    })
}

/// The `connection` a request file names; a file that does not read names none.
fn connection_of(file: &str) -> Option<String> {
    let text = read_utf8(file).ok()?;
    parse_yaml(&text, Mode::Lenient)
        .ok()?
        .get(CONNECTION_FIELD)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The SQL requests that reach `name` in `environment`: by name, or through a variable that
/// resolves to it there, in the order the sidebar lists them.
pub fn used_by(
    root: &str,
    name: &str,
    environment: Option<&str>,
) -> Result<Vec<ConnectionUse>, PremanError> {
    let layers = layers(root, environment)?;
    let mut uses = Vec::new();
    for request in list_requests(&layers.ws)? {
        if request.kind != SQL_KIND {
            continue;
        }
        let Some(authored) = connection_of(&request.file_path) else {
            continue;
        };
        let through = if authored.trim() == name {
            None
        } else {
            let mut store = layers.store.clone();
            if let Some(collection) = request.ancestors.first() {
                store = store.with_scope(Scope::Collection, collection.variables.clone());
            }
            let (resolved, missing) = resolve(&store, &authored)?;
            if !missing.is_empty() || resolved.trim() != name {
                continue;
            }
            Some(token_names(&authored).join(", "))
        };
        let location = std::iter::once(request.collection.clone())
            .chain(request.folders.iter().cloned())
            .collect::<Vec<_>>()
            .join("/");
        uses.push(ConnectionUse {
            id: request.file,
            name: request.name,
            collection: request.collection,
            location,
            through,
        });
    }
    Ok(uses)
}

/// A password moved out of a url: the variable that holds it now, and the url naming it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedPassword {
    pub variable: String,
    pub url: String,
}

/// Writes the literal password of `url`, the url the tab of `name` holds, into the active
/// environment as `<name>Pw` and answers the url with `{{<name>Pw}}` in its place. The tab writes
/// the url back like any edit of it. Only a personal environment takes the password: a shared one
/// goes into git like the connections file (record 061).
pub fn move_password(
    root: &str,
    name: &str,
    url: &str,
    environment: Option<&str>,
) -> Result<MovedPassword, PremanError> {
    let layers = layers(root, environment)?;
    let Some(env) = layers.env.as_ref() else {
        return Err(
            PremanError::new("no environment is selected to take the password")
                .with_details(["select a personal environment, then move it"]),
        );
    };
    if !env.personal {
        return Err(PremanError::new(format!(
            "environment \"{}\" is shared, so it goes into git too",
            env.name
        ))
        .with_details(["select a personal environment, then move it"]));
    }
    if name.trim().is_empty() {
        return Err(PremanError::new("a connection needs a name")
            .with_details(["name it, then move its password"]));
    }
    let Some(mut parts) = parse(url) else {
        return Err(PremanError::new(format!(
            "the url of \"{name}\" has no password preman can read"
        ))
        .with_details(["write it as scheme://user:password@host:port/database"]));
    };
    if parts.password.is_empty() || !token_names(&parts.password).is_empty() {
        return Err(
            PremanError::new(format!("\"{name}\" has no password written in its url"))
                .with_details(["only a literal password moves"]),
        );
    }
    let variable = password_variable(name);
    save_environment_values(
        &env.file_path,
        &[(variable.clone(), escape(&parts.password))],
    )?;
    parts.password = format!("{{{{{variable}}}}}");
    Ok(MovedPassword {
        variable,
        url: parts.compose(),
    })
}

/// Where each `{{variable}}` of `url` takes its value in `environment`: the url a tab holds,
/// saved or not.
pub fn sources(
    root: &str,
    url: &str,
    environment: Option<&str>,
) -> Result<Vec<VariableSource>, PremanError> {
    let layers = layers(root, environment)?;
    Ok(token_names(url)
        .iter()
        .map(|token| source(&layers, &layers.store, &URL_SCOPES, token))
        .collect())
}
