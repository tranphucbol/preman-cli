//! A gRPC call is resolved once, after its pre-request scripts, as Postman does (record 101).

mod support;

use preman_errors::Exit;
use preman_runner::{RunOutcome, RunPorts, RunSelectionArgs, run_selection};
use preman_scripts::send::HeaderValue;
use support::{Clone, Failure, servers};

const TIMEOUT_MS: u64 = 5_000;
const SCRIPTED: &str = "postman/collections/payment/Scripted Echo.request.yaml";

/// Every field names a variable only the pre-request script defines, the bearer token included.
fn scripted_request(grpc: &str) -> String {
    format!(
        r#"$kind: grpc-request
name: Scripted Echo
url: "{{{{target}}}}"
methodPath: "{{{{echo_method}}}}"
message:
  content: '{{"text":"{{{{nonce}}}}"}}'
metadata:
  - key: x-nonce
    value: "{{{{nonce}}}}"
  - key: authorization
    value: Bearer scripted
auth:
  type: bearer
  credentials:
    token: "{{{{token}}}}"
settings: {{}}
schema:
  source: file
  location: ../../../src/main/proto/echo/echo.proto
scripts:
  - type: beforeInvoke
    language: text/javascript
    code: |-
      console.log(pm.request.url.toString(), pm.request.metadata.get("x-nonce"), pm.request.body.raw);
      pm.environment.set("target", "{grpc}");
      pm.environment.set("echo_method", "test.echo.EchoService.Echo");
      pm.environment.set("nonce", "fresh");
      pm.environment.set("token", "fetched");
"#
    )
}

#[test]
fn given_variables_a_pre_request_script_sets_when_a_grpc_call_runs_then_every_field_and_the_auth_use_them()
-> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let ws = Clone::of(&support::fixture_ws())?;
    let grpc = runtime.block_on(servers::start_grpc(ws.dir.path()))?;
    std::fs::write(ws.path(SCRIPTED), scripted_request(&grpc))?;

    let result = run_selection(
        &RunSelectionArgs {
            dir: ws.root(),
            selector: Some("payment/Scripted Echo".to_owned()),
            cert_base_dir: ws.root(),
            timeout_ms: TIMEOUT_MS,
            script_timeout_ms: TIMEOUT_MS,
            ..RunSelectionArgs::default()
        },
        RunPorts::default(),
    )
    .map_err(|e| format!("{e:?}"))?;

    let Some(RunOutcome::Grpc(call)) = &result.outcome else {
        return Err(format!("not a gRPC outcome: {:?}", result.outcome).into());
    };
    assert!(call.invoke.ok, "{:?}", call.invoke);
    assert_eq!(result.exit_code, Exit::Ok);
    let console: Vec<&str> = call
        .report
        .console_lines
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(console, [r#"{{target}} {{nonce}} {"text":"{{nonce}}"}"#]);
    assert_eq!(call.method_path, "test.echo.EchoService.Echo");
    assert_eq!(call.target.authority, grpc);
    assert_eq!(call.sent_message["text"], "fresh");
    assert_eq!(
        call.invoke.response.as_ref().map(|r| &r["echoed"]),
        Some(&"fresh".into())
    );
    assert_eq!(
        call.metadata.get("x-nonce"),
        Some(&HeaderValue::One("fresh".to_owned()))
    );
    // The block renders last and replaces the authored entry, as Postman's signers do.
    assert_eq!(
        call.metadata.get("authorization"),
        Some(&HeaderValue::One("Bearer fetched".to_owned()))
    );
    assert_eq!(
        call.report.warnings,
        [
            "bearer auth replaced request metadata \"authorization\"; delete the auth block to send the metadata instead"
        ]
    );
    Ok(())
}
