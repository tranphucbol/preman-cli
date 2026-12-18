//! `preman-grpc-fake [--no-reflection | --v1alpha-only] [port]`: the fake server on its own, for
//! the e2e suites and to try the CLI against by hand. It prints `listening on <authority>` and
//! serves until it is stopped.

use preman_grpc_fake::{FakeGrpc, FakeOptions, Reflection};

const NO_REFLECTION: &str = "--no-reflection";
const V1ALPHA_ONLY: &str = "--v1alpha-only";

fn main() -> std::io::Result<()> {
    let mut options = FakeOptions::default();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            NO_REFLECTION => options.reflection = Reflection::Off,
            V1ALPHA_ONLY => options.reflection = Reflection::V1Alpha,
            port => {
                options.port = port.parse().map_err(|_| {
                    std::io::Error::other(format!(
                        "usage: preman-grpc-fake [{NO_REFLECTION} | {V1ALPHA_ONLY}] [port]"
                    ))
                })?;
            }
        }
    }
    let server = FakeGrpc::start(options)?;
    println!("listening on {}", server.authority);
    loop {
        std::thread::park();
    }
}
