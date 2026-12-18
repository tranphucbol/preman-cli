//! Server reflection against the fake server in each of its reflection modes.

use preman_errors::{Exit, PremanError};
use preman_grpc::client::FreshChannels;
use preman_grpc::client::status::UNIMPLEMENTED;
use preman_grpc::reflection::{
    REFLECTION_V1, REFLECTION_V1ALPHA, ReflectError, ReflectOptions, ReflectionCache,
    list_services, reflect_service,
};
use preman_grpc::schema::{SchemaSource, resolve_reflected_method};
use preman_grpc_fake::{Call, FakeGrpc, FakeOptions, Reflection};
use preman_http::headers::KeyValue;
use preman_tls::certs::TlsCertOptions;
use serde_json::json;

const ECHO: &str = "test.echo.EchoService";
const STREAM: &str = "test.echo.StreamService";
const TIMEOUT_MS: u64 = 5_000;
const HINT: &str = "the server may not serve reflection; declare a .proto instead";

fn fake(reflection: Reflection) -> FakeGrpc {
    FakeGrpc::start(FakeOptions {
        reflection,
        ..FakeOptions::default()
    })
    .expect("the fake server starts")
}

fn options<'a>(
    server: &'a FakeGrpc,
    metadata: &'a [KeyValue],
    certs: &'a TlsCertOptions,
) -> ReflectOptions<'a> {
    ReflectOptions {
        authority: &server.authority,
        tls: false,
        metadata,
        timeout_ms: TIMEOUT_MS,
        tls_certs: certs,
        signal: None,
    }
}

fn reflection_calls(server: &FakeGrpc) -> Vec<Call> {
    server
        .calls()
        .into_iter()
        .filter(|call| call.path == REFLECTION_V1 || call.path == REFLECTION_V1ALPHA)
        .collect()
}

#[tokio::test]
async fn given_reflection_v1_when_a_service_is_reflected_then_its_methods_resolve() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();

    let schema = reflect_service(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");
    let method = resolve_reflected_method(&schema, "test.echo.EchoService.Echo").expect("Echo");

    assert_eq!(
        schema.list_methods(),
        ["test.echo.EchoService.Echo", "test.echo.EchoService.Ping"]
    );
    assert_eq!(method.source, SchemaSource::Reflection);
    assert_eq!(method.proto_path, None);
    assert_eq!(method.definition.path, "/test.echo.EchoService/Echo");
    let paths: Vec<String> = reflection_calls(&server)
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert!(paths.iter().all(|p| p == REFLECTION_V1), "{paths:?}");
}

#[tokio::test]
async fn given_only_v1alpha_when_reflected_then_the_fallback_answers() {
    let server = fake(Reflection::V1Alpha);
    let certs = TlsCertOptions::default();

    let schema = reflect_service(options(&server, &[], &certs), STREAM, &FreshChannels)
        .await
        .expect("reflects");

    let method =
        resolve_reflected_method(&schema, "test.echo.StreamService/Download").expect("Download");
    assert!(method.definition.response_stream);
    // The router answers the v1 question itself, so only the v1alpha calls reach the record.
    let paths: Vec<String> = reflection_calls(&server)
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert!(!paths.is_empty());
    assert!(paths.iter().all(|p| p == REFLECTION_V1ALPHA), "{paths:?}");
}

#[tokio::test]
async fn given_reflection_off_then_server_reflection_failed_unimplemented_with_the_hint() {
    let server = fake(Reflection::Off);
    let certs = TlsCertOptions::default();

    let error = reflect_service(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect_err("no reflection");

    let ReflectError::Failed(status) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(status.code, Some(UNIMPLEMENTED));
    let error = PremanError::from(error);
    assert_eq!(error.message, "server reflection failed: 12 UNIMPLEMENTED");
    assert_eq!(error.details, [HINT]);
    assert_eq!(error.exit_code, Exit::Transport);
}

#[tokio::test]
async fn given_an_unknown_service_then_not_served_with_the_served_list() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();

    let error = reflect_service(
        options(&server, &[], &certs),
        "test.echo.Nope",
        &FreshChannels,
    )
    .await
    .expect_err("not served");

    let error = PremanError::from(error);
    assert_eq!(
        error.message,
        format!(
            "service \"test.echo.Nope\" is not served by {}",
            server.authority
        )
    );
    let mut served = error.details[1..].to_vec();
    served.sort();
    assert_eq!(error.details[0], "served services:");
    assert_eq!(served, [format!("  {ECHO}"), format!("  {STREAM}")]);
    assert_eq!(error.exit_code, Exit::Cli);
}

#[tokio::test]
async fn given_a_file_whose_dependency_is_not_in_the_first_answer_then_it_is_fetched_by_name() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();

    let schema = reflect_service(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");

    // echo/echo.proto imports echo/common.proto, which tonic's reflection leaves out.
    assert!(
        schema
            .pool()
            .get_enum_by_name("test.echo.ReturnCode")
            .is_some()
    );
    assert_eq!(reflection_calls(&server).len(), 2);
}

#[tokio::test]
async fn given_metadata_then_the_reflection_call_carries_it() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();
    let metadata = [
        KeyValue {
            key: "authorization".into(),
            value: "Bearer t0k".into(),
            disabled: None,
        },
        KeyValue {
            key: "x-tenant".into(),
            value: "acme".into(),
            disabled: None,
        },
    ];

    reflect_service(options(&server, &metadata, &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");

    let calls = reflection_calls(&server);
    assert!(!calls.is_empty());
    for call in calls {
        let header = |name: &str| {
            call.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(header("authorization").as_deref(), Some("Bearer t0k"));
        assert_eq!(header("x-tenant").as_deref(), Some("acme"));
    }
}

#[tokio::test]
async fn given_a_reflected_schema_then_a_message_round_trips_through_it() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();

    let schema = reflect_service(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");
    let method = resolve_reflected_method(&schema, "test.echo.EchoService.Echo").expect("Echo");
    let body = json!({ "text": "hi", "amount": "5" });

    let bytes = method.definition.serialize(&body).expect("serializes");

    assert!(!bytes.is_empty());
}

#[tokio::test]
async fn given_the_same_target_and_metadata_twice_then_the_cache_asks_once() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();
    let cache = ReflectionCache::default();

    let first = cache
        .reflect(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");
    let asked = reflection_calls(&server).len();
    let second = cache
        .reflect(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");

    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(reflection_calls(&server).len(), asked);
    cache.forget(&server.authority);
    cache
        .reflect(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");
    assert_eq!(reflection_calls(&server).len(), asked * 2);
}

#[tokio::test]
async fn given_the_services_listed_twice_then_the_cache_asks_once_until_forgotten() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();
    let cache = ReflectionCache::default();

    let first = cache
        .services(options(&server, &[], &certs), &FreshChannels)
        .await
        .expect("lists");
    let asked = reflection_calls(&server).len();
    let second = cache
        .services(options(&server, &[], &certs), &FreshChannels)
        .await
        .expect("lists");

    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(reflection_calls(&server).len(), asked);
    cache.forget(&server.authority);
    cache
        .services(options(&server, &[], &certs), &FreshChannels)
        .await
        .expect("lists");
    assert_eq!(reflection_calls(&server).len(), asked * 2);
}

#[tokio::test]
async fn given_other_metadata_then_the_cache_asks_again() {
    let server = fake(Reflection::V1);
    let certs = TlsCertOptions::default();
    let cache = ReflectionCache::default();
    let tenant = [KeyValue {
        key: "x-tenant".into(),
        value: "acme".into(),
        disabled: None,
    }];

    cache
        .reflect(options(&server, &[], &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");
    let asked = reflection_calls(&server).len();
    cache
        .reflect(options(&server, &tenant, &certs), ECHO, &FreshChannels)
        .await
        .expect("reflects");

    assert_eq!(reflection_calls(&server).len(), asked * 2);
}

#[tokio::test]
async fn given_reflection_when_services_are_listed_then_reflection_itself_is_left_out() {
    let server = fake(Reflection::V1Alpha);
    let certs = TlsCertOptions::default();

    let mut services = list_services(options(&server, &[], &certs), &FreshChannels)
        .await
        .expect("lists");
    services.sort();

    assert_eq!(services, [ECHO, STREAM]);
}

#[tokio::test]
async fn given_reflection_off_when_services_are_listed_then_unimplemented() {
    let server = fake(Reflection::Off);
    let certs = TlsCertOptions::default();

    let error = list_services(options(&server, &[], &certs), &FreshChannels)
        .await
        .expect_err("no reflection");

    assert!(matches!(error, ReflectError::Failed(status) if status.code == Some(UNIMPLEMENTED)));
}
