//! What a front end asks about SQL requests outside a run (record 131): the connections a picker
//! lists, which database a request reaches in an environment, the brands a sidebar draws, and the
//! end of a transaction a run from the editor left open.

use std::collections::BTreeMap;

use preman_errors::PremanError;
use preman_sql::{Brand, Dialect, MASKED_PASSWORD, mask_password};
use preman_vars::interpolate::{interpolate, next_token};
use preman_vars::store::VariableStore;
use preman_workspace::connections::load_connections;
use preman_workspace::text::read_utf8;
use preman_yaml::Value;
use preman_yaml::parse::{Mode, parse};
use serde::Serialize;

use crate::catalog::{CatalogNode, Protocol};
use crate::variables::{reader_stores, scope_holding};

const CONNECTION_FIELD: &str = "connection";
const DYNAMIC_PREFIX: char = '$';

/// A connection of `.postman/connections.yaml`, its password masked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlConnectionInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Absent while the url's scheme comes from a variable the environment does not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialect: Option<&'static str>,
    /// The product the url reaches once the environment's values are in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brand: Option<&'static str>,
    /// As written, its password masked.
    pub url: String,
}

/// One `{{token}}` on the way from what a request names to the url it reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlHop {
    pub token: String,
    pub value: String,
    /// The layer that set it: `globals`, `collection` or `environment`.
    pub scope: &'static str,
}

/// Which database a SQL request reaches in an environment, read the way a run reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlTarget {
    /// The connection's name once every variable in it resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brand: Option<&'static str>,
    /// The resolved url, its password masked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub hops: Vec<SqlHop>,
    /// Variables no layer sets, so no database is known.
    pub missing: Vec<String>,
    /// Why no database is known when no unset variable is to blame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A text read in a store: what it became, the tokens that set it, and whether it is known.
struct Reading {
    text: String,
    hops: Vec<SqlHop>,
    missing: Vec<String>,
    /// A `{{$name}}` draws a new value on every run, so nothing it names can be shown ahead.
    dynamic: bool,
}

impl Reading {
    fn known(&self) -> bool {
        self.missing.is_empty() && !self.dynamic
    }
}

fn read_in(store: &VariableStore, text: &str) -> Result<Reading, PremanError> {
    let mut dynamic = false;
    let mut draw = |_: &str| -> Result<String, PremanError> {
        dynamic = true;
        Ok(String::new())
    };
    let result = interpolate(text, store, &mut Vec::new(), &mut draw)?;
    let mut hops: Vec<SqlHop> = Vec::new();
    let mut rest = text;
    while let Some((_, end, inner)) = next_token(rest) {
        let name = inner.trim();
        rest = &rest[end..];
        if name.starts_with(DYNAMIC_PREFIX) || hops.iter().any(|hop| hop.token == name) {
            continue;
        }
        if let (Some(value), Some(scope)) = (store.get(name), scope_holding(store, name)) {
            hops.push(SqlHop {
                token: name.to_owned(),
                value: value.to_owned(),
                scope,
            });
        }
    }
    Ok(Reading {
        text: result.text,
        hops,
        missing: result.missing,
        dynamic: dynamic || !result.unsupported.is_empty(),
    })
}

/// A url's hops as they may be shown: a token in the url's password is masked whole, and a value
/// that is itself a url has its own password masked.
fn mask_hops(authored_url: &str, hops: &mut [SqlHop]) {
    let masked = mask_password(authored_url);
    for hop in hops {
        hop.value = if masked.contains(&format!("{{{{{}}}}}", hop.token)) {
            mask_password(&hop.value)
        } else {
            MASKED_PASSWORD.to_owned()
        };
    }
}

/// Every connection the workspace at `root` names, in the file's order, each url read in
/// `environment` so the picker can name the product a `{{variable}}` url reaches.
pub fn list_connections(
    root: &str,
    environment: Option<&str>,
    at: Option<&str>,
) -> Result<Vec<SqlConnectionInfo>, PremanError> {
    let connections = load_connections(root)?;
    let store = reader_stores(root, environment, &[at.unwrap_or_default()])?
        .pop()
        .unwrap_or_default();
    connections
        .list
        .iter()
        .map(|connection| {
            let url = read_in(&store, &connection.url)?;
            Ok(SqlConnectionInfo {
                name: connection.name.clone(),
                label: connection.label.clone(),
                dialect: Dialect::of_url(&url.text).ok().map(Dialect::name),
                brand: url
                    .known()
                    .then(|| Brand::of_url(&url.text))
                    .flatten()
                    .map(Brand::slug),
                url: mask_password(&connection.url),
            })
        })
        .collect()
}

/// Which database the request at `at`, naming `connection`, reaches in `environment`.
pub fn target(
    root: &str,
    connection: &str,
    environment: Option<&str>,
    at: Option<&str>,
) -> Result<SqlTarget, PremanError> {
    let store = reader_stores(root, environment, &[at.unwrap_or_default()])?
        .pop()
        .unwrap_or_default();
    let connections = load_connections(root)?;
    target_in(&store, &connections, connection)
}

fn target_in(
    store: &VariableStore,
    connections: &preman_workspace::connections::Connections,
    authored: &str,
) -> Result<SqlTarget, PremanError> {
    let name = read_in(store, authored)?;
    let mut target = SqlTarget {
        hops: name.hops.clone(),
        missing: name.missing.clone(),
        ..SqlTarget::default()
    };
    if !name.known() || name.text.trim().is_empty() {
        return Ok(target);
    }
    let connection = match connections.named(&name.text) {
        Ok(connection) => connection,
        Err(error) => {
            target.connection = Some(name.text);
            target.problem = Some(error.message);
            return Ok(target);
        }
    };
    target.connection = Some(connection.name.clone());
    target.label = connection.label.clone();
    let url = read_in(store, &connection.url)?;
    let mut url_hops = url.hops.clone();
    mask_hops(&connection.url, &mut url_hops);
    target.hops.extend(url_hops);
    target.missing.extend(url.missing.iter().cloned());
    if !url.known() {
        return Ok(target);
    }
    target.url = Some(mask_password(&url.text));
    target.brand = Brand::of_url(&url.text).map(Brand::slug);
    if target.brand.is_none() {
        target.problem = Dialect::of_url(&url.text).err().map(|error| error.message);
    }
    Ok(target)
}

/// The brand each SQL request of `nodes` reaches in `environment`, keyed by node id; `None` where
/// no database is known ahead of a run.
pub fn brands(
    root: &str,
    nodes: &[CatalogNode],
    environment: Option<&str>,
) -> Result<BTreeMap<String, Option<&'static str>>, PremanError> {
    let requests: Vec<&CatalogNode> = nodes
        .iter()
        .filter(|node| node.protocol == Some(Protocol::Sql))
        .collect();
    if requests.is_empty() {
        return Ok(BTreeMap::new());
    }
    let connections = load_connections(root)?;
    let ats: Vec<&str> = requests.iter().map(|node| node.id.as_str()).collect();
    let stores = reader_stores(root, environment, &ats)?;
    let mut brands = BTreeMap::new();
    for (node, store) in requests.iter().zip(&stores) {
        let brand = connection_of(&node.file)
            .and_then(|authored| target_in(store, &connections, &authored).ok())
            .and_then(|target| target.brand);
        brands.insert(node.id.clone(), brand);
    }
    Ok(brands)
}

/// The `connection` a request file names; a file that does not read names none.
fn connection_of(file: &str) -> Option<String> {
    let text = read_utf8(file).ok()?;
    parse(&text, Mode::Lenient)
        .ok()?
        .get(CONNECTION_FIELD)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// `text` laid out for the database the request at `at`, naming `connection`, reaches in
/// `environment` (record 133). A target the engine cannot read is no reason to refuse: the query
/// is then read as standard SQL, which is SQLite's reading.
pub fn format_query(
    root: &str,
    text: &str,
    connection: &str,
    environment: Option<&str>,
    at: Option<&str>,
) -> Result<String, PremanError> {
    let brand = target(root, connection, environment, at)
        .ok()
        .and_then(|target| target.brand);
    format_for(text, brand)
}

/// `text` laid out for `brand`'s dialect, or as standard SQL when there is none.
pub fn format_for(text: &str, brand: Option<&str>) -> Result<String, PremanError> {
    let dialect = brand
        .and_then(Brand::of_slug)
        .map_or(Dialect::Sqlite, Dialect::of_brand);
    preman_sql::format::format(text, dialect)
}

/// Commits or rolls back the transaction `hold_id` holds; the answer is how it ended.
pub fn finish_transaction(hold_id: u64, commit: bool) -> Result<&'static str, PremanError> {
    Ok(preman_sql::finish_hold(hold_id, commit)?.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONNECTIONS: &str = "orders_db:\n  url: mysql://app:secret@db:3306/orders\n  label: Orders on QC\nshop:\n  url: sqlite:./shop.db\nwarehouse:\n  url: \"{{warehouseUrl}}\"\nlocked:\n  url: \"postgres://app:{{dbPassword}}@pg:5432/locked\"\nodd:\n  url: redis://cache:6379\n";

    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at(".postman")).expect("dot postman");
        std::fs::create_dir_all(at("postman/environments")).expect("environments");
        std::fs::write(at(".postman/resources.yaml"), "").expect("resources");
        std::fs::write(at(".postman/connections.yaml"), CONNECTIONS).expect("connections");
        std::fs::write(
            at("postman/environments/local.environment.yaml"),
            "name: local\nvalues:\n  - key: db\n    value: shop\n  - key: warehouseUrl\n    value: tidb://root@wh:4000/stock\n  - key: dbPassword\n    value: hunter2\n",
        )
        .expect("local");
        std::fs::write(
            at("postman/environments/staging.environment.yaml"),
            "name: staging\nvalues: []\n",
        )
        .expect("staging");
        dir
    }

    fn root(dir: &tempfile::TempDir) -> &str {
        dir.path().to_str().expect("utf-8 path")
    }

    #[test]
    fn given_connections_file_when_listed_then_passwords_are_masked_and_dialects_read() {
        let dir = workspace();
        let listed = list_connections(root(&dir), None, None).expect("listed");
        assert_eq!(listed.len(), 5);
        assert_eq!(listed[0].dialect, Some("mysql"));
        assert_eq!(listed[0].brand, Some("mysql"));
        assert_eq!(listed[0].url, "mysql://app:•••••@db:3306/orders");
        assert_eq!(listed[0].label.as_deref(), Some("Orders on QC"));
        assert_eq!(listed[2].dialect, None);
        assert_eq!(listed[2].brand, None);
        assert_eq!(listed[4].brand, None);
    }

    #[test]
    fn given_a_variable_url_when_listed_then_the_brand_comes_from_the_resolved_scheme() {
        let dir = workspace();
        let listed = list_connections(root(&dir), Some("local"), None).expect("listed");
        assert_eq!(listed[2].name, "warehouse");
        assert_eq!(listed[2].brand, Some("tidb"));
        assert_eq!(listed[2].dialect, Some("mysql"));
        assert_eq!(listed[2].url, "{{warehouseUrl}}");
    }

    #[test]
    fn given_a_connection_when_its_query_is_formatted_then_its_dialect_reads_it() {
        let dir = workspace();
        let query = "select id from t # why\nwhere id = 1";
        let mysql = format_query(root(&dir), query, "orders_db", None, None).expect("mysql");
        assert!(mysql.contains("# why"), "{mysql}");
        let unknown = format_query(root(&dir), "select 1 from t", "nowhere", None, None);
        assert_eq!(unknown.expect("standard"), "SELECT\n  1\nFROM\n  t");
    }

    #[test]
    fn given_a_plain_connection_when_targeted_then_the_scheme_names_the_brand() {
        let dir = workspace();
        let target = target(root(&dir), "orders_db", None, None).expect("target");
        assert_eq!(target.brand, Some("mysql"));
        assert_eq!(target.connection.as_deref(), Some("orders_db"));
        assert_eq!(
            target.url.as_deref(),
            Some("mysql://app:•••••@db:3306/orders")
        );
        assert!(target.hops.is_empty());
    }

    #[test]
    fn given_a_variable_connection_when_targeted_then_the_environment_names_the_brand() {
        let dir = workspace();
        let target = target(root(&dir), "{{db}}", Some("local"), None).expect("target");
        assert_eq!(target.brand, Some("sqlite"));
        assert_eq!(target.connection.as_deref(), Some("shop"));
        assert_eq!(
            target.hops,
            vec![SqlHop {
                token: "db".into(),
                value: "shop".into(),
                scope: "environment",
            }]
        );
    }

    #[test]
    fn given_an_unset_variable_when_targeted_then_missing_names_it() {
        let dir = workspace();
        let target = target(root(&dir), "{{db}}", Some("staging"), None).expect("target");
        assert_eq!(target.brand, None);
        assert_eq!(target.missing, vec!["db".to_owned()]);
        assert_eq!(target.connection, None);
    }

    #[test]
    fn given_a_dynamic_connection_when_targeted_then_no_brand_is_guessed() {
        let dir = workspace();
        let target = target(root(&dir), "{{$randomInt}}", Some("local"), None).expect("target");
        assert_eq!(target.brand, None);
        assert!(target.hops.is_empty());
        assert!(target.missing.is_empty());
    }

    #[test]
    fn given_a_password_variable_when_targeted_then_its_value_is_masked() {
        let dir = workspace();
        let target = target(root(&dir), "locked", Some("local"), None).expect("target");
        assert_eq!(target.brand, Some("postgres"));
        assert_eq!(target.hops[0].token, "dbPassword");
        assert_eq!(target.hops[0].value, MASKED_PASSWORD);
        assert_eq!(
            target.url.as_deref(),
            Some("postgres://app:•••••@pg:5432/locked")
        );
    }

    #[test]
    fn given_sql_requests_when_brands_are_asked_then_each_reads_its_environment() {
        let dir = workspace();
        let file = dir.path().join("Shop.request.yaml");
        std::fs::write(
            &file,
            "$kind: sql-request\nconnection: \"{{db}}\"\nquery: SELECT 1\n",
        )
        .expect("request");
        let node = CatalogNode {
            id: "Shop.request.yaml".into(),
            kind: crate::catalog::NodeKind::Request,
            name: "Shop".into(),
            file: file.to_str().expect("utf-8 path").into(),
            parent_id: None,
            depth: 1,
            order: 0.0,
            protocol: Some(Protocol::Sql),
            label: None,
            auth: None,
        };
        let nodes = [node];
        let local = brands(root(&dir), &nodes, Some("local")).expect("brands");
        assert_eq!(local.get("Shop.request.yaml"), Some(&Some("sqlite")));
        let staging = brands(root(&dir), &nodes, Some("staging")).expect("brands");
        assert_eq!(staging.get("Shop.request.yaml"), Some(&None));
    }

    #[test]
    fn given_an_unknown_scheme_or_name_when_targeted_then_no_brand_and_a_problem() {
        let dir = workspace();
        let odd = target(root(&dir), "odd", None, None).expect("target");
        assert_eq!(odd.brand, None);
        assert_eq!(odd.url.as_deref(), Some("redis://cache:6379"));
        assert!(odd.problem.is_some());
        let unknown = target(root(&dir), "nowhere", None, None).expect("target");
        assert_eq!(unknown.connection.as_deref(), Some("nowhere"));
        assert!(unknown.problem.is_some());
    }
}
