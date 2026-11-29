//! The typed Rust API of `tls/certs.ts`: what the workspace, the runner and the transports hold.
//!
//! [`resolve_tls_certs`] goes through the same [`resolve`](crate::resolve::resolve) the recorded
//! cases replay against, so the layering, the blame messages and the usability check have one
//! implementation.

use preman_errors::PremanError;
use serde_json::{Map, Value};

use crate::resolve::{
    KeyForm, TlsError, failure_hints as hints, pem_certificates, pem_private_key, resolve,
};

/// Certificate material as the user spelled it: paths, a passphrase, newman's `-k` switch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TlsCertInput {
    pub extra_ca_certs: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
    pub client_passphrase: Option<String>,
    pub insecure: Option<bool>,
}

/// One source of certificate input, with the directory its paths are relative to (`TlsCertLayer`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TlsCertLayer {
    /// Shown to the user when a value has to be blamed, e.g. `--ssl-*`.
    pub label: String,
    pub base_dir: String,
    pub input: TlsCertInput,
}

/// Certificate material after resolution: file contents, not paths (`TlsCertOptions`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TlsCertOptions {
    pub extra_ca_certs: Option<Vec<u8>>,
    pub client_cert: Option<Vec<u8>>,
    pub client_key: Option<Vec<u8>>,
    pub client_passphrase: Option<String>,
    pub insecure: bool,
    /// Field name -> the absolute path each buffer was read from.
    pub paths: Vec<(String, String)>,
    /// Field name -> where it came from, for `--verbose`.
    pub sources: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

impl TlsCertOptions {
    /// True when the user asked for anything that changes the default TLS behaviour
    /// (`hasCertMaterial`).
    pub fn has_cert_material(&self) -> bool {
        self.extra_ca_certs.is_some() || self.client_cert.is_some() || self.insecure
    }

    /// The certificates `--ssl-extra-ca-certs` adds to the default roots, as DER.
    pub fn extra_roots(&self) -> Vec<Vec<u8>> {
        self.extra_ca_certs
            .as_deref()
            .map(pem_certificates)
            .unwrap_or_default()
    }

    /// The client certificate chain (leaf first) and its decrypted private key, when one was given.
    /// A lone `--ssl-client-cert` may be a combined PEM holding both halves.
    pub fn client_identity(&self) -> Result<Option<ClientIdentity>, String> {
        let Some(cert) = &self.client_cert else {
            return Ok(None);
        };
        let key = self.client_key.as_deref().unwrap_or(cert);
        let (form, key) = pem_private_key(key, self.client_passphrase.as_deref())?;
        Ok(Some(ClientIdentity {
            chain: pem_certificates(cert),
            form,
            key,
        }))
    }
}

/// A client certificate chain and its private key, ready for a TLS stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    pub chain: Vec<Vec<u8>>,
    pub form: KeyForm,
    pub key: Vec<u8>,
}

fn input_json(input: &TlsCertInput) -> Value {
    let mut out = Map::new();
    let fields = [
        ("extraCaCerts", &input.extra_ca_certs),
        ("clientCert", &input.client_cert),
        ("clientKey", &input.client_key),
        ("clientPassphrase", &input.client_passphrase),
    ];
    for (name, value) in fields {
        if let Some(value) = value {
            out.insert(name.to_owned(), Value::String(value.clone()));
        }
    }
    if let Some(insecure) = input.insecure {
        out.insert("insecure".to_owned(), Value::Bool(insecure));
    }
    Value::Object(out)
}

fn buffer(value: Option<&Value>) -> Option<Vec<u8>> {
    let bytes = value?.get("$buffer")?.as_array()?; // recorded-literal: the bindings' marker for a Node Buffer
    Some(
        bytes
            .iter()
            .filter_map(Value::as_u64)
            .filter_map(|b| u8::try_from(b).ok())
            .collect(),
    )
}

fn pairs(value: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect()
}

/// `resolveTlsCerts`: layers are highest-precedence first, and the first layer that sets a field
/// wins outright.
pub fn resolve_tls_certs(layers: &[TlsCertLayer]) -> Result<TlsCertOptions, PremanError> {
    let layers: Vec<Value> = layers
        .iter()
        .map(|layer| {
            let mut out = Map::new();
            out.insert("label".to_owned(), Value::String(layer.label.clone()));
            out.insert("baseDir".to_owned(), Value::String(layer.base_dir.clone()));
            out.insert("input".to_owned(), input_json(&layer.input));
            Value::Object(out)
        })
        .collect();
    let resolved = resolve(&Value::Array(layers)).map_err(|error| match error {
        TlsError::Preman(e) => e,
        TlsError::Js(message) => PremanError::new(message),
    })?;
    let text = |name: &str| {
        resolved
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Ok(TlsCertOptions {
        extra_ca_certs: buffer(resolved.get("extraCaCerts")),
        client_cert: buffer(resolved.get("clientCert")),
        client_key: buffer(resolved.get("clientKey")),
        client_passphrase: text("clientPassphrase"),
        insecure: resolved.get("insecure") == Some(&Value::Bool(true)),
        paths: pairs(resolved.get("paths")),
        sources: pairs(resolved.get("sources")),
        warnings: resolved
            .get("warnings")
            .and_then(Value::as_array)
            .map(|w| {
                w.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// `emptyTlsCerts`: a resolved set with nothing in it.
pub fn empty_tls_certs() -> TlsCertOptions {
    TlsCertOptions::default()
}

/// `tlsFailureHints` for a Rust caller holding the parts: the OpenSSL-style `code`, the message
/// and the hostname `reason`.
pub fn failure_hints(code: Option<&str>, text: &str, reason: Option<&str>) -> Vec<String> {
    hints(code, text, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn testdata(name: &str) -> String {
        format!(
            "{}/../preman-tls/testdata/{name}",
            env!("CARGO_MANIFEST_DIR")
        )
    }

    #[test]
    fn given_no_layers_when_resolved_then_the_set_is_empty() {
        assert_eq!(resolve_tls_certs(&[]).ok(), Some(empty_tls_certs()));
        assert!(!empty_tls_certs().has_cert_material());
    }

    #[test]
    fn given_a_key_without_a_cert_when_resolved_then_the_preman_error_names_both_flags() {
        let layer = TlsCertLayer {
            label: "--ssl-*".into(),
            base_dir: "/".into(),
            input: TlsCertInput {
                client_key: Some(testdata("ca-chain.crt")),
                ..TlsCertInput::default()
            },
        };
        let error = resolve_tls_certs(&[layer]).err().map(|e| e.message);
        assert_eq!(
            error.as_deref(),
            Some("--ssl-client-key needs --ssl-client-cert")
        );
    }

    #[test]
    fn given_a_ca_bundle_when_resolved_then_its_certificates_are_extra_roots() {
        let layer = TlsCertLayer {
            label: "--ssl-*".into(),
            base_dir: "/".into(),
            input: TlsCertInput {
                extra_ca_certs: Some(testdata("ca-chain.crt")),
                ..TlsCertInput::default()
            },
        };
        let resolved = resolve_tls_certs(&[layer]).ok();
        let roots = resolved
            .as_ref()
            .map(TlsCertOptions::extra_roots)
            .unwrap_or_default();
        assert!(!roots.is_empty());
        assert_eq!(resolved.map(|r| r.sources.len()), Some(1));
    }
}
