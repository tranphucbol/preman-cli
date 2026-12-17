# 124: Kafka on rskafka, read without a consumer group, in bounded memory

Status: Accepted

## Decision

preman produces to and reads from Kafka with `rskafka` 0.6, a Kafka client written in Rust on
tokio. A request file with `$kind: kafka-request` is the third kind preman runs, beside
`grpc-request` and `http-request`. Everything Kafka lives in one engine crate, `preman-kafka`:
building the client, the partitioner, produce, the fetchers and the value codecs.

- **The file is Postman's.** Postman 12 already defines `kafka-request`, and its schema refuses a
  field it does not know. preman reads Postman's fields as Postman writes them: `mode`
  (`producer` or `consumer`), `url` (the bootstrap servers), `auth` (`type: sasl` with
  `mechanism`, `username` and `password`), `settings` (`secureConnection`, `strictSSL`,
  `compression`), `acknowledgements`, `schema` (`source: url` is the schema registry), `scripts`
  (`beforeProduce`, `afterProduce`) and `messages`, each a `kafka-message` with `topic`, `key` and
  `value` (`contentType` `text`, `json`, `hex` or `base64`, and `content`), `headers`,
  `partition` and `timestamp`. No `key` means the partitioner picks; no `value` is a tombstone.
  A consumer is read from Postman's `topics` (`name`, `disabled`, `partitions`, `startOffset`,
  `endOffset`), `startPosition` (`beginning`, `end`, `timestamp`) and `stopAfter`
  (`maxRecords`, `maxDurationMs`, `idleMs`, `endPosition`). As in Postman, a consumer without
  `maxRecords` stops after 1,000 records and `beginning` reads every partition from its first
  offset. preman never rewrites a file it runs, so a file Postman wrote stays one Postman opens.
- **preman's own fields are one key, `preman`, on a message or a consumer.** Postman has no way to say that a
  value is protobuf or Avro, so a message may carry
  `preman: { key: …, value: { format: protobuf, proto: <file>, message: <type> } }` or
  `{ format: avro, subject?: …, schemaId?: … }`; its `content` is then the JSON to encode. Postman's
  consumer is a strict object too, and has no field for what a test of a flow needs, so a consumer
  may carry the same key at its top level, with only what Postman cannot say:
  - `startPosition: run-start`: read from the time the run started, so a flow that produces and
    then waits for the reply sees the reply and nothing older. Postman's `startPosition` stays,
    as Postman requires it, and is what Postman reads.
  - `filter: { key, valueContains }`: keep a record only when its key is the given text, or its
    value holds it. Both resolve variables.
  - `stopAfter: never`: the read stops on time only, never on a count.
  - `key` and `value`: `{ format: text | json | hex | base64 | protobuf | avro }`, protobuf with
    `proto` and `message`, Avro from the registry by the schema id each record carries. Without
    them a record is JSON when it parses, text when it prints and base64 otherwise, as Postman
    shows it.

  These are the only additions. Postman refuses a message or a consumer with `preman`, so lint
  warns `kafka-preman-fields` on each one, and a request without it stays valid for both tools.

- **Transport.** rskafka's `transport-tls` takes a `rustls::ClientConfig`, and preman hands it the
  one `preman_tls::config::client_config` builds for HTTP and gRPC, so `--ssl-*`, extra CAs and a
  client certificate behave the same on every transport. SASL is rskafka's: `PLAIN`,
  `SCRAM-SHA-256` and `SCRAM-SHA-512`, over plaintext or TLS.
- **Compression.** rskafka's default codecs stay on (gzip, lz4, snappy, zstd). preman writes
  uncompressed records, but a read must decode whatever a Java producer wrote.
- **Partitioning.** A message without `partition` goes where preman's own murmur2 puts its key:
  the Java client's `Utils.murmur2` and `toPositive(hash) % partitions`. A message with no key
  goes to partition 0; preman sends one record at a time, so the Java client's sticky batch has
  nothing to stick to.
- **Values.** Postman's four content types, plus protobuf (through `preman-protobuf`) and Avro
  under `preman`. Avro is written and read in the Confluent wire format, a zero byte and a
  four-byte schema id before the datum, with the schema fetched from the registry by `schemaId`
  or by subject (`<topic>-value` or `<topic>-key` unless named); the JSON-to-Avro conversion is
  preman's, guided by the schema.
- **Reads never join a consumer group.** A read asks each partition for records from an offset it
  chose (earliest, latest, a timestamp, or a number) with plain `Fetch` requests. It never sends
  `JoinGroup`, `SyncGroup` or `OffsetCommit`, so it never takes partitions from a service's
  consumers and never moves their committed offsets.
- **A read always stops.** It stops on its count (`maxRecords`, one for the first match), when no
  record arrives for `idleMs` (counted from the broker's first answer, so a broker slow to take
  the first fetch does not end a read it never asked), at `endPosition` or at the topic's `endOffset`, or when its time is
  up: `maxDurationMs`, else 30 seconds, never more than the CLI's `--timeout-request`, and never
  more than `READ_CEILING_MS`, 30 minutes. `preman.stopAfter: never` without `maxDurationMs` is a
  lint error (`kafka-read-unbounded`); run anyway, it reads until the request timeout.
- **What a read reports.** Scripts and tests run after the read stops: the pre-request chain and
  `beforeConsume` before it, the post-response chain and `afterConsume` after, with
  `pm.response.json()` the array of kept records and `pm.response.messages` the same records.
  `onIncomingMessage` does not run per record; a warning says so.
- **A read's response body is capped once.** The live ring stays as it is, 100,000 records or
  64 MiB. What leaves the reader is one response body, a JSON array of the newest kept records
  that fit both `READ_BODY_MESSAGES`, 10,000, and `READ_BODY_BYTES`, 10 MiB, the same as
  history's body cap. Scripts (`pm.response.json()`, `pm.response.messages`), the CLI, the
  reports and the window's body all read that one body. It is built once, newest record first,
  from the ring's records by reference, and never by copying the ring: a cut record comes whole
  from the spill when it fits the room left and as its preview otherwise, and the first record
  that fits in neither form ends the body, so it never has a hole. Records left out are said
  where the user sees them: a warning, the CLI's summary line (`… N in the response, M left
out`), `inResponse` and `leftOut` in the JSON report, and `pm.response.read`
  (`scanned`, `kept`, `inResponse`, `leftOut`) for scripts. The cost is that a script sees at
  most 10 MiB of a read; `pm.response.read` tells it when there was more. History keeps its own
  smaller set, the newest 500 previews from the live events, inside the same 10 MiB. A read that keeps nothing
  before its time is up, or before it goes idle, fails with exit `2`, like an unreachable broker,
  an unknown topic or a refused login; the scripts after it still run, and a failed `pm.test`
  is exit `4`. A folder or collection run reads consumers in their place.
- **Memory is bounded at every layer.** Each constant lives with the code that enforces it, in
  `preman-kafka` (`consume.rs`, `ring.rs`, `spill.rs`) and in `preman-history`:

| Layer         | Limit                                                                                         |
| ------------- | --------------------------------------------------------------------------------------------- |
| Fetch         | `KAFKA_FETCH_PARTITION_BYTES` 1 MiB a partition, `KAFKA_FETCH_BYTES` 4 MiB a request          |
| Fetch gate    | a fetcher waits while 10,000 records or 8 MiB are buffered and not yet taken                  |
| Engine ring   | `CONSUME_RING_MESSAGES` 100,000 or 64 MiB a read; older records drop and the gap is reported  |
| Record in RAM | `RECORD_PREVIEW_CHARS` 1,024 of each value; the whole value goes to the spill file            |
| Spill file    | 64 MiB segments, `CONSUME_SPILL_BYTES` 512 MiB a read, stops while the disk has under 1 GiB   |
| To the window | a frame every 32 ms of at most 500 records or 1 MiB; the page draws 1,000 rows, 500 at a time |
| Reads         | `CONSUME_READS_PER_WORKSPACE` 32 at once                                                      |
| Response body | `READ_BODY_MESSAGES` 10,000 newest kept records within `READ_BODY_BYTES` 10 MiB               |
| History       | the newest 500 record previews of a read, in the entry's 10 MB body                           |

A filter or a stop condition runs at the reader, before the ring, so a record nobody asked for
costs nothing past decoding. Only a record whose preview was cut goes to the spill file; the rest
are whole in the ring already. The spill directory is per engine process
(`<temp>/preman-kafka-spill/pid-<pid>`), deleted when the process ends a read or exits, and swept
of dead processes' directories when the first read of a process opens it. The engine streams a
read as `kafka-messages` run events through a `ReadSink`, as HTTP streams through
`HttpStreamSink`; when a frame would pass its limits the oldest records in it are left out and
counted as skipped. The CLI only buffers them and prints the kept records when the read stops.

- **Committed tests use a fake broker.** Every committed Kafka test talks to an in-process broker
  built on the `kafka-protocol` crate, on a port the test picks on `localhost`. Nothing committed
  starts Docker, a compose file or a local Kafka, and CI never reaches a cluster.
- **Live checks use a remote cluster configured outside the repository.** A live check is a test
  marked `#[ignore]`, run on purpose with `cargo test -p preman-kafka --test live -- --ignored`.
  It reads its cluster from the environment: `PREMAN_KAFKA_BROKERS` (unset: the test prints that
  it skipped and passes), `PREMAN_KAFKA_SASL_MECHANISM`, `PREMAN_KAFKA_USERNAME`,
  `PREMAN_KAFKA_PASSWORD`, `PREMAN_KAFKA_TLS`, `PREMAN_KAFKA_CA_PEM`, `PREMAN_KAFKA_REGISTRY_URL`
  and `PREMAN_KAFKA_TOPIC`. They may come from the shell or from `.env.local` at the root of the
  checkout, which `.gitignore` keeps out of git. A live check writes only to the topic it is given,
  or to topics it creates under the `preman-live-` prefix and deletes, and never prints a
  credential.
- **No company data enters preman.** Code, tests, fixtures, docs, records, commit messages and
  branch names never carry a real cluster's hostname, address, port, topic, group, subject,
  username, password, certificate or payload, nor the name of the company or service it belongs
  to. Examples are neutral: `localhost:9092`, `{{kafkaBrokers}}`, `orders`, `payments.created`.

## Rationale

The spike ran rskafka against a throwaway single-node broker with a schema registry, made for the
spike and deleted after it, before the choice was made. Every case preman needs round-tripped:
produce then fetch on plaintext, TLS with preman-tls's config, mutual TLS with the fixture client
certificate, SASL `PLAIN`, `SCRAM-SHA-256` and `SCRAM-SHA-512` on plaintext and over TLS. A
missing client certificate, a wrong password, an unreachable broker and an unknown topic each
came back as a distinct error. The murmur2 partitioner put ten keys, among them an empty-looking
`0` and a non-ASCII `é漢字`, on the same partitions a real Java `KafkaProducer` 3.9 did. An Avro
record written in Confluent wire format was decoded by the broker's own registry-aware consumer.
The spike checked for `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-musl`,
`aarch64-unknown-linux-musl` (C compiled by zig on the dev machine, musl-gcc in CI, as ring
already is) and `x86_64-pc-windows-msvc` (through `cargo xwin`): every record-076 target.

The alternatives:

- **rdkafka (librdkafka).** The reference client, with every SASL mechanism, idempotence and
  groups. It is a large C library with its own TLS stack: OpenSSL, not preman-tls, so `--ssl-*`
  would mean two implementations, and a static musl or Windows build adds OpenSSL and a CMake
  build to a release that today needs only a C compiler.
- **A client of our own on `kafka-protocol`.** That crate encodes and decodes every message, and
  preman's tests use it for an in-process fake broker. A client on it means writing metadata
  refresh, leader routing, retries, SASL and the record batch codec ourselves: rskafka is that
  code, already written.

A consumer group was refused because preman is a tool for looking. Joining a service's group
would rebalance its consumers and, with a commit, move what they read next, on a shared cluster.
A group of preman's own would leave a group behind on the cluster for every read.

A local broker in Docker was refused for the tests. It is what the spike used, and it proved the
library; as a test dependency it would put a container runtime on every machine that runs
`cargo xtask check` and in CI, for cases a fake broker answers byte for byte. The fake broker
speaks the same protocol through `kafka-protocol`, starts in milliseconds and can return what a
real cluster rarely does on demand: a leader change, a throttle, a rejected login. What only a
real cluster can show, a real cluster shows, but the one the developer already has access to,
named in their own environment. The address and credentials of a work cluster are someone's
private information, so they stay where the developer keeps them and never in a file git sees.

The memory limits exist because a topic is unbounded. A read left running on a busy topic must
not take the engine down, and a window must not try to draw a million rows.

## Consequences

- rskafka keeps a record's headers in a `BTreeMap`. Kafka allows the same header key twice and
  keeps their order; preman sends headers sorted by key, and a repeated key keeps only its last
  value. A read shows headers in that order too. Lint warns on a repeated header key.
- A produce returns the offset only. rskafka exposes neither the broker's log-append time nor the
  leader that took the write, so the produce result shows the partition, the offset and the
  timestamp preman set.
- rskafka retries a failed connection, a TLS failure and a rejected login alike until its backoff
  deadline. preman sets that deadline and names the cause from the error. The deadline is the
  request timeout, at most 10 seconds (`CONNECT_TIMEOUT_MS`): the CLI's and the window's request
  timeout is ten minutes, too long for a mistyped broker. It covers connecting, the TLS handshake
  and the SASL login, on the bootstrap broker and on each partition leader a read opens. A
  rejected login is never retried: rskafka keeps the broker's reason only in a log event, so the
  connect listens to rskafka's events, stops at the first refusal and exits 2 at once with that
  reason in the details. The cost is a tie to rskafka 0.6's log text: if an upgrade changes it, a
  wrong password goes back to taking the 10 seconds, and the fake broker's wrong-password tests
  fail.
- No OAUTHBEARER, GSSAPI (Kerberos) or AWS IAM login in this version, no idempotent or
  transactional produce, and no record batches of more than one record. Of Postman's auth types
  preman runs `noauth`, `inherit` and `sasl`; lint marks the rest as errors.
- rskafka always waits for every in-sync replica, so `acknowledgements: none` or `leader` runs as
  `all`, with a warning that says so.
- A produce lists the cluster's topics once a run, not once a record, and lists them again only
  when a topic is missing from what it listed.
- `run-start` is the time the run began, on preman's clock, against the timestamps records carry.
  A producer whose clock is behind, or a topic with `LogAppendTime`, can put a reply before it,
  and the read misses it; `beginning` with a key filter is the slower, certain choice.
- A consumer that is still reading holds a folder or collection run until it stops.
- The window holds the newest 1,000 rows of a read and pages older ones from the engine 500 at a
  time; an older page replaces what is drawn, so scrolling back costs a click, not memory. The
  engine keeps the last four reads per workspace for those pages and the full records, and a read
  past that answers that it is no longer held.
- lz4 and zstd are C code, compiled like ring and QuickJS already are.
- Without a group preman cannot show a group's lag or start where a group stopped; a read starts
  from the offset the request names.
- A read that outruns the ring loses the oldest records from memory, and says so with a gap; the
  spill file keeps them until it too reaches its limit.
- The fetch limits count bytes as the broker sends them, compressed. A compressed batch is larger
  once decoded, a fetch may return one batch larger than its limit, and up to four fetches can
  hold decoded batches before the gate counts them, so the fetch layer's bound is a few times its
  limits, not the limits themselves. The ring's bound is exact.
- rskafka reads committed (it fetches up to the last stable offset) and drops control batches,
  but does not use the aborted-transaction list a fetch returns. A record a producer wrote in a
  transaction it then aborted is shown like any other.
- The fake broker is code to keep: each protocol message preman sends needs an answer in it, and
  a difference between it and a real broker passes the tests until a live check finds it.
- Live checks run only where someone set the environment, so CI never proves the client against
  a real broker. A change to the client, the TLS or the login path is not done until a live check
  passed on the author's machine, and its evidence is described without the cluster's name,
  address or topics.
