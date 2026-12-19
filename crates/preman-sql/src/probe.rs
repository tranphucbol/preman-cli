//! Testing a connection (record 134): connect once with the driver code a run uses, read the
//! server's version, close. No other statement runs, so a test cannot change anything.

use std::path::PathBuf;

use preman_errors::PremanError;
use preman_sql_url::Database;
use preman_tls::certs::TlsCertOptions;

use crate::bind::Bound;
use crate::{Cancel, Dialect, Query, Settings, Stop, WriteMode, mysql, postgres, sqlite};

/// How a TLS version is spelled by MySQL and Postgres (`TLSv1.3`), and how preman shows it.
const SERVER_TLS_PREFIX: &str = "TLSv";
const TLS_LABEL: &str = "TLS";

/// Whether the certificate the server showed was checked, and against what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CertCheck {
    NotChecked,
    /// The chain was checked against the trust store, the host name was not (`VERIFY_CA`).
    Chain,
    /// The chain and the host name both were.
    Host(String),
}

/// What the connection's TLS turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlsFacts {
    Off,
    On {
        /// `TLSv1.3` as the server reports it; `None` when the server would not say.
        version: Option<String>,
        check: CertCheck,
    },
}

impl TlsFacts {
    /// The line the test pane shows: `TLS 1.3, certificate matches orders-qc.db.internal`.
    pub fn describe(&self) -> String {
        match self {
            Self::Off => "Off".to_owned(),
            Self::On { version, check } => {
                let version = version.as_deref().map_or_else(
                    || TLS_LABEL.to_owned(),
                    |v| match v.strip_prefix(SERVER_TLS_PREFIX) {
                        Some(number) => format!("{TLS_LABEL} {number}"),
                        None => v.to_owned(),
                    },
                );
                let check = match check {
                    CertCheck::NotChecked => "certificate not checked".to_owned(),
                    CertCheck::Chain => "certificate chain checked, host not".to_owned(),
                    CertCheck::Host(host) => format!("certificate matches {host}"),
                };
                format!("{version}, {check}")
            }
        }
    }
}

/// A test that reached the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub dialect: Dialect,
    /// `MySQL 8.4.3`, `TiDB v8.5.1`, `Postgres 16.4`, `SQLite 3.46.0`.
    pub server: String,
    /// `None` for SQLite, which is a file.
    pub tls: Option<TlsFacts>,
}

/// A test's outcome and how long it took, failed or not.
#[derive(Debug)]
pub struct ProbeOutcome {
    pub duration_ms: u64,
    pub result: Result<Probe, PremanError>,
}

/// The label a server error's code line starts with before the server has said who it is.
pub(crate) fn engine_label(url: &str) -> &'static str {
    Database::of_url(url).map_or("MySQL", Database::label)
}

/// The host a verified certificate was matched against.
pub(crate) fn host_of(url: &str) -> String {
    preman_sql_url::parse(url)
        .map(|parts| parts.host)
        .unwrap_or_default()
}

/// Connects to `url` (resolved) once, reads the version and closes. `timeout_ms` bounds the whole
/// test; `cancel` resolving stops it.
pub async fn probe(
    url: String,
    base_dir: PathBuf,
    tls: TlsCertOptions,
    timeout_ms: u64,
    cancel: Cancel<'_>,
) -> ProbeOutcome {
    let mut stop = Stop::new(cancel, timeout_ms);
    let result = run(url, base_dir, tls, timeout_ms, &mut stop).await;
    ProbeOutcome {
        duration_ms: stop.elapsed_ms(),
        result,
    }
}

async fn run(
    url: String,
    base_dir: PathBuf,
    tls: TlsCertOptions,
    timeout_ms: u64,
    stop: &mut Stop<'_>,
) -> Result<Probe, PremanError> {
    let dialect = Dialect::of_url(&url)?;
    let query = Query {
        url,
        base_dir,
        bound: Bound {
            sql: String::new(),
            params: Vec::new(),
            uses: Vec::new(),
        },
        settings: Settings {
            timeout_ms,
            ..Settings::default()
        },
        write: WriteMode::ReadOnly,
        tls,
    };
    let (server, tls) = match dialect {
        Dialect::Mysql => mysql::probe(&query, stop).await?,
        Dialect::Postgres => postgres::probe(&query, stop).await?,
        Dialect::Sqlite => (sqlite::probe(&query)?, None),
    };
    Ok(Probe {
        dialect,
        server,
        tls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_tls_facts_when_described_then_the_pane_line_reads_naturally() {
        assert_eq!(TlsFacts::Off.describe(), "Off");
        assert_eq!(
            TlsFacts::On {
                version: Some("TLSv1.3".into()),
                check: CertCheck::Host("orders-qc.db.internal".into()),
            }
            .describe(),
            "TLS 1.3, certificate matches orders-qc.db.internal"
        );
        assert_eq!(
            TlsFacts::On {
                version: None,
                check: CertCheck::NotChecked,
            }
            .describe(),
            "TLS, certificate not checked"
        );
    }

    #[test]
    fn given_a_url_when_its_engine_is_named_then_the_scheme_decides() {
        assert_eq!(engine_label("tidb://h/db"), "TiDB");
        assert_eq!(engine_label("mysql://h/db"), "MySQL");
        assert_eq!(host_of("mysql://a:b@orders-qc:3306/x"), "orders-qc");
    }
}
