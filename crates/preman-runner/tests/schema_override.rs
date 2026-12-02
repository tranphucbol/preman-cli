//! `preman run --proto <file> --import-path <dir>`: a schema for one run, never written back
//! (record 089).

mod support;

use preman_errors::Exit;
use preman_runner::{RunOutcome, RunPorts, RunSelectionArgs, RunSelectionResult, run_selection};
use support::{Clone, Failure, servers};

const TIMEOUT_MS: u64 = 5_000;
const BARE: &str = "postman/collections/payment/Bare Echo.request.yaml";
const PROTO: &str = "echo/echo.proto";
const IMPORT_PATH: &str = "src/main/proto";

/// A request a paste without `-proto` leaves: no schema.location and no descriptor.
fn bare_request(grpc: &str) -> String {
    format!(
        "$kind: grpc-request\nname: Bare Echo\nurl: \"{grpc}\"\nmethodPath: test.echo.EchoService.Echo\n\
         message:\n  content: '{{\"text\":\"hi\"}}'\nsettings: {{}}\n"
    )
}

fn args(root: &str, proto: Option<&str>, import_paths: &[&str]) -> RunSelectionArgs {
    RunSelectionArgs {
        dir: root.to_owned(),
        selector: Some("payment/Bare Echo".to_owned()),
        cert_base_dir: root.to_owned(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        proto: proto.map(str::to_owned),
        import_paths: import_paths.iter().map(|p| (*p).to_owned()).collect(),
        ..RunSelectionArgs::default()
    }
}

fn grpc_ok(result: &RunSelectionResult) -> bool {
    matches!(&result.outcome, Some(RunOutcome::Grpc(grpc)) if grpc.invoke.ok)
}

#[test]
fn given_a_request_with_no_schema_when_run_with_a_proto_then_it_sends_and_writes_nothing()
-> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let ws = Clone::of(&support::fixture_ws())?;
    let grpc = runtime.block_on(servers::start_grpc(ws.dir.path()))?;
    std::fs::write(ws.path(BARE), bare_request(&grpc))?;
    let before = std::fs::read_to_string(ws.path(BARE))?;
    let resources = std::fs::read_to_string(ws.path(".postman/resources.yaml"))?;

    let without = run_selection(&args(&ws.root(), None, &[]), RunPorts::default());
    let with = run_selection(
        &args(&ws.root(), Some(PROTO), &[IMPORT_PATH]),
        RunPorts::default(),
    )
    .map_err(|e| format!("{e:?}"))?;

    let refused = without.expect_err("no schema and no descriptor cannot send");
    assert!(
        refused.message.starts_with("no usable schema for"),
        "{refused:?}"
    );
    assert!(grpc_ok(&with), "{:?}", with.outcome);
    assert_eq!(with.exit_code, Exit::Ok);
    assert_eq!(std::fs::read_to_string(ws.path(BARE))?, before);
    assert_eq!(
        std::fs::read_to_string(ws.path(".postman/resources.yaml"))?,
        resources
    );
    Ok(())
}

#[test]
fn given_a_proto_and_the_descriptor_flag_when_run_then_it_is_a_usage_error() -> Result<(), Failure>
{
    let ws = Clone::of(&support::fixture_ws())?;

    let error = run_selection(
        &RunSelectionArgs {
            prefer_descriptor: true,
            ..args(&ws.root(), Some(PROTO), &[IMPORT_PATH])
        },
        RunPorts::default(),
    )
    .expect_err("--proto and --descriptor name two schemas");

    assert_eq!(error.exit_code, Exit::Cli);
    assert!(error.message.contains("mutually exclusive"), "{error:?}");
    Ok(())
}
