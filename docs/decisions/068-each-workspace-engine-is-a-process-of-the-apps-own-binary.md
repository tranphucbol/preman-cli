# 068: Each workspace's engine is a process of the app's own binary

Status: Accepted; supersedes 002 with 067, and 003; amends 012

Condenses ADR-016, ADR-039, ADR-045 and ADR-052 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The desktop app is a shell process, one engine host process per open workspace, and the webview.
Each engine host is the app's own binary started as `preman --engine-host <root>`, speaking JSON
lines over stdin and stdout to the shell (`apps/desktop/src/{hosts,engine_host}.rs`). It holds the
catalog, the body store, the file watcher and the proto cache for its workspace. As in 012, a host
that dies is respawned up to three times before the failure banner, and a released host is reaped
after five minutes.

Inside a host, one long-lived `preman-run` thread (`preman_runner::RunThread`, 8 MiB stack) owns a
warm script sandbox, a tokio runtime with its HTTP keep-alive pool, and the gRPC channels, reusing
the pool while the TLS options match. A run that starts while another is busy (an open stream plus a
send) gets a cold thread that exits afterwards, so runs stay concurrent rather than queueing behind
a stream. The cookie jar, the channels and the abort signal belong to each run. The CLI runs once
per process, so for it one run is one thread.

Postman migration runs in the shell, which talks to Postman Desktop and writes a workspace that has
no engine yet; import planning and its phases run in the workspace's engine host like any request.

## Rationale

012 asked that one workspace's crash leave the others running. A thread can catch a panic but not an
abort, a stack overflow in QuickJS or in protobuf decoding, running out of memory, or a stuck native
call; a process survives all of them. Starting the app's own binary keeps one artifact to sign and
ship.

003 kept core synchronous because the process was the isolation boundary, not `await`. The boundary
is still the process; inside it the engine uses threads and a tokio runtime where the wire needs
them, and no front end sees either.

## Consequences

Each workspace costs about 12 MiB and a pipe hop; the catalog reaches the page 8-10 ms after it asks,
and a very large response body crosses the pipe as JSON, one extra copy. A cold run is slower than
Node's (building the sandbox and loading chai cost about 6 ms), which the warm desktop thread pays
once. The shell links the Postman client and a tokio runtime it would otherwise not need. To debug a
host, attach the platform debugger to the pid Settings > Resources shows (077).
