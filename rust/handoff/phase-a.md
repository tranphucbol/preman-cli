# Phase A handoff: record, replay, front door

Branch `rust/phase-a-front-door`, from `rust-migration` 7aa46ba. Tool: rust-anything 5.0.1.

## Result

| Step | Result |
| --- | --- |
| Record | 741 cases in `rust/app-cases/`: 426 from inputs, 15 from doc examples, 300 traps (9744 traps dropped) |
| Replay, original | 741/741 |
| Front door | `rust/app` scaffolded; replay 741/741, fallback rate 100% (741/741 cases run the original) |
| Repo checks | `typecheck`, `lint`, `format:check` clean; `bun run test` 2418 passed, 30 skipped; `cargo fmt --check` and `cargo clippy -D warnings` clean on `rust/app` |

The recording was made from the built CLI, `node packages/cli/dist/preman.js` (`bun run build` first).

## Inputs

`rust/app-cases/inputs/cases.mjs` generates `cli.jsonl`:

```sh
node rust/app-cases/inputs/cases.mjs > rust/app-cases/inputs/cli.jsonl
```

The cases cover usage, help, flags, colour, `list`, `lint`, `env`, `protos`, `import`, `copy`, gRPC
and HTTP `run` (reporters, exports, exit codes 0-4, collections, iterations, data files, TLS and mTLS,
scripts, auth, body kinds), and the error paths of `migrate` and `open`. `open` is recorded only where
it fails: preman.app is installed on the recording machine, and a successful `open` launches it.
`migrate` is recorded only up to the Postman app's CDP endpoint: the fake one never yields a token,
and the next hop is Postman's real proxy.

Every input case runs with `HOME=home`, `XDG_CONFIG_HOME=.xdg`, `PREMAN_SHARED_PROTO_ROOT=.protos`
and `TZ=UTC`, all relative to the case folder. Each input case also overlays
`test/fixtures/ws/config/application-local.yml` to point gRPC at port 47101. Doc examples and traps
run without that overlay and target 19099, where nothing may listen, so they fail the same way every
run.

## Fixture servers and effects

`rust/app-cases/servers/`: `serve.mjs` runs gRPC (plain, TLS, mTLS, wrong host), HTTP(S) and fake
Postman CDP servers. `ports.mjs` uses ports 47100-47133, with the control server on 47100 and gRPC on
47101. Before every case, `ensure.mjs` (`db_reset`) starts the servers or restarts them when they are
stale, and clears their log. After every case, `dump.mjs` (`db_dump`) writes what reached the servers
into the case's `.effects` file. The servers exit after 15 minutes idle, so nothing needs stopping.

Never use 19099: it is the `ws` fixture's default port, and `test/events.test.ts` assumes nothing
listens on it. An earlier recording used 19099; the test runs of other sessions leaked into its
effects, and the server broke those runs.

## Noise rules

The rules are saved in `rust/app-cases/rust-anything.json`. A match becomes `[..]`.

| Name | Pattern | Why |
| --- | --- | --- |
| `uuids` | built in | `{{$guid}}`, `x-request-id` |
| `timestamps` | built in | ISO times in reports |
| `duration` | `[0-9]+(\.[0-9]+)?ms\b` | CLI durations, including coloured ones and fractional `script request` times |
| `durationms` | `"durationMs": ?[0-9.]+` | JSON report |
| `junittime` | `time="[0-9.]+"` | JUnit report |
| `httpdate` | `[A-Z][a-z]{2}, [0-9]{2} [A-Z][a-z]{2} [0-9]{4} [0-9]{2}:[0-9]{2}:[0-9]{2} GMT` | `date:` response headers |
| `googleprotos` | `/[^ '"\n]*/google-protos` | `copy` of a gRPC request prints the built CLI's absolute vendored path |
| `postmandata` | `/[^\n]*?/(Library/Application Support\|\.config)/Postman/DevToolsActivePort` | `migrate` in doc examples and traps prints the real HOME |

Recording twice found no noise in line counts or line order. The value noise it found is expected
and is now wildcarded:

- The random `trans_id` that Echo writes back, in stdout, effects and `LOCAL.environment.yaml`. It
  appears in the `run-grpc-echo*`, business, transport, test-fail and collection cases, and in
  `color-force-run-group` and `run-grpc-group-script-throws`.
- The multipart boundary in `run-http-body-formdata*`.
- `run-grpc-dynamic-vars-seeded`: `{{$randomInt}}` is not seeded by `PREMAN_FAKER_SEED` in the
  original, while names, e-mail addresses and cities are.
- `run-grpc-deadline`: grpc-js's deadline text (ADR-012).

`run-grpc-dynamic-vars` checks the shape of each generated value with `pm.test` assertions instead of
printing the value.

## Commands

Record again. Run `bun run build` first, keep `CI`, `FORCE_COLOR` and `NO_COLOR` unset, and set
`PREMAN_NATIVE=off` (for record and replay) so the recording is the TypeScript's:

```sh
rust-anything app record . --inputs rust/app-cases/inputs/cli.jsonl \
  --fresh test/fixtures/ws --fresh test/fixtures/http-ws --fresh test/fixtures/ssl \
  --fresh test/fixtures/data --fresh test/fixtures/curl --name preman \
  --db-reset "node rust/app-cases/servers/ensure.mjs" --db-dump "node rust/app-cases/servers/dump.mjs" \
  --normalize uuids --normalize timestamps \
  --normalize 'duration=[0-9]+(\.[0-9]+)?ms\b' --normalize 'durationms="durationMs": ?[0-9.]+' \
  --normalize 'junittime=time="[0-9.]+"' \
  --normalize 'httpdate=[A-Z][a-z]{2}, [0-9]{2} [A-Z][a-z]{2} [0-9]{4} [0-9]{2}:[0-9]{2}:[0-9]{2} GMT' \
  --normalize 'googleprotos=/[^ '"'"'"\n]*/google-protos' \
  --normalize 'postmandata=/[^\n]*?/(Library/Application Support|\.config)/Postman/DevToolsActivePort' \
  --normalize 'grpcdeadline=Deadline exceeded after [^\n]*' \
  -- node packages/cli/dist/preman.js
```

Replay the original:

```sh
rust-anything app replay .
```

Build the front door and replay it. `--build` is the command each case runs, not a build step; pass
the built binary, never `cargo ...`. Cases set `HOME=home`, so rustup's proxy cannot find a toolchain
inside a case:

```sh
cargo build --release --manifest-path rust/app/Cargo.toml
rust-anything app replay . --build "$PWD/rust/app/target/release/preman"
rust-anything app replay . --build "$PWD/rust/app/target/release/preman" --case <name>   # one case
```

`rust-anything app replay` writes `rust/app-cases/replay-report.md`, including the fallback rate.

## Front door

`rust/app/src/cli.rs` is a clap router for the recorded commands (copy, env, import, lint, list,
protos, run). `main.rs` dispatches to `units::dispatch`, and `src/units/mod.rs` has no units yet.
Anything that is not wired, or that the router rejects, runs the original through `original.rs`: the
repo's `node packages/cli/dist/preman.js`. `migrate` and `open` are not in the router, so they always
run the original.

## Open questions

1. ADR-013 says YAML edits only splice, and the Rust port compares the parsed result rather than
   bytes. The `env set`, `import` and `--into` cases record the written files byte for byte. If a Rust
   port writes different bytes, should those cases become known-diffs, or should they be re-recorded
   as parsed comparisons?
2. Replay in CI must unset `CI` (as well as `FORCE_COLOR` and `NO_COLOR`): with `CI=true`, picocolors
   turns colour on and many cases fail. Is a CI replay job wanted, and should it run with
   `env -u CI`?
3. The `version` case recorded `0.1.0`, the version in `package.json`. A build with `PREMAN_VERSION`
   set needs a new recording, or the Rust binary must report the same version.
4. `copy` of a gRPC request prints an absolute `-import-path` for the bundled google protos. The
   recording wildcards the path, but the Rust binary must still print some path there.
5. `rust/MAP.md` is not edited. Proposed: mark the Phase A rows done (record: 741 cases; replay:
   741/741; front door: 741/741, fallback 100%).
