# 063: Rust and Tauri replace Node and Electron

Status: Accepted, in effect since `rust-migration` was merged; supersedes 001

## Decision

preman becomes a Rust program. The CLI is one static binary built from `apps/cli`, shipped through
npm as one `preman` package holding every platform's binary and a launcher (083), and as release
archives.
The desktop app is a Tauri 2 app built from `apps/desktop` and `apps/web`: a Dioxus page in the
system webview, the engine as a process of the app's own binary per open workspace, and CodeMirror 6
kept as the one JavaScript island inside the page.

The TypeScript in `packages/` stayed in the repository as the reference the Rust was recorded
against while the port ran, and was deleted on the `rust-migration` branch before it was merged
(081); the recordings stay as the proof (066). The record of how each decision was taken is
[`docs/migration/DECISIONS.md`](../migration/DECISIONS.md); the ones that still govern the code are
restated as 064 to 082, and this file is the summary the repository's own decisions point at.

## Rationale

001 rejected Tauri because the script sandbox is the product: Postman's `pm.*` and the libraries
it exposes (`chai`, `cheerio`, `crypto-js`, `lodash`, `moment`, `xml2js`, `@faker-js/faker`, and
the rest) had to run as they do in Postman, and neither a rewrite of those libraries nor a Node
sidecar was acceptable. Both routes are still rejected. The third one, which 001 did not weigh, is
to embed a JavaScript engine: scripts run in QuickJS through `rquickjs`, and the libraries are
their own browser builds bundled at build time, so the sandbox runs the same library code it ran
under `node:vm`. `pm` itself is the TypeScript shim, bundled the same way. The sandbox's two known
defects under `node:vm` (`[] instanceof Array` false across realms, and a script that awaits and
then loops forever hanging the run) are fixed rather than copied.

The other half of 001's argument was `@grpc/grpc-js`. It is replaced by a hand-written unary
HTTP/2 client that keeps grpc-js's header order and `user-agent`, and by a hand port of protobufjs's
JSON conversion, both checked against what grpc-js and protobufjs put on the wire.

Every port was recorded from the TypeScript and diffed against it before it was used: the CLI
replays 741 recorded invocations byte for byte (`tests/cases`), and each core unit has its own
recorded cases, replayed as cargo tests. Where the output still differs, it is error text that comes from a
library (YAML, `.proto` parsing, V8's `JSON.parse`, TLS), and each such case is listed.

## Consequences

The CLI starts in about 5ms instead of about 110ms, and needs no Node on the machine. The desktop
app is a fraction of Electron's floor in 001 (see `docs/performance.md`). Workspaces, environments,
reports, flags, `PREMAN_*` variables, exit codes and the Electron app's own `state.json` are read
and written as before, so users and scripts see no format change.

The costs:

- Error messages that come from a library read differently from the TypeScript's.
- Script libraries run in QuickJS, not V8: `Intl` is an en-US shim, and each script gets fresh
  built-ins, which costs about a millisecond per script.
- The desktop app depends on each platform's webview (WKWebView, WebView2, WebKitGTK), so its CSS
  and behaviour are checked per platform, and it needs macOS 14.5 or later.
- Native dialogs cannot relabel their buttons.
- The CLI's recorded cases are replayed on macOS only.

Contributors need a Rust toolchain for everything, Bun for the CodeMirror island and the
script-sandbox bundles, and Node for the WebdriverIO suites and the npm packages.
