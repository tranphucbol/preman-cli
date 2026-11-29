# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- YAML edits change only the edited value and keep the rest of the file byte for byte; edit cases compare the parsed result, not the bytes (DECISIONS ADR-013).
- preman's own messages (PremanError text, details[], hints) match the original byte for byte; only error text that comes from a library may differ, and each such difference is listed in rust/DECISIONS.md (ADR-003).
- The dx CLI version must equal the dioxus crate version exactly (0.7.10 now); bump both together (ADR-014).
- In Dioxus a key only remounts inside a list: to remount one element when a value changes, wrap it in a one-item for.
- rust-anything diff does not compare error text: prove preman's error messages with an errors.jsonl the TypeScript writes and a cargo test that replays it.
- A crate another crate depends on keeps its napi bindings behind a default napi feature; re-apply it with the crate's record/napi-feature.py after refresh.
- Record from the main checkout with PREMAN_NATIVE=off, so the TypeScript recorded is not an already-built native port.
- A wait on requestAnimationFrame in the Dioxus page needs a timeout (250 ms): a hidden page never runs one.
- A port that parallelises reads must raise errors in the order the original throws them: keep each result in traversal order and raise while emitting.
- A crate that depends on another bridged crate uses it with default-features = false, or the dependency's wire init replaces its own ('wire buffers are not registered').
- When a gate fails on size because of code that is not bridged, move that code into a plain crate instead of growing the port.
- Re-record preman-grpc-client/record/wire.mjs whenever @grpc/grpc-js changes, and add a case to preman-protobuf/record/converter.mjs with every change to preman-protobuf.
- A crate other crates depend on must not force features on shared dependencies (e.g. serde_json/arbitrary_precision); put such features behind its default napi feature.
- A wdio click that moves the desktop body viewer must retry while a body window is still loading: the viewer drops moves during a load, as Electron's does.
- Progress or counters that depend on task interleaving are compared as phase order plus count, never by exact value.
- Each wdio spec file gets its own app and throwaway profile (tests/e2e/launch.ts); a spec never relies on what another spec left.
- A wdio read of a data-* measurement waits until the page has written it.
- An e2e command that ends the app is sent without awaiting its reply.
- Nothing under apps/, crates/, tests/ or xtask/ reads packages/ or test/ at build or test time (ADR-075/076).
