# Port rules

> Archived. The rules that still apply are folded into [`AGENTS.md`](../../AGENTS.md); edit them
> there.

Behavior the port must keep exactly, learned from corrections. Edit them by hand.

- YAML edits change only the edited value and keep the rest of the file byte for byte; edit cases compare the parsed result, not the bytes (DECISIONS ADR-013).
- preman's own messages (PremanError text, details[], hints) match the original byte for byte; only error text that comes from a library may differ, and each such difference is listed in DECISIONS.md (ADR-003).
- The dx CLI version must equal the dioxus crate version exactly (0.7.10 now); bump both together (ADR-014).
- In Dioxus a key only remounts inside a list: to remount one element when a value changes, wrap it in a one-item for.
- The goldens do not compare error text: preman's error messages are proven by the errors.jsonl the TypeScript wrote and the cargo test that replays it (locations as $ROOT/$USER_HOME tokens, ADR-070).
- A crate's recorded cases*.jsonl replay through crates/preman-golden (tests/golden.rs) and are never re-recorded from Rust; a new path in a recording is a token, never a changed value (ADR-069/070).
- A crate must not force features on shared dependencies (e.g. serde_json/arbitrary_precision): in one workspace it changes every crate.
- No crate under crates/ depends on preman-protocol or apps/ (preman-golden/tests/layering.rs, ADR-072).
- A wait on requestAnimationFrame in the Dioxus page needs a timeout (250 ms): a hidden page never runs one.
- A port that parallelises reads must raise errors in the order the original throws them: keep each result in traversal order and raise while emitting.
- The grpc wire recordings (grpc-js) and preman-protobuf's converter cases are frozen goldens; a change to preman-grpc or preman-protobuf adds a Rust test beside them instead of re-recording.
- A wdio click that moves the desktop body viewer must retry while a body window is still loading: the viewer drops moves during a load, as Electron's does.
- Progress or counters that depend on task interleaving are compared as phase order plus count, never by exact value.
- Each wdio spec file gets its own app and throwaway profile (tests/e2e/launch.ts); a spec never relies on what another spec left.
- A wdio read of a data-* measurement waits until the page has written it.
- An e2e command that ends the app is sent without awaiting its reply.
- Nothing under apps/, crates/, tests/ or xtask/ reads packages/ or test/ at build or test time (ADR-075/076).
