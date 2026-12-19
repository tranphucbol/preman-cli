# 128: A gRPC stream is a request whose messages are frames

Status: Proposed

## Decision

preman runs server, client and bidirectional gRPC methods from the same `$kind: grpc-request`
file a unary method uses. The method's descriptor says which kind of call it is; nothing in the
file does.

- **What is sent.** For a client or bidi stream, `message.content` is one object or a JSON array
  of objects. Each element is sent in order and the request side is then half-closed. An array on
  a unary or server-streaming method is refused before the call, and lint reports it as
  `grpc-message-array`.
- **What comes back.** Every sent and received message is a frame on 052's wire
  (`ResponseHead { streaming: true }`, `ResponseFrames`, `StreamEnd`), an SSE frame whose event is
  `sent` or `received` and whose data is the compact JSON of the message. Frames count both
  directions from 1. When the call ends, the response body is the received messages as one JSON
  array, the newest 10,000 or 10 MiB, as a Kafka read keeps them (124); earlier ones are dropped
  with the warning `N earlier messages were left out of the response`.
- **Scripts.** `onMessage` runs once per received message, with `pm.message` and
  `pm.response.messages` holding that one message. It does not run again at the end.
  `afterResponse` runs once, with `pm.response.messages` holding the kept messages. While
  `onMessage` runs the call is not read, so HTTP/2 flow control holds a server that is faster than
  the script.
- **Deadline and cancel.** In the CLI, `--timeout-request` covers the whole call and is sent as
  `grpc-timeout`. The window, MCP and flows apply the request timeout up to the response headers
  only, so a stream left open is not cut off. A cancelled stream is a finished one: status
  `CANCELLED`, `afterResponse` runs, the run passes, and the warning says
  `the stream was cancelled after N messages`. A cancelled unary call still exits 2. The first
  Ctrl-C in `preman run` cancels the request in flight, for any request; the second quits with
  exit 2.
- **The CLI** prints each received message as it arrives and ends with
  `✓ OK · 3 messages 10ms`; `--verbose` labels the messages `↑ sent` and `↓ received`. The JSON
  report carries `messages`, `sent`, `received` and `leftOut` in place of `response`.
- **The window** shows a stream in the Body tab as `↑ sent` and `↓ received` rows, newest first.
  Send on a client or bidi stream sends the authored messages and leaves the stream open: the
  Message toolbar gains **Send message** and **End streaming**, which half-closes. A message that
  will not encode fails that send, not the stream. The CLI, MCP and flows always half-close after
  the authored messages.
- **The unary path is untouched.** `invoke_stream` sits beside `invoke_unary`, and the frozen wire
  recordings of a unary call still hold frame for frame.

## Rationale

A Postman gRPC request file does not say whether its method streams, and Postman's own window
works out the kind from the schema. A second `$kind`, or a `streaming:` field, would be preman's
invention in a file Postman reads, and would go stale the day the proto changes a method's kind.
The descriptor is already loaded to encode the message, so it answers the question for free.

An array of messages was chosen over one message per file, or a list of named messages beside
`message`, because it is the smallest shape that runs in order without a script, and the one a
grpcurl `-d` with several objects copies to and from. The alternative of a `pm` API to feed a
stream from a script was refused: it puts the send order in code nobody sees in the file.

Frames reuse 052 instead of a gRPC wire of their own. The window already draws, batches and
caps an SSE stream; a message is an event with a name and a body. The body as an array, capped the
way 124 caps a Kafka read, keeps `pm.response.json()`, the report and history meaningful for a
stream that never ends, in bounded memory.

The deadline differs by front end on purpose. A CLI run is a job, and a job that streams forever
must still end. A window stream is something a person is watching and typing into; a deadline on
the whole call would close it under them. Treating a cancel as a finish follows 052: for a stream
the user stops, what arrived is the result, not a failure.

## Consequences

**A client or bidi file with an array is one Postman opens and cannot send.** Postman's window
takes one message per send and reads the array as one message of the wrong shape. preman writes
the array only when a person writes it (Generate writes `[ {…} ]` for a client or bidi method); a
file from Postman keeps its one object and runs as before.

**The page grew.** The stream viewer and the interactive toolbar added 12 KB of wasm, which with
what `main` already carried put the page over 127's budget; 130 raises it.

**Interactive streams are the window's only.** MCP and flows send the authored messages and
half-close; an agent cannot type into an open stream. A business `return_code` is read from the
last received message, not from each.

**The refusals that were recorded still exist as recordings.** The TypeScript refused streaming
methods, and those cases keep their recordings with known diffs beside them (066).
