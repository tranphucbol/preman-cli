//! What the engine answers about the connections of `.postman/connections.yaml` (record 134),
//! mirroring `preman_api::connections`. The url's fields and their sync with the url are
//! `preman-sql-url`, re-exported here so the page splits and composes a url without a round trip.

use serde::{Deserialize, Serialize};

pub use preman_sql_url as url;

/// Where a `{{variable}}` takes its value from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableSource {
    pub token: String,
    /// `globals`, `collection` or `environment`; absent when no layer sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default)]
    pub personal: bool,
}

/// A connection read in an environment, for the sidebar and the picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionPlace {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// As written, the password masked.
    pub url: String,
    /// The resolved url's database: `mysql`, `mariadb`, `tidb`, `postgres` or `sqlite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// `host:port`, or a SQLite connection's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(default)]
    pub missing: Vec<String>,
}

/// One connection as its tab edits it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDetail {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// As written, password included: the tab writes it back and masks it itself.
    pub url: String,
    #[serde(default)]
    pub variables: Vec<VariableSource>,
}

/// What one test of a connection found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub ok: bool,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The line under the message: the server's code, or the cause of an unreachable server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The url field a failure points at when a variable fills it: `password`, `host`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<VariableSource>,
}

/// A SQL request that reaches a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionUse {
    pub id: String,
    pub name: String,
    pub collection: String,
    pub location: String,
    /// The variable it names the connection through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
}

/// A password moved into a personal environment: the variable that holds it, and the url naming it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedPassword {
    pub variable: String,
    pub url: String,
}
