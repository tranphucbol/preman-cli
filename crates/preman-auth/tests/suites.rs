//! The cases the Vitest suites put through `renderAuth` (by way of the http/ and grpc/ requests),
//! and every recorded failure replayed for its text: `rust-anything diff` compares only that a
//! case threw.

use preman_errors::Exit;
use preman_vars::interpolate::NoGenerators;
use preman_vars::store::{Scope, VariableStore};
use preman_yaml::value::{Map, Value};
use serde_json::json;

mod bridge;

use preman_auth::credentials::{
    RenderedAuth, RenderedAuthResult, SUPPORTED_AUTH_TYPES, render_auth,
};

fn store() -> VariableStore {
    VariableStore::new().with_scope(
        Scope::Environment,
        [
            ("jwt_token", "eyJ.jwt"),
            ("user", "ada"),
            ("pass", "{{secret}}"),
            ("secret", "p:w"),
        ],
    )
}

fn block(kind: &str, credentials: &[(&str, &str)]) -> Value {
    let credentials = credentials
        .iter()
        .map(|(key, value)| ((*key).to_owned(), Value::Str((*value).to_owned())))
        .collect::<Map>();
    Value::Map(
        [
            ("type".to_owned(), Value::Str(kind.to_owned())),
            ("credentials".to_owned(), Value::Map(credentials)),
        ]
        .into_iter()
        .collect(),
    )
}

fn render(auth: &Value) -> RenderedAuthResult {
    match render_auth(Some(auth), &store(), &mut NoGenerators) {
        Ok(result) => result,
        Err(error) => panic!("{}", error.message),
    }
}

fn header(name: &str, value: &str) -> RenderedAuth {
    RenderedAuth::Header {
        name: name.to_owned(),
        value: value.to_owned(),
    }
}

#[test]
fn given_no_auth_block_when_rendered_then_nothing_is_sent() {
    let result = render_auth(None, &store(), &mut NoGenerators).map_err(|e| e.message);
    assert_eq!(result.map(|r| r.rendered), Ok(RenderedAuth::None));
    for kind in ["", "  ", "noauth", " NoAuth "] {
        assert_eq!(
            render(&block(kind, &[])).rendered,
            RenderedAuth::None,
            "{kind:?}"
        );
    }
}

#[test]
fn given_bearer_when_rendered_then_the_token_is_interpolated_into_authorization() {
    let result = render(&block(" Bearer ", &[("token", "{{jwt_token}}")]));
    assert_eq!(result.rendered, header("Authorization", "Bearer eyJ.jwt"));
    assert!(result.warnings.is_empty());
}

#[test]
fn given_empty_bearer_token_when_rendered_then_it_warns_and_sends_nothing() {
    let result = render(&block("bearer", &[]));
    assert_eq!(result.rendered, RenderedAuth::None);
    assert_eq!(
        result.warnings,
        ["bearer token is empty; sending the request unauthenticated"]
    );
}

#[test]
fn given_basic_when_rendered_then_utf8_credentials_are_base64_encoded() {
    let result = render(&block(
        "basic",
        &[("username", "{{user}}"), ("password", "{{pass}}")],
    ));
    assert_eq!(
        result.rendered,
        header("Authorization", "Basic YWRhOnA6dw==")
    );
    let result = render(&block("BASIC", &[("username", "élan"), ("password", "😀")]));
    assert_eq!(
        result.rendered,
        header("Authorization", "Basic w6lsYW468J+YgA==")
    );
}

#[test]
fn given_apikey_when_rendered_then_it_goes_where_in_says() {
    let query = render(&block(
        "apikey",
        &[
            ("key", "api_key"),
            ("value", "{{jwt_token}}"),
            ("in", " Query "),
        ],
    ));
    assert_eq!(
        query.rendered,
        RenderedAuth::Query {
            key: "api_key".to_owned(),
            value: "eyJ.jwt".to_owned()
        }
    );
    let fallback = render(&block(
        "apikey",
        &[("key", "X-Api-Key"), ("value", "{{jwt_token}}")],
    ));
    assert_eq!(fallback.rendered, header("X-Api-Key", "eyJ.jwt"));
    let keyless = render(&block("apikey", &[("value", "v")]));
    assert_eq!(keyless.rendered, RenderedAuth::None);
    assert_eq!(
        keyless.warnings,
        ["apikey auth has no key; sending the request unauthenticated"]
    );
}

#[test]
fn given_postman_list_credentials_when_rendered_then_the_first_matching_key_wins() {
    let row = |key: &str, value: &str| {
        Value::Map(
            [
                ("key".to_owned(), Value::Str(key.to_owned())),
                ("value".to_owned(), Value::Str(value.to_owned())),
            ]
            .into_iter()
            .collect(),
        )
    };
    let auth = Value::Map(
        [
            ("type".to_owned(), Value::Str("bearer".to_owned())),
            (
                "credentials".to_owned(),
                Value::Seq(vec![
                    row("other", "x"),
                    row("token", "first"),
                    row("token", "second"),
                ]),
            ),
        ]
        .into_iter()
        .collect(),
    );
    assert_eq!(
        render(&auth).rendered,
        header("Authorization", "Bearer first")
    );
}

#[test]
fn given_unsupported_type_when_rendered_then_it_names_the_supported_ones() {
    let error = render_auth(Some(&block("OAuth2", &[])), &store(), &mut NoGenerators)
        .err()
        .map(|error| (error.message, error.details, error.exit_code));
    assert_eq!(
        error,
        Some((
            "auth type \"OAuth2\" is not supported".to_owned(),
            vec![format!(
                "supported types: {}",
                SUPPORTED_AUTH_TYPES.join(", ")
            )],
            Exit::Cli,
        ))
    );
}

#[test]
fn given_an_unresolved_credential_when_rendered_then_the_label_names_the_declared_type() {
    let error = render_auth(
        Some(&block(" Bearer ", &[("token", "{{nope}}")])),
        &store(),
        &mut NoGenerators,
    )
    .err()
    .map(|error| (error.message, error.details));
    assert_eq!(
        error,
        Some((
            "could not resolve all variables in auth  Bearer .token".to_owned(),
            vec![
                "undefined variables: {{nope}}".to_owned(),
                "define them in the environment file, or pass --var key=value".to_owned(),
            ],
        ))
    );
}

/// A recorded argument as the YAML value the workspace hands over; `None` for `undefined`.
fn yaml_of(value: &serde_json::Value) -> Option<Value> {
    use serde_json::Value as J;
    Some(match value {
        J::Object(o) if o.get("$undefined") == Some(&J::Bool(true)) => return None,
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::Num(n.as_f64().unwrap_or(f64::NAN)),
        J::String(s) => Value::Str(s.clone()),
        J::Array(items) => Value::Seq(
            items
                .iter()
                .map(|v| yaml_of(v).unwrap_or(Value::Null))
                .collect(),
        ),
        J::Object(o) => Value::Map(
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), yaml_of(v)?)))
                .collect(),
        ),
    })
}

/// A recorded `VariableStore` (`{"scopes": {<scope>: {"$map": [[key, value]]}}}`); anything else
/// is rendered against an empty store, as the bridge does until a credential reads a variable.
fn store_of(value: &serde_json::Value) -> VariableStore {
    Scope::ALL
        .into_iter()
        .fold(VariableStore::new(), |store, scope| {
            let entries = value["scopes"][scope.name()]["$map"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let pairs = entries.iter().map(|pair| {
                (
                    pair[0].as_str().unwrap_or_default().to_owned(),
                    pair[1].as_str().unwrap_or_default().to_owned(),
                )
            });
            store.with_scope(scope, pairs.collect::<Vec<_>>())
        })
}

#[test]
fn given_recorded_failures_when_replayed_then_messages_details_and_exit_codes_match() {
    let rows = include_str!("errors.jsonl");
    let mut checked = 0;
    for line in rows.lines().filter(|line| !line.trim().is_empty()) {
        let row: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
        let (args, expected) = (&row["args"], &row["error"]);
        if expected["preman"] == json!(true) {
            let auth = yaml_of(&args[0]);
            let Err(error) = render_auth(auth.as_ref(), &store_of(&args[1]), &mut NoGenerators)
            else {
                panic!("expected a failure for {args}");
            };
            assert_eq!(json!(error.message), expected["message"], "{args}");
            assert_eq!(json!(error.details), expected["details"], "{args}");
            assert_eq!(
                json!(error.exit_code.code()),
                expected["exitCode"],
                "{args}"
            );
        }
        // Every failure, the engine's included, through the surface the corpus was recorded through.
        let bridged = bridge::render_auth(args[0].clone(), args[1].clone());
        assert_eq!(
            bridged.err().map(|message| json!(message)),
            Some(expected["message"].clone()),
            "{args}"
        );
        checked += 1;
    }
    assert!(checked > 200, "only {checked} recorded failures");
}

#[test]
fn given_a_sasl_block_when_rendered_for_kafka_then_the_login_resolves_with_plain_by_default() {
    use preman_auth::credentials::render_sasl;
    let login = |auth: &Value| render_sasl(Some(auth), &store(), &mut NoGenerators);

    let plain = login(&block(
        "sasl",
        &[("username", "{{user}}"), ("password", "{{pass}}")],
    ))
    .unwrap()
    .expect("a login");
    assert_eq!(plain.mechanism, "plain");
    assert_eq!(plain.username, "ada");
    assert_eq!(plain.password, "p:w");
    assert!(!format!("{plain:?}").contains("p:w"));

    let scram = login(&block(
        "SASL",
        &[("mechanism", " SCRAM-SHA-512 "), ("username", "ada")],
    ))
    .unwrap()
    .expect("a login");
    assert_eq!(scram.mechanism, "scram-sha-512");

    let listed = Value::Map(
        [
            ("type".to_owned(), Value::Str("sasl".to_owned())),
            (
                "credentials".to_owned(),
                Value::Seq(vec![Value::Map(
                    [
                        ("key".to_owned(), Value::Str("username".to_owned())),
                        ("value".to_owned(), Value::Str("ada".to_owned())),
                    ]
                    .into_iter()
                    .collect(),
                )]),
            ),
        ]
        .into_iter()
        .collect(),
    );
    assert_eq!(login(&listed).unwrap().expect("a login").username, "ada");
}

#[test]
fn given_no_login_or_another_type_when_rendered_for_kafka_then_none_or_a_clear_error() {
    use preman_auth::credentials::render_sasl;
    let login = |auth: &Value| render_sasl(Some(auth), &store(), &mut NoGenerators);

    assert_eq!(
        render_sasl(None, &store(), &mut NoGenerators).unwrap(),
        None
    );
    assert_eq!(login(&block("noauth", &[])).unwrap(), None);
    let bearer = login(&block("bearer", &[("token", "t")])).unwrap_err();
    assert_eq!(
        bearer.message,
        "auth type \"bearer\" is not supported for a Kafka request"
    );
    assert_eq!(bearer.details, ["supported types: noauth, sasl"]);
    let nobody = login(&block("sasl", &[("password", "x")])).unwrap_err();
    assert_eq!(nobody.message, "the sasl login names no username");
    let bare = Value::Map(
        [("type".to_owned(), Value::Str("sasl".to_owned()))]
            .into_iter()
            .collect(),
    );
    assert_eq!(
        login(&bare).unwrap_err().message,
        "the sasl login names no username"
    );
}
