//! A Confluent-compatible schema registry, read only: the schema a subject's latest version or an
//! id names. preman never registers a schema (record 124).

use preman_errors::{Exit, PremanError};
use preman_http::invoke::{HttpInvokeOptions, invoke_http};
use preman_tls::certs::TlsCertOptions;
use serde_json::Value;
use url::Url;

const GET: &str = "GET";
const SUBJECTS: &str = "subjects";
const VERSIONS: &str = "versions";
const LATEST: &str = "latest";
const SCHEMAS: &str = "schemas";
const IDS: &str = "ids";
/// A registry leaves `schemaType` out for Avro.
const AVRO_SCHEMA_TYPE: &str = "AVRO";

/// One schema as the registry holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrySchema {
    pub id: u32,
    pub schema: String,
}

/// Where the registry is and how to reach it.
pub struct Registry<'a> {
    pub url: &'a str,
    pub tls_certs: &'a TlsCertOptions,
    pub timeout_ms: u64,
}

impl Registry<'_> {
    /// The latest version of `subject`.
    pub async fn latest(&self, subject: &str) -> Result<RegistrySchema, PremanError> {
        let url = self.endpoint(&[SUBJECTS, subject, VERSIONS, LATEST])?;
        let body = self.get(url).await?;
        let id = body
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| u32::try_from(id).ok())
            .ok_or_else(|| malformed(&format!("subject \"{subject}\"")))?;
        Ok(RegistrySchema {
            id,
            schema: schema_text(&body, &format!("subject \"{subject}\""))?,
        })
    }

    /// The schema registered under `id`.
    pub async fn by_id(&self, id: u32) -> Result<RegistrySchema, PremanError> {
        let url = self.endpoint(&[SCHEMAS, IDS, &id.to_string()])?;
        let body = self.get(url).await?;
        Ok(RegistrySchema {
            id,
            schema: schema_text(&body, &format!("schema id {id}"))?,
        })
    }

    fn endpoint(&self, segments: &[&str]) -> Result<Url, PremanError> {
        let mut url = Url::parse(self.url.trim()).map_err(|error| {
            PremanError::new(format!(
                "the schema registry URL \"{}\" is not a URL: {error}",
                self.url
            ))
        })?;
        url.path_segments_mut()
            .map_err(|()| {
                PremanError::new(format!(
                    "the schema registry URL \"{}\" cannot have a path",
                    self.url
                ))
            })?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    async fn get(&self, url: Url) -> Result<Value, PremanError> {
        let shown = url.to_string();
        let result = invoke_http(HttpInvokeOptions {
            url,
            method: GET.to_owned(),
            headers: Vec::new(),
            body: None,
            timeout_ms: self.timeout_ms,
            jar: None,
            max_redirects: None,
            tls_certs: self.tls_certs,
            signal: None,
            stream: None,
            pool: None,
        })
        .await;
        if !result.message.is_empty() {
            return Err(PremanError::new(format!(
                "the schema registry could not be reached at {shown}"
            ))
            .with_details([result.message])
            .with_exit_code(Exit::Transport));
        }
        if !result.ok {
            return Err(PremanError::new(format!(
                "the schema registry answered {} {} for {shown}",
                result.status_code, result.status_message
            ))
            .with_details([result.body])
            .with_exit_code(Exit::Transport));
        }
        serde_json::from_str(&result.body).map_err(|error| {
            PremanError::new(format!(
                "the schema registry's answer for {shown} is not JSON: {error}"
            ))
            .with_exit_code(Exit::Transport)
        })
    }
}

fn schema_text(body: &Value, what: &str) -> Result<String, PremanError> {
    if let Some(kind) = body.get("schemaType").and_then(Value::as_str)
        && kind != AVRO_SCHEMA_TYPE
    {
        return Err(PremanError::new(format!(
            "the schema registry's {what} is a {kind} schema; preman encodes Avro values only"
        )));
    }
    body.get("schema")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| malformed(what))
}

fn malformed(what: &str) -> PremanError {
    PremanError::new(format!(
        "the schema registry's answer for {what} has no schema"
    ))
    .with_exit_code(Exit::Transport)
}
