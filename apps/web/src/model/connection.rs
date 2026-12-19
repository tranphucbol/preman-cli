//! A connection's tab as data (record 134): its id, the document it edits, the url split into the
//! fields the form shows and composed back, and every sentence the tab writes about it.
//!
//! The url is the one value: a field edit rewrites the url, and the fields are read from it.

use protocol::connection::url::{self, Database, MASKED_PASSWORD, Tls, UrlParts, token_name};
use protocol::connection::{ConnectionPlace, ConnectionTest, ConnectionUse, VariableSource};
use protocol::{DocumentKind, FieldEdit, NodeDocument, PathStep};
use serde_json::{Value, json};

/// A saved connection's tab: the prefix, then its name.
const TAB_PREFIX: &str = "connection:";
/// A connection not written yet: the prefix, then a counter.
const NEW_PREFIX: &str = "connection-new:";
pub const CONNECTIONS_FILE: &str = ".postman/connections.yaml";
pub const NEW_TITLE: &str = "New connection";
pub const NAME: &str = "name";
pub const LABEL: &str = "label";
pub const URL: &str = "url";
/// What the TLS select writes for each of its three choices.
pub const TLS_OFF: &str = "off";
pub const TLS_ENCRYPT: &str = "encrypt";
pub const TLS_VERIFY: &str = "verify";
const TLS_WRITTEN_PREFIX: &str = "written:";
const WORDS: [&str; 12] = [
    "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve",
];
/// How a request's place is written in the dialog and the Used by list.
const PATH_JOIN: &str = " / ";

/// The last test of a tab: the url and environment it ran with, and what it found once it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Tested {
    pub url: String,
    pub environment: Option<String>,
    /// `None` while it runs; `Err` when the engine could not run it at all.
    pub outcome: Option<Result<ConnectionTest, String>>,
}

pub fn tab_id(name: &str) -> String {
    format!("{TAB_PREFIX}{name}")
}

pub fn new_tab_id(counter: u32) -> String {
    format!("{NEW_PREFIX}{counter}")
}

pub fn is_new_tab(node_id: &str) -> bool {
    node_id.starts_with(NEW_PREFIX)
}

/// The entry as the YAML sub-tab shows it and the tab keeps it as its baseline.
pub fn document(node_id: &str, draft: &Draft) -> NodeDocument {
    NodeDocument {
        node_id: node_id.to_owned(),
        file: CONNECTIONS_FILE.to_owned(),
        kind: DocumentKind::Connection,
        text: yaml_of(draft),
        data: json!({ NAME: draft.name, LABEL: draft.label, URL: draft.url }),
    }
}

/// What a connection's tab holds: its name, label and url as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub label: String,
    pub url: String,
}

impl Draft {
    pub fn of(data: &Value) -> Self {
        let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        Self {
            name: text(NAME),
            label: text(LABEL),
            url: text(URL),
        }
    }

    pub fn parts(&self) -> Option<UrlParts> {
        url::parse(&self.url)
    }

    pub fn database(&self) -> Option<Database> {
        self.parts().and_then(|parts| parts.database)
    }
}

pub fn edit(key: &str, value: &str) -> FieldEdit {
    FieldEdit {
        path: vec![PathStep::Key(key.to_owned())],
        value: Some(Value::String(value.to_owned())),
    }
}

/// A scalar as `.postman/connections.yaml` holds it: quoted when plain YAML would read it as
/// something else.
fn scalar(value: &str) -> String {
    let plain = !value.is_empty()
        && !value.starts_with([
            '{', '[', '"', '\'', '&', '*', '!', '|', '>', '%', '@', '`', '#', ' ', '-', '?',
        ])
        && !value.contains(": ")
        && !value.contains(" #")
        && !value.ends_with([' ', ':']);
    if plain {
        value.to_owned()
    } else {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// The entry of one connection, as the file holds it.
pub fn yaml_of(draft: &Draft) -> String {
    let name = if draft.name.is_empty() {
        "\"\"".to_owned()
    } else {
        scalar(&draft.name)
    };
    let mut text = format!("{name}:\n  url: {}\n", scalar(&draft.url));
    if !draft.label.trim().is_empty() {
        text.push_str(&format!("  label: {}\n", scalar(draft.label.trim())));
    }
    text
}

/// A literal password: written into the url, not a `{{variable}}`.
pub fn literal_password(url: &str) -> bool {
    url::parse(url).is_some_and(|parts| !parts.password.is_empty() && url::token_names(&parts.password).is_empty())
}

/// The url as the bar shows it: a literal password masked.
pub fn shown_url(text: &str) -> String {
    if literal_password(text) {
        url::masked(text)
    } else {
        text.to_owned()
    }
}

/// What the bar's field committed, the literal password the mask stood for put back.
pub fn typed_url(typed: &str, current: &str) -> String {
    let (Some(mut parts), Some(before)) = (url::parse(typed), url::parse(current)) else {
        return typed.to_owned();
    };
    if parts.password != MASKED_PASSWORD {
        return typed.to_owned();
    }
    parts.password = before.password;
    parts.compose()
}

/// One field of the form that is a span of the url.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Host,
    Port,
    User,
    Password,
    Database,
    Schema,
    File,
}

impl Part {
    /// The order a change is named in: the password first, it is what a test most often fails on.
    const ALL: [Part; 7] = [
        Part::Password,
        Part::Host,
        Part::Port,
        Part::User,
        Part::Database,
        Part::Schema,
        Part::File,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Host => "Host",
            Part::Port => "Port",
            Part::User => "User",
            Part::Password => "Password",
            Part::Database => "Database",
            Part::Schema => "Schema",
            Part::File => "File",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Part::Host => "connection-host",
            Part::Port => "connection-port",
            Part::User => "connection-user",
            Part::Password => "connection-password",
            Part::Database => "connection-database",
            Part::Schema => "connection-schema",
            Part::File => "connection-file",
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Part::Host => "host",
            Part::Port => "port",
            Part::User => "user",
            Part::Password => "password",
            Part::Database => "database",
            Part::Schema => "schema",
            Part::File => "file",
        }
    }

    pub fn get(self, parts: &UrlParts) -> String {
        match self {
            Part::Host => parts.host.clone(),
            Part::Port => parts.port.clone(),
            Part::User => parts.user.clone(),
            Part::Password => parts.password.clone(),
            Part::Database => parts.name.clone(),
            Part::Schema => parts.param(url::SCHEMA_PARAM).unwrap_or_default().to_owned(),
            Part::File => parts.file.clone(),
        }
    }

    fn set(self, parts: &mut UrlParts, value: &str) {
        let value = value.to_owned();
        match self {
            Part::Host => parts.host = value,
            Part::Port => parts.port = value,
            Part::User => parts.user = value,
            Part::Password => parts.password = value,
            Part::Database => parts.name = value,
            Part::Schema => parts.set_param(
                url::SCHEMA_PARAM,
                Some(value.as_str()).filter(|value| !value.is_empty()),
            ),
            Part::File => parts.file = value,
        }
    }
}

/// The url with one field set; `None` when the url has no fields to set.
pub fn with_part(text: &str, part: Part, value: &str) -> Option<String> {
    let mut parts = url::parse(text)?;
    if part == Part::Password && value == MASKED_PASSWORD {
        return Some(text.to_owned());
    }
    part.set(&mut parts, value);
    Some(parts.compose())
}

/// The url for another database: the scheme rewritten and the default port set. An empty or
/// unreadable url starts afresh.
pub fn with_database(text: &str, database: Database) -> String {
    match url::parse(text) {
        Some(mut parts) => {
            parts.set_database(database);
            parts.compose()
        }
        None => UrlParts::for_database(database).compose(),
    }
}

/// The TLS select's value for what the url says.
pub fn tls_value(tls: &Tls) -> String {
    match tls {
        Tls::Off => TLS_OFF.to_owned(),
        Tls::Encrypt => TLS_ENCRYPT.to_owned(),
        Tls::VerifyIdentity => TLS_VERIFY.to_owned(),
        Tls::Written(written) => format!("{TLS_WRITTEN_PREFIX}{written}"),
    }
}

/// The url with the select's choice written as `ssl-mode=` or `sslmode=`.
pub fn with_tls(text: &str, value: &str) -> Option<String> {
    let tls = match value {
        TLS_OFF => Tls::Off,
        TLS_ENCRYPT => Tls::Encrypt,
        TLS_VERIFY => Tls::VerifyIdentity,
        written => Tls::Written(written.strip_prefix(TLS_WRITTEN_PREFIX).unwrap_or(written).to_owned()),
    };
    let mut parts = url::parse(text)?;
    parts.set_tls(&tls);
    Some(parts.compose())
}

/// A mode the three choices do not name, as written; Postgres without `sslmode` uses TLS when the
/// server offers it.
pub fn tls_written_label(written: &str) -> String {
    if written.is_empty() {
        "When offered".to_owned()
    } else {
        written.to_owned()
    }
}

/// What changed since the url last tested, as the test pane names it.
pub fn changed_since(tested: &str, current: &str) -> Option<&'static str> {
    if tested == current {
        return None;
    }
    let (Some(before), Some(after)) = (url::parse(tested), url::parse(current)) else {
        return Some("connection string");
    };
    if before.database != after.database {
        return Some("database");
    }
    if before.tls() != after.tls() {
        return Some("TLS");
    }
    Some(
        Part::ALL
            .into_iter()
            .find(|part| part.get(&before) != part.get(&after))
            .map_or("connection string", Part::noun),
    )
}

pub fn not_tested_since(changed: &str) -> String {
    format!("Not tested since the {changed} changed.")
}

/// `Three` for 3: a count at the start of a sentence, in words while it is short.
pub fn count_words(count: usize) -> String {
    match count.checked_sub(1).and_then(|at| WORDS.get(at)) {
        Some(word) => (*word).to_owned(),
        None => count.to_string(),
    }
}

/// The delete dialog's body; `None` when no request names it.
pub fn delete_body(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("One request names it. It stops running until it names another connection.".to_owned()),
        _ => Some(format!(
            "{} requests name it. They stop running until they name another connection.",
            count_words(count)
        )),
    }
}

/// `shop / Orders By Merchant`: where a request lives, then its name.
pub fn use_path(used: &ConnectionUse) -> String {
    used.location
        .split('/')
        .filter(|segment| !segment.is_empty())
        .chain(std::iter::once(used.name.as_str()))
        .collect::<Vec<_>>()
        .join(PATH_JOIN)
}

/// Where a request lives, its own name left off, as the Used by list's right column shows it.
pub fn use_location(used: &ConnectionUse) -> String {
    used.location.split('/').collect::<Vec<_>>().join(PATH_JOIN)
}

/// The variable the requests that reach the connection through one name it by, for the note
/// under the Used by list.
pub fn uses_through(uses: &[ConnectionUse]) -> Option<String> {
    uses.iter().find_map(|used| used.through.clone())
}

/// `in QC`, or how a value reads with no environment selected.
pub fn in_environment(environment: Option<&str>) -> String {
    match environment {
        Some(environment) => format!("in {environment}"),
        None => "with no environment selected".to_owned(),
    }
}

/// Where a variable's value comes from, as the line under a field says it.
pub fn source_note(source: &VariableSource, environment: Option<&str>) -> (String, bool) {
    match (source.scope.as_deref(), source.environment.as_deref()) {
        (Some("environment"), Some(name)) if source.personal => {
            (format!("From your personal environment for {name}"), false)
        }
        (Some("environment"), Some(name)) => (format!("From the {name} environment"), false),
        (Some("globals"), _) => ("From globals".to_owned(), false),
        (Some("collection"), _) => ("From the collection".to_owned(), false),
        _ => (format!("Not set {}", in_environment(environment)), true),
    }
}

/// The end of the failure's sentence: where the variable that fills the failing field comes from.
pub fn source_phrase(source: &VariableSource, environment: Option<&str>) -> String {
    match (source.scope.as_deref(), source.environment.as_deref()) {
        (Some("environment"), Some(name)) if source.personal => format!("from your personal environment for {name}"),
        (Some("environment"), Some(name)) => format!("from the {name} environment"),
        (Some("globals"), _) => "from globals".to_owned(),
        (Some("collection"), _) => "from the collection".to_owned(),
        _ => format!("which is not set {}", in_environment(environment)),
    }
}

/// The sidebar row's meta: only when the url does not resolve in the active environment.
pub fn place_meta(place: &ConnectionPlace, environment: Option<&str>) -> Option<String> {
    if place.missing.is_empty() {
        return None;
    }
    Some(match environment {
        Some(environment) => format!("not set in {environment}"),
        None => "not set".to_owned(),
    })
}

/// The picker row's right column: where it reaches, or why it reaches nowhere.
pub fn place_reach(place: &ConnectionPlace, environment: Option<&str>) -> Result<String, String> {
    match (place.missing.first(), &place.place) {
        (Some(token), _) => Err(format!("{token} is not set {}", in_environment(environment))),
        (None, Some(reach)) => Ok(reach.clone()),
        (None, None) => Err("No host in its url".to_owned()),
    }
}

/// The port a database listens on by default, as the database menu shows it.
pub fn default_port_label(database: Database) -> String {
    database
        .default_port()
        .map_or_else(|| "file".to_owned(), |port| port.to_string())
}

/// The password field's variable, when the password is one.
pub fn password_token(parts: &UrlParts) -> Option<&str> {
    token_name(&parts.password)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDERS: &str = "mysql://app:{{ordersPw}}@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY";

    fn source(scope: Option<&str>, environment: Option<&str>, personal: bool) -> VariableSource {
        VariableSource {
            token: "ordersPw".to_owned(),
            scope: scope.map(str::to_owned),
            environment: environment.map(str::to_owned),
            personal,
        }
    }

    #[test]
    fn given_a_literal_password_when_shown_then_it_is_masked_and_a_commit_keeps_it() {
        let written = "mysql://app:s3cret@db:3306/orders";
        let shown = shown_url(written);
        assert_eq!(shown, "mysql://app:•••••@db:3306/orders");
        assert_eq!(
            typed_url(&shown.replace("db:", "db2:"), written),
            "mysql://app:s3cret@db2:3306/orders"
        );
        assert_eq!(shown_url(ORDERS), ORDERS);
    }

    #[test]
    fn given_a_field_edit_when_applied_then_only_its_span_of_the_url_changes() {
        let edited = with_part(ORDERS, Part::Host, "orders-perf.db.internal").unwrap_or_default();
        assert_eq!(edited, ORDERS.replace("orders-qc", "orders-perf"));
        assert_eq!(
            with_part(ORDERS, Part::Password, MASKED_PASSWORD).as_deref(),
            Some(ORDERS)
        );
        assert_eq!(with_part("{{mysqlUrl}}", Part::Host, "x"), None);
    }

    #[test]
    fn given_a_database_picked_when_the_url_is_empty_then_it_starts_with_the_default_port() {
        assert_eq!(with_database("", Database::Tidb), "tidb://:4000");
        assert_eq!(
            with_database("mysql://app@db:3306/orders", Database::Postgres),
            "postgres://app@db:5432/orders?sslmode=disable",
            "MySQL without ssl-mode is off, which Postgres has to say"
        );
    }

    #[test]
    fn given_tls_chosen_when_written_then_each_dialect_spells_its_own_parameter() {
        assert_eq!(
            with_tls("mysql://app@db:3306/orders", TLS_ENCRYPT).as_deref(),
            Some("mysql://app@db:3306/orders?ssl-mode=REQUIRED")
        );
        assert_eq!(
            with_tls("postgres://app@db:5432/orders", TLS_VERIFY).as_deref(),
            Some("postgres://app@db:5432/orders?sslmode=verify-full")
        );
        let tls = url::parse(ORDERS).map(|parts| parts.tls()).unwrap_or(Tls::Off);
        assert_eq!(tls_value(&tls), TLS_VERIFY);
    }

    #[test]
    fn given_a_url_edited_after_a_test_when_compared_then_the_changed_field_is_named() {
        let changed = ORDERS.replace("{{ordersPw}}", "hunter2");
        assert_eq!(changed_since(ORDERS, &changed), Some("password"));
        assert_eq!(changed_since(ORDERS, &ORDERS.replace("3306", "3307")), Some("port"));
        assert_eq!(changed_since(ORDERS, ORDERS), None);
        assert_eq!(not_tested_since("password"), "Not tested since the password changed.");
    }

    #[test]
    fn given_requests_naming_it_when_deleting_then_the_count_reads_in_words() {
        assert_eq!(delete_body(0), None);
        assert_eq!(
            delete_body(3).as_deref(),
            Some("Three requests name it. They stop running until they name another connection.")
        );
        assert_eq!(count_words(13), "13");
    }

    #[test]
    fn given_a_variable_when_its_layer_is_named_then_the_note_says_where() {
        let personal = source(Some("environment"), Some("QC"), true);
        assert_eq!(
            source_note(&personal, Some("QC")),
            ("From your personal environment for QC".to_owned(), false)
        );
        assert_eq!(
            source_phrase(&personal, Some("QC")),
            "from your personal environment for QC"
        );
        let unset = source(None, None, false);
        assert_eq!(source_note(&unset, Some("QC")), ("Not set in QC".to_owned(), true));
    }

    #[test]
    fn given_an_unresolved_url_when_placed_then_the_sidebar_and_picker_say_why() {
        let place = ConnectionPlace {
            name: "perf_db".to_owned(),
            label: None,
            url: "{{perfUrl}}".to_owned(),
            database: None,
            place: None,
            missing: vec!["perfUrl".to_owned()],
        };
        assert_eq!(place_meta(&place, Some("QC")).as_deref(), Some("not set in QC"));
        assert_eq!(
            place_reach(&place, Some("QC")),
            Err("perfUrl is not set in QC".to_owned())
        );
    }

    #[test]
    fn given_a_draft_when_shown_as_yaml_then_a_token_url_is_quoted() {
        let draft = Draft {
            name: "mysql".to_owned(),
            label: String::new(),
            url: "{{mysqlUrl}}".to_owned(),
        };
        assert_eq!(yaml_of(&draft), "mysql:\n  url: \"{{mysqlUrl}}\"\n");
        assert!(!is_new_tab(&tab_id("orders_db")));
        assert!(is_new_tab(&new_tab_id(1)));
    }
}
