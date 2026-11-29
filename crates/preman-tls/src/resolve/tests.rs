//! Tests for the port of `packages/core/src/tls/`, ported from `test/tls.test.ts`.

use super::*;

/// Port of `resolveTlsCerts` (`packages/core/src/tls/certs.ts:103`).
fn resolve_tls_certs(layers: Value) -> Result<Value, String> {
    Ok(resolve(&layers)?)
}

/// Port of `emptyTlsCerts` (`packages/core/src/tls/certs.ts:189`).
fn empty_tls_certs() -> Result<Value, String> {
    resolve_tls_certs(Value::Array(Vec::new()))
}

/// Port of `tlsFailureHints` (`packages/core/src/tls/certs.ts:270`). Across the bindings an
/// `Error` arrives without its non-enumerable `message`, so only a string cause has text here;
/// Rust callers holding the parts call `failure_hints`.
fn tls_failure_hints(cause: Value) -> Result<Vec<String>, String> {
    let text = js::string_units(&cause)
        .map(|u| String::from_utf16_lossy(&u))
        .unwrap_or_default();
    let field = |name: &str| {
        cause
            .as_object()
            .and_then(|o| o.get(name))
            .and_then(Value::as_str)
    };
    Ok(failure_hints(field("code"), &text, field("reason")))
}

const CLI_LABEL: &str = "--ssl-*";
const CONFIG_LABEL: &str = ".postman/preman.yaml"; // recorded-literal: an input or message from test/tls.test.ts

fn ssl_dir() -> String {
    format!("{}/../../tests/fixtures/ssl", env!("CARGO_MANIFEST_DIR"))
}

fn data_dir() -> String {
    format!("{}/testdata", env!("CARGO_MANIFEST_DIR"))
}

fn cli_layer(input: Value) -> Value {
    json!({ "label": CLI_LABEL, "baseDir": ssl_dir(), "input": input })
}

fn resolved(layers: Value) -> Result<Value, String> {
    resolve(&layers).map_err(String::from)
}

fn read(dir: &str, name: &str) -> Vec<u8> {
    std::fs::read(format!("{dir}/{name}")).unwrap_or_default()
}

fn pair(dir: &str, cert: &str, key: &str, passphrase: Option<&str>) -> Result<(), String> {
    let passphrase = passphrase.map(|p| Value::String(p.to_owned()));
    usable(&read(dir, cert), &read(dir, key), passphrase.as_ref())
}

#[test]
fn given_no_layers_when_resolving_tls_certs_then_every_field_is_undefined() {
    let certs = resolved(json!([])).unwrap_or_default();
    for field in [
        "extraCaCerts",
        "clientCert",
        "clientKey",
        "clientPassphrase",
    ] {
        assert!(js::is_undefined(&certs[field]), "{field}");
    }
    assert_eq!(certs["insecure"], json!(false));
    assert_eq!(certs["sources"], json!({}));
    assert_eq!(certs["warnings"], json!([]));
    assert_eq!(empty_tls_certs(), Ok(certs));
}

#[test]
fn given_cli_and_config_layers_when_resolving_then_the_cli_layer_wins() {
    let config = json!({ "label": CONFIG_LABEL, "baseDir": ssl_dir(), "input": { "extraCaCerts": "other-ca.crt" } }); // recorded-literal: an input or message from test/tls.test.ts
    let certs = resolved(json!([
        cli_layer(json!({ "extraCaCerts": "ca.crt" })),
        config
    ]))
    .unwrap_or_default(); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(
        certs["extraCaCerts"],
        json!({ "$buffer": read(&ssl_dir(), "ca.crt") })
    ); // recorded-literal: an input or message from test/tls.test.ts
    assert!(
        certs["sources"]["extraCaCerts"]
            .as_str()
            .is_some_and(|s| s.contains(CLI_LABEL))
    );
}

#[test]
fn given_config_relative_path_when_resolving_then_it_is_relative_to_dot_postman() {
    let layer = json!({ "label": CONFIG_LABEL, "baseDir": format!("{}/./x/..", ssl_dir()), "input": { "extraCaCerts": "ca.crt" } }); // recorded-literal: an input or message from test/tls.test.ts
    let certs = resolved(json!([layer])).unwrap_or_default();
    let path = std::fs::canonicalize(format!("{}/ca.crt", ssl_dir())).unwrap_or_default();
    let real_dir = std::fs::canonicalize(ssl_dir()).unwrap_or_default();
    let shown = certs["sources"]["extraCaCerts"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(shown.starts_with(&format!("{CONFIG_LABEL} (/")) && shown.ends_with("/ca.crt)"));
    assert!(path.starts_with(real_dir) && !shown.contains("/./") && !shown.contains("/x/"));
}

#[test]
fn given_missing_cert_path_when_resolving_then_preman_error_names_the_flag_and_path() {
    let result = resolve(&json!([cli_layer(json!({ "extraCaCerts": "nope.crt" }))])); // recorded-literal: an input or message from test/tls.test.ts
    assert!(matches!(result, Err(TlsError::Preman(_))));
    let Err(TlsError::Preman(error)) = result else {
        return;
    };
    assert_eq!(error.exit_code, preman_errors::Exit::Cli);
    assert!(error.message.contains("--ssl-extra-ca-certs"));
    assert!(error.details.join("\n").contains(&format!(
        "{}/nope.crt",
        ssl_dir().replace("/crates/preman-tls/../..", "")
    )));
    assert!(error.details.join("\n").contains("ENOENT"));
}

#[test]
fn given_client_cert_without_key_when_resolving_then_the_cert_buffer_is_used_as_the_key() {
    let certs = resolved(json!([cli_layer(
        json!({ "clientCert": "client-combined.pem" })
    )]))
    .unwrap_or_default(); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(
        certs["clientCert"],
        json!({ "$buffer": read(&ssl_dir(), "client-combined.pem") })
    ); // recorded-literal: an input or message from test/tls.test.ts
    assert!(js::is_undefined(&certs["clientKey"]));
    assert!(resolved(json!([cli_layer(json!({ "clientCert": "client.crt" }))])).is_err()); // recorded-literal: an input or message from test/tls.test.ts
}

#[test]
fn given_client_key_without_cert_when_resolving_then_preman_error() {
    let error = resolved(json!([cli_layer(json!({ "clientKey": "client.key" }))])); // recorded-literal: an input or message from test/tls.test.ts
    assert!(
        error.is_err_and(|e| e == format!("{} needs {}", flag("clientKey"), flag("clientCert")))
    );
}

#[test]
fn given_passphrase_without_key_when_resolving_then_warning_not_error() {
    let certs =
        resolved(json!([cli_layer(json!({ "clientPassphrase": "secret" }))])).unwrap_or_default(); // recorded-literal: an input or message from test/tls.test.ts
    let warnings = certs["warnings"].as_array().cloned().unwrap_or_default();
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .as_str()
            .is_some_and(|w| w.contains("--ssl-client-passphrase"))
    );
}

#[test]
fn given_untrusted_chain_error_when_building_hints_then_the_extra_ca_flag_is_suggested() {
    let from_http = failure_hints(Some("SELF_SIGNED_CERT_IN_CHAIN"), "self signed", None);
    let from_grpc = failure_hints(
        None,
        "Handshake failed with fatal error SELF_SIGNED_CERT_IN_CHAIN",
        None,
    ); // recorded-literal: an input or message from test/tls.test.ts
    assert!(from_http[0].contains("--ssl-extra-ca-certs"));
    assert_eq!(from_grpc, from_http);
    assert!(failure_hints(None, "connection refused", None).is_empty()); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(
        tls_failure_hints(json!("connection refused")),
        Ok(Vec::new())
    ); // recorded-literal: an input or message from test/tls.test.ts
}

#[test]
fn given_hostname_mismatch_error_when_building_hints_then_the_host_and_cert_name_are_echoed() {
    let reason = "Host: 127.0.0.1. is not in the cert's altnames: DNS:wrong.example";
    let hints = failure_hints(Some(HOSTNAME_MISMATCH_CODE), reason, Some(reason));
    assert_eq!(hints.len(), 1);
    assert!(hints[0].contains("127.0.0.1") && hints[0].contains("wrong.example"));
    assert_eq!(
        tls_failure_hints(json!({ "code": HOSTNAME_MISMATCH_CODE, "reason": reason })),
        Ok(hints)
    );
}

#[test]
fn given_matching_pairs_when_checking_then_usable() {
    let (ssl, data) = (ssl_dir(), data_dir());
    assert_eq!(pair(&ssl, "client.crt", "client.key", None), Ok(())); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(
        pair(
            &ssl,
            "client.crt",
            "client-encrypted.key",
            Some("preman-test")
        ),
        Ok(())
    ); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(pair(&data, "ec.crt", "ec-sec1-nopub.key", None), Ok(())); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(pair(&data, "ec521.crt", "ec521.key", None), Ok(())); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(pair(&data, "ec.crt", "ed25519.key", None), Ok(())); // recorded-literal: an input or message from test/tls.test.ts
}

#[test]
fn given_unusable_material_when_checking_then_refused() {
    let (ssl, data) = (ssl_dir(), data_dir());
    assert!(pair(&ssl, "client.crt", "server.key", None).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(pair(&ssl, "client.crt", "client-encrypted.key", None).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(pair(&ssl, "client.crt", "client-encrypted.key", Some("wrong")).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(pair(&data, "ec.crt", "ec384.key", None).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(pair(&data, "ec.crt", "x25519.key", None).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(pair(&data, "ca-indented.crt", "ec.key", None).is_err()); // recorded-literal: an input or message from test/tls.test.ts
    assert!(usable(b"", b"", Some(&json!(42))).is_err());
}

#[test]
fn given_malformed_layers_when_resolving_then_v8_errors() {
    assert_eq!(
        resolved(json!({})),
        Err("layers is not iterable".to_owned())
    ); // recorded-literal: an input or message from test/tls.test.ts
    assert_eq!(
        resolved(json!("")),
        Ok(resolved(json!([])).unwrap_or_default())
    );
    assert_eq!(
        resolved(json!([null])),
        Err("Cannot read properties of null (reading 'input')".to_owned())
    ); // recorded-literal: an input or message from test/tls.test.ts
    let bad_path =
        resolved(json!([{ "label": "x", "baseDir": 7, "input": { "clientCert": "c" } }]));
    assert_eq!(
        bad_path,
        Err(
            "The \"paths[0]\" argument must be of type string. Received type number (7)".to_owned()
        )
    ); // recorded-literal: an input or message from test/tls.test.ts
}
