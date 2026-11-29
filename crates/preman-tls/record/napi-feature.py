#!/usr/bin/env python3
"""Puts the generated bindings in `src/lib.rs` behind the default `napi` feature again.

`rust-anything refresh` regenerates `src/lib.rs` with the bindings at the crate root. A crate that
uses this one as a Rust library (the http/ and grpc/ ports, `default-features = false`) must not link them: a
second copy of the exports would replace the dependent's own `rustAnythingWireInit`. Run this after
every `refresh`:

    python3 crates/preman-tls/record/napi-feature.py
"""

import pathlib
import sys

LIB = pathlib.Path(__file__).resolve().parent.parent / "src" / "lib.rs"
HEADER = """//! JS bindings for `packages/core/src/tls/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 3c, for the http/ and grpc/ ports): the bindings sit behind the default `napi` feature, so a
//! crate that uses this one as a Rust library (`default-features = false`) does not link a second
//! copy of its exports, whose `rustAnythingWireInit` would replace the dependent's own. `refresh`
//! drops this edit: run `record/napi-feature.py` after it. It also declares `certs`, the
//! `TlsCertInput` the workspace port holds, which is Rust-only and sits outside `port`.

pub mod certs;
pub mod js;
pub mod port;
pub mod wire;

#[cfg(feature = "napi")]
pub mod bindings {
    use crate::{port, wire};
    use napi_derive::napi;

    #[allow(unused_imports)]
    use serde_json::Value;
"""
DROPPED = {
    "use napi_derive::napi;",
    "pub mod js;",
    "pub mod port;",
    "pub mod wire;",
    "#[allow(unused_imports)]",
    "use serde_json::Value;",
}


def main() -> None:
    text = LIB.read_text()
    if "pub mod bindings {" in text:
        sys.exit("src/lib.rs already has the hand edit")
    lines = text.splitlines()
    body = [line for line in lines if not line.startswith("//!") and line.strip() not in DROPPED]
    while body and not body[0].strip():
        body.pop(0)
    indented = [f"    {line}" if line.strip() else "" for line in body]
    LIB.write_text(HEADER + "\n" + "\n".join(indented).rstrip() + "\n}\n")


if __name__ == "__main__":
    main()
