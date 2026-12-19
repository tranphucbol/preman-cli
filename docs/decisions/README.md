# Decisions

Architecture decision records. One file per decision, numbered, never renumbered. A decision that
is later reversed keeps its file and gains a status, so that the reasoning behind the reversal has
something to point at.

These are the decisions behind the desktop app, and from 030 the pipeline that ships both of them.
The CLI's own design predates the practice. 001-062 were taken while preman was TypeScript and
Electron; those that describe how the product behaves still hold, and those about how Node, Electron
or React did it carry a status naming the record that replaced them. From 063 on they describe the
Rust repository. The migration's own decision log is archived in
[`docs/migration/`](../migration/README.md); 064-082 restate the part of it that still governs the
code, each naming the ADRs it came from.

| #                                                                          | Decision                                                                                   |
| -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| [001](001-electron-not-tauri.md)                                           | Electron, not Tauri (superseded by 063)                                                    |
| [002](002-three-processes-and-a-direct-port.md)                            | Three processes, and a direct port between renderer and engine (superseded by 067 and 068) |
| [003](003-core-stays-synchronous.md)                                       | Core stays synchronous (superseded by 068)                                                 |
| [004](004-the-app-authors-the-workspace.md)                                | The app authors the workspace, so core gains write responsibility                          |
| [005](005-yaml-document-api-and-atomic-writes.md)                          | Writes go through the YAML Document API, atomically (superseded by 069)                    |
| [006](006-never-regenerate-methoddescriptor.md)                            | The app never regenerates `methodDescriptor`                                               |
| [007](007-postman-information-architecture.md)                             | Postman's information architecture, our own visual system                                  |
| [008](008-react-and-zustand.md)                                            | React 19 with Zustand (superseded by 072)                                                  |
| [009](009-radix-fenced-and-density-retuned.md)                             | shadcn on Radix, fenced — and density retuned first (superseded by 072)                    |
| [010](010-explicit-save-and-app-state.md)                                  | Explicit save, and app state never enters the workspace                                    |
| [011](011-a-watcher-reconciles-external-edits.md)                          | A file watcher reconciles external edits                                                   |
| [012](012-one-window-many-workspaces.md)                                   | One window, many workspaces, one engine host each                                          |
| [013](013-response-bodies-stay-in-the-engine.md)                           | Response bodies stay in the engine host                                                    |
| [014](014-codemirror-everywhere.md)                                        | CodeMirror 6 everywhere, no Monaco                                                         |
| [015](015-what-v1-ships.md)                                                | What v1 ships                                                                              |
| [016](016-the-performance-budget-is-asserted.md)                           | The performance budget is an assertion, not an aspiration                                  |
| [017](017-interaction-budgets-measure-blocking-at-the-median.md)           | Interaction budgets measure blocking time, attributed, at the median                       |
| [018](018-what-goes-in-the-packaged-bundle.md)                             | What goes in the packaged bundle (superseded by 076)                                       |
| [019](019-the-failure-crosses-the-wire.md)                                 | The failure crosses the wire                                                               |
| [020](020-themes-are-generated-audited-data.md)                            | Themes are generated, audited data                                                         |
| [021](021-density-is-a-preset-and-typescript-owns-the-token.md)            | Density is a preset, and TypeScript owns the token                                         |
| [022](022-preferences-are-global-and-synchronous-at-first-paint.md)        | Preferences are global, and read synchronously at first paint                              |
| [023](023-the-parser-is-fed-a-masked-document.md)                          | The parser is fed a masked document                                                        |
| [024](024-the-console-repeats-the-response-pane.md)                        | The console repeats the response pane                                                      |
| [025](025-variable-resolution-stays-in-the-engine.md)                      | Variable resolution stays in the engine                                                    |
| [026](026-the-app-is-allowed-to-move.md)                                   | The app is allowed to move                                                                 |
| [027](027-the-app-reports-its-own-phases.md)                               | The app reports its own phases (superseded by 079)                                         |
| [028](028-the-create-dialog-asks-what-before-it-asks-name.md)              | The create dialog asks what before it asks name                                            |
| [029](029-the-engine-loads-the-send-path-on-demand.md)                     | The engine loads the send path on demand (superseded by 079)                               |
| [030](030-ci-asserts-everything-but-the-clock.md)                          | CI asserts everything but the clock, and the tag is the version                            |
| [031](031-an-authored-body-is-re-indented-not-reserialised.md)             | An authored body is re-indented, not reserialised                                          |
| [032](032-the-linux-watcher-is-partial-and-said-so.md)                     | The Linux watcher is partial, and says so in prose rather than in code                     |
| [033](033-migrating-from-postman-cloud.md)                                 | Migration reads Postman's own private API, with Postman's own token                        |
| [034](034-the-sidebar-starts-shut.md)                                      | The sidebar starts shut                                                                    |
| [035](035-the-log-contains-no-traffic.md)                                  | The log contains no traffic                                                                |
| [036](036-the-log-says-how-bad-it-was.md)                                  | The log says how bad it was                                                                |
| [037](037-the-sidebar-starts-open-again.md)                                | The sidebar starts open again                                                              |
| [038](038-a-proto-is-declared-through-a-shared-link.md)                    | A proto is declared through a shared link (superseded in part by 087)                      |
| [039](039-a-request-resolves-twice-around-the-scripts.md)                  | A request resolves twice, around the scripts (superseded by 101)                           |
| [040](040-the-app-measures-itself-only-while-watched.md)                   | The app measures itself, only while watched                                                |
| [041](041-a-throw-after-the-response-is-a-failed-test.md)                  | A throw after the response is a failed test                                                |
| [042](042-the-resolver-has-two-roots.md)                                   | The resolver has two roots, and the writer has one                                         |
| [043](043-importing-a-pasted-command.md)                                   | Importing a pasted command, behind a fence                                                 |
| [044](044-a-command-is-built-from-the-request.md)                          | A command is built from the request, not from the send                                     |
| [045](045-preman-ships-the-google-common-protos.md)                        | preman ships the google common protos (reopened by 087)                                    |
| [046](046-a-request-is-named-by-its-file.md)                               | A request is named by its file, and a run that never opened reports                        |
| [047](047-a-parsed-body-may-carry-comments.md)                             | A body preman parses may carry comments                                                    |
| [048](048-the-comment-shortcut-is-offered-wherever-a-token-is.md)          | The comment shortcut is offered wherever a `{{token}}` is                                  |
| [049](049-a-group-is-a-document-you-can-open.md)                           | A group is a document you can open, and auth is one editor                                 |
| [050](050-the-auth-block-wins-over-an-authored-header.md)                  | The auth block wins over an authored header                                                |
| [051](051-cancel-reaches-the-socket.md)                                    | Cancel reaches the socket                                                                  |
| [052](052-a-stream-is-a-response-in-parts.md)                              | A stream is a response in parts                                                            |
| [053](053-a-json-body-arrives-pretty-printed.md)                           | A JSON body arrives pretty-printed                                                         |
| [054](054-the-app-signs-its-own-updates.md)                                | The app signs its own updates, because Squirrel cannot                                     |
| [055](055-the-update-lives-in-the-title-bar.md)                            | The update lives in the title bar                                                          |
| [056](056-the-log-can-be-watched-while-it-is-written.md)                   | The log can be watched while it is written                                                 |
| [057](057-lint-restates-the-runner-rather-than-running-it.md)              | Lint restates the runner rather than running it                                            |
| [058](058-the-window-is-islands-on-a-frame.md)                             | The window is islands on a frame                                                           |
| [059](059-one-glyph-per-verb-across-both-apps.md)                          | One glyph per verb across both apps                                                        |
| [060](060-the-cli-hands-the-app-a-folder.md)                               | The CLI hands the app a folder                                                             |
| [061](061-personal-environments-live-outside-the-checkout.md)              | Personal environments live outside the checkout                                            |
| [062](062-rust-ports-are-optional-native-builds.md)                        | Rust ports are optional native builds (superseded by 063)                                  |
| [063](063-rust-and-tauri-replace-node-and-electron.md)                     | Rust and Tauri replace Node and Electron                                                   |
| [064](064-one-cargo-workspace-crates-apps-and-xtask.md)                    | One Cargo workspace: crates for the engine, apps for the front ends                        |
| [065](065-same-files-flags-and-exit-codes-only-library-text-may-differ.md) | Same files, flags and exit codes; only library error text may differ                       |
| [066](066-recorded-goldens-are-the-proof-and-never-re-recorded.md)         | Recordings of the TypeScript are the proof, and are never re-recorded                      |
| [067](067-the-engine-never-depends-on-a-front-end.md)                      | The engine never depends on a front end                                                    |
| [068](068-each-workspace-engine-is-a-process-of-the-apps-own-binary.md)    | Each workspace's engine is a process of the app's own binary                               |
| [069](069-a-yaml-edit-splices-only-the-edited-value.md)                    | A YAML edit splices only the edited value                                                  |
| [070](070-scripts-run-in-quickjs-on-bundled-library-builds.md)             | Scripts run in QuickJS, on bundled builds of the same libraries                            |
| [071](071-the-wire-is-hand-written-on-rustls.md)                           | The wire is hand-written: HTTP/1.1, gRPC on hyper, TLS on rustls                           |
| [072](072-the-window-is-a-dioxus-page-with-one-codemirror-island.md)       | The window is a Dioxus page in Tauri, with one CodeMirror island                           |
| [073](073-one-module-may-be-unsafe.md)                                     | One module may be unsafe: the macOS traffic lights                                         |
| [074](074-the-app-keeps-electrons-state-json.md)                           | The app keeps Electron's `state.json`, and runs once per profile                           |
| [075](075-the-updater-signs-one-manifest-per-target.md)                    | The updater is ours, with one signed manifest per target                                   |
| [076](076-what-ships-five-cli-targets-and-four-desktop-builds.md)          | What ships: five CLI targets and four desktop builds                                       |
| [077](077-diagnostics-without-node.md)                                     | Diagnostics without Node                                                                   |
| [078](078-webdriverio-drives-the-desktop-and-motion-is-held.md)            | WebdriverIO drives the desktop app, and motion specs hold the animation                    |
| [079](079-the-budget-is-measured-on-the-rust-app.md)                       | The performance budget is measured on the Rust app                                         |
| [080](080-readme-gifs-are-recorded-on-the-macos-host.md)                   | The README GIFs are recorded on the macOS host                                             |
| [081](081-ci-and-the-release-are-rust-only.md)                             | CI and the release are Rust only, and the cutover was a merge                              |
| [082](082-where-the-tauri-app-departs-from-electron.md)                    | Where the Tauri app departs from the Electron one                                          |
| [083](083-npm-ships-one-unscoped-package.md)                               | npm ships one unscoped package with every binary                                           |
| [084](084-a-requests-proto-is-its-schema-location.md)                      | A request's proto is its `schema.location`; declarations are a catalogue                   |
| [085](085-proto-failures-say-where.md)                                     | A `.proto` failure says where; `run` says how to fix a missing one                         |
| [086](086-an-import-warning-quotes-the-error-a-send-raises.md)             | A grpcurl import with no `-proto` quotes the error a send raises (superseded by 129)       |
| [087](087-protos-in-the-workspace-stay-relative.md)                        | Protos in the workspace stay relative, links are opt-in, and a link is compiled when made  |
| [088](088-the-requests-proto-is-shown-in-the-method-bar.md)                | A request's proto is shown in the method bar, and the engine describes it                  |
| [089](089-the-cli-names-a-proto-for-one-run.md)                            | The CLI names a proto for one run, compiles the declared ones, and lints the method        |
| [090](090-a-workspace-declares-its-include-dirs.md)                        | A workspace declares its include directories in preman.yaml                                |
| [091](091-copy-says-why-an-onmessage-script-is-left-out.md)                | `preman copy` says why an `onMessage` script is left out                                   |
| [092](092-the-app-serves-agents-over-mcp.md)                               | The app serves agents over MCP, off until turned on                                        |
| [093](093-a-proto-failure-opens-at-its-line-in-an-editor.md)               | A proto failure opens at its line in the user's editor, when there is one                  |
| [094](094-the-update-key-is-rotated-and-the-app-trusts-a-list.md)          | The update key is rotated, and the app trusts a list of keys                               |
| [095](095-the-app-keeps-a-request-history-in-sqlite.md)                    | The app and the CLI keep a history of what they sent, in one SQLite file                   |
| [096](096-settings-is-a-side-list-of-views-drawn-in-rows.md)               | Settings is a side list of views, each drawn in rows of a label beside its controls        |
| [097](097-window-notices-float-in-a-corner.md)                             | A notice with no pane of its own floats in a corner; the rest stay where they are          |
| [098](098-the-e2e-suites-also-run-in-a-headless-linux-box.md)              | The e2e suites also run in a headless Linux box, several apps at once                      |
| [099](099-agents-drive-the-windows-tabs.md)                                | Agents drive the window's tabs, and the window shows who did                               |
| [100](100-an-agents-requests-are-drafts-until-saved.md)                    | An agent's requests are drafts in the app's profile until the user saves them              |
| [101](101-a-request-resolves-once-after-the-scripts.md)                    | A request resolves once, after the pre-request scripts                                     |
| [102](102-the-app-carries-the-cli-and-keeps-it-updated.md)                 | The desktop app carries the CLI, puts it on the PATH when asked and keeps it up to date    |
| [103](103-a-form-body-lives-in-body-content.md)                            | A form body lives in `body.content`, as the Postman format writes it                       |
| [104](104-a-flow-is-postmans-flow-file.md)                                 | A flow is Postman's `.flow` file                                                           |
| [105](105-a-flow-run-is-an-event-log-in-the-history-file.md)               | A flow run is an event log in the history file                                             |
| [106](106-the-page-weighs-what-it-carries.md)                              | The page's size budget is raised to what it carries                                        |
| [107](107-logic-blocks-take-preman-ids-until-postmans-are-known.md)        | Logic blocks take `preman/` ids until Postman's are known                                  |
| [108](108-a-branch-not-taken-sends-a-skip.md)                              | A branch not taken sends a skip                                                            |
| [109](109-a-loop-is-a-frame-on-the-packet.md)                              | A loop is a frame on the packet                                                            |
| [110](110-flow-expressions-run-in-preman-s-own-sandbox.md)                 | Flow expressions run in preman's own sandbox                                               |
| [111](111-the-page-budget-takes-the-logic-blocks.md)                       | The page's size budget takes the logic blocks                                              |
| [112](112-postmans-data-blocks-and-where-their-values-come-from.md)        | Postman's data blocks, and where their values come from                                    |
| [113](113-a-request-block-takes-every-variable-its-request-uses.md)        | A Request block takes every variable its request uses                                      |
| [114](114-request-blocks-write-the-environment-when-allowed.md)            | A Request block writes the environment when Postman's setting allows it                    |
| [115](115-whether-scripts-write-the-environment-is-layered.md)             | Whether scripts write the environment is layered: block, flow, workspace, on               |
| [116](116-flows-live-in-folders-of-postman-flows.md)                       | Flows live in folders of postman/flows                                                     |
| [117](117-globals-are-written-and-the-token-box-adds-to-any-layer.md)      | Globals are written, and the token box adds to any layer                                   |
| [118](118-the-token-box-moves-a-value-between-layers.md)                   | The token box moves a value between layers                                                 |
| [119](119-readme-gifs-are-painted-in-catppuccin.md)                        | The README GIFs are painted in Catppuccin                                                  |
| [120](120-the-website-is-built-from-the-guide.md)                          | The website is built from the guide                                                        |
| [121](121-the-editors-suggest-what-the-engine-knows.md)                    | The editors suggest what the engine knows                                                  |
| [122](122-one-local-listener-mocks-and-captures.md)                        | One local listener mocks examples and captures calls                                       |
| [123](123-lint-checks-what-the-runner-parses-and-the-editor-asks.md)       | Lint checks what the runner parses, and the editor asks the engine                         |
| [124](124-kafka-on-rskafka-without-a-consumer-group.md)                    | Kafka on rskafka, read without a consumer group, in bounded memory                         |
| [125](125-the-page-budget-takes-the-mock-pane.md)                          | The page budget takes the mock server's pane                                               |
| [126](126-code-mocks-run-postmans-scripts-in-the-sandbox.md)               | Code mocks run Postman's scripts in preman's sandbox                                       |
| [127](127-the-wasm-budget-takes-the-code-mock-pane.md)                     | The page budgets take the code mock pane                                                   |
| [128](128-a-grpc-stream-is-a-request-whose-messages-are-frames.md)         | A gRPC stream is a request whose messages are frames                                       |
| [129](129-server-reflection-is-asked-at-run-time-and-never-written.md)     | Server reflection is asked at run time and never written                                   |
| [130](130-the-page-budget-takes-grpc-streams.md)                           | The page budget takes gRPC streams                                                         |
| [131](131-sql-requests-are-premans-own-kind.md)                            | SQL requests are preman's own kind, with variables placed by position and held writes      |
| [132](132-the-box-records-evidence-video-off-the-display.md)               | The box records evidence video off the display                                             |
| [133](133-sql-requests-show-the-database-they-reach.md)                    | SQL requests show the database they reach, and Format refuses rather than change a query   |
| [134](134-connections-are-edited-in-the-app.md)                            | Connections are edited in the app, one value at a time                                     |

001-015 were taken before implementation began. 016-019 were taken during it, and 017 in particular
exists because measuring the budget in 016 disproved the first way it was phrased. 020-022 came with
configurable appearance; 021 answers 009 rather than reversing it, and 020 shows that 014's "the
theme is defined once" is still true word for word. 023 came straight after, from looking at what
the newly legible syntax colours had made obvious: the grammar had been misparsing every body with
a `{{token}}` in it all along. 024 is the first that accepts duplication as the point rather than
the cost: it widens 019's event again and then renders a response body a second way, because 013's
"bodies stay in the engine" also means the engine forgets them. 025 keeps the answer to a token in
that same engine, then gives plain inputs a lighter overlay rather than turning every grid cell into
a CodeMirror instance. 026 reverses the "Motion" bullet in `docs/design-system.md` — the app moves
now — and the reversal cost a one-frame transition suppression guard in `appearance/apply.ts`,
without which a theme switch would start a colour transition on every mounted control at once. 027
is the first to answer 016 with an instrument rather than a number: opening a large workspace was
slow, nobody could say which of the three processes was slow, and 002's port turned out to have no
way to ask the one that was. It also has to say why it is not 017 — wall-clock phases and
attributed blocking time measure two different questions — and it admits, in the record, that its
own new budget row is gated well above its goal. 028 is the smallest of them and reverses a rule
that was never written down as one: a `Do not simplify them into a toggle` comment held for exactly
as long as the dialog had two answers, and a folder made it three. It is here rather than in a diff
because the comment's own argument — that a protocol is not a setting you change later — survives the
reversal and picks the new shape. 029 is the first thing 027's instrument found that was worth
fixing rather than explaining: the engine spent 4.8 seconds of a cold launch evaluating faker,
grpc-js and chai before it could answer a question about YAML files, and 016's cold-start row is
defined to discard exactly the launch where that is visible. It is also the first to move a function
between modules for what the module's imports cost rather than for what the function does, and the
first whose gate is a source-graph assertion instead of a number — because the number it would
assert is only observable on a machine whose page cache has just been destroyed. 030 is the first to
take something away: 016 said every budget row is a test that fails, and it turns out a shared
two-core runner cannot hold a row with 26% of headroom, so the three clock budgets are skipped in CI
and the only perf gate that survives there is 029's import graph — the one 029 built to be
machine-independent for a different reason. It is also the first record about how the repository
leaves the repository, and it answers that with the tag: nothing is committed between releases,
because a bump that can be committed is a bump that can disagree with the tag it was released under.

031 is the second record to answer 023, and the first to refuse a shortcut on the grounds of what it
would send: the app already had a JSON formatter, and reusing it on a body somebody is still writing
turns a bare `{{token}}` into `0` and a twenty-digit id into a rounded one. It costs a hand-written
scanner and inherits 023's two holes as two bodies that decline to format, and it says so in the
record rather than only in the module.

032 is the first record written because a pipeline found something. 030's second run failed on ubuntu
and not on macOS, and underneath was a watcher that Node accepts recursively on Linux and then backs
with one inotify watch per file, so the atomic save in `workspace/atomic.ts` quietly drops the watch
on everything the app has touched. It is not fixed, because every fix costs either the perf budget
or the design 016 and this function's own docblock already settled, and 018 does not ship the app
there. What is fixed is the comment that claimed the opposite, which is the part that could have
cost someone a day.

033 is the first record about getting a workspace in rather than about what happens to one once it is
here, and the first whose main dependency is another vendor's undocumented surface. It takes the
transport preman was built to avoid needing — Postman's own private RPC proxy, with the token borrowed
from a signed-in desktop window — because the documented API cannot see the gRPC requests that are the
README's first paragraph. It says in its own consequences that it will break without notice, which is
the point of writing it down: the next reader will find a broken feature and needs to know it was
built that way knowingly, and where to look. It also applies 029's argument to a second process, and
declines to invent the `.proto` that 006 forbids inventing.

034 is the first record to give something back rather than add something, and the first whose whole
cost is discoverability. It reverses no earlier record — 007 put the tree on the left and it is still
on the left — but it does answer 007 on a question 007 did not ask, which is whether the pane should
be there before you have asked for it. It takes the console drawer's arrangement wholesale, down to
sharing 024's footer with it, and it is the second time the perf suite has had to be told what the
app now looks like at launch. It is also the first record to amend the motion rules rather than obey
them: a horizontally collapsing pane has no transform that expresses it, so it tweens `flex-grow` and
says in its own text why 017's argument survives that — the spend is one pane for 180ms on an
explicit gesture, which is the test a progress fill fails. The fence moved with it, since the one
that existed read components and would never have seen a rule in `app.css`.

035 is the first record about what the app writes down about itself, and the first whose substance is
a prohibition. It exists because the same properties that make the engine the right place to resolve
a `{{token}}` (025) and to hold a response body (013) make it the one process whose output cannot be
logged: a traffic log written by it is a credential file the user never enabled. So the file is
unconditional and the content is fenced, which is the opposite of the usual trade, and it leans on
024 to say where a request actually goes when you want to look at one. It is also the first record to
put something outside `userData` on purpose, and the cost is a file two renames deep that answers
nothing about last week.

036 is the first record to amend another rather than reverse it or extend it, and 035 is nine days
old. It exists because 035's file turned out to be right about what it must not hold and quiet about
most of what went wrong: opening a real workspace and picking a method put three failing specs in a
banner and nothing in the log, because the engine host turns every failure into a response and a
response is not a record. Fixing that meant relaxing 035's path clause, since the warning is made of
paths — so this is also the first record whose cost is a privacy one taken knowingly rather than
avoided, and it says so in its own text. The levels are the smaller half: four, no `debug`, and no
filter, because a level you can turn off is the switch 035 already refused. The tag the engine
prefixes its lines with is the same argument as 027's shared phase names, applied to severity: two
processes, one file, and no guessing at the boundary.

037 is the first outright reversal in the set, and it reverses the newest record but one. 034 kept
its file and its argument and changed its status, which is the convention working as intended: the
pane's default has now been argued twice and both halves are here to read. It also demonstrates what
034 was buying, which 034 could only assert — with the tree mounting in the first render again, the
5000-node start-up budget went from comfortable to marginal, and the record says so rather than
quietly moving the number.

038 is the first record to take up something an earlier one built, measured and threw away. 033
implemented symlink-rewriting for the migrator, watched it take 28 resolving requests to 82, and
rejected it anyway, because a migrated file should say what Postman said. That half stands and
migration still writes Postman's paths verbatim; what 038 changes is that a person choosing a file
and confirming a named plan is not a migrator rewriting 188 requests nobody has read. It is also the
second record after 036 whose real subject is a bug the feature would have spread: `deriveIncludeDirs`
stopping at the workspace root, which 033 had already named in prose as the reason most migrated
protos still failed, and which nothing asserted until now. The cost it states plainly is the one it
was warned about while being chosen — a repository-local workspace stops being self-contained — and
it keeps that cost rather than special-casing it away.
039 is the first record about what the engine puts on the wire rather than about the app around it,
and the first taken from a bug report rather than from a design question. It answers what 025 left
open without contradicting it — 025 said every answer about a token comes from the engine, and said
nothing about when the engine is asked. The interesting half is what it declined: Postman's own
order, one pass after the scripts, was refused on the size of the restructure and named in the
record so that the next reader reopens it deliberately. Its cost is stated as three fields that
still resolve once and a duplicated key that resolves once, which is the shape of an honest partial
fix rather than a claim of completeness.
040 is the second record to answer 016 with an instrument rather than a number, and it is 027's
argument moved from launch to steady state: the idle RSS row's gap between a 250MB goal and a 450MB
gate is a per-process fact the app could never show anybody. It is also the first record whose
central decision is when _not_ to run — the sampler holds no timer unless a pane is looking at it,
because 017 already found 7-16ms of ambient blocking in the idle app and because the idle RSS
assertion would have measured the sampler that motivated it. The cost is stated plainly and is the
one thing the feature cannot do: a spike you were not watching is gone. It reports `workingSetSize`
uncorrected for the same reason 032 fixed a comment instead of a watcher, and it is the first record
to argue _for_ a second indicator against `Progress.tsx`'s "there is exactly one of them" — allowed
not by exception but because that rule is about a proportion and a sparkline has no denominator.

041 is the second engine record taken from a bug report, and like 039 it is about the moment either
side of the scripts rather than about the app. It is the first to argue that an error should be
demoted: a post-response throw stops being a dead run and becomes one failed assertion about a
response that had already arrived, which is what the reporters were always able to say and were
never given. Its mechanism is a listener rather than a new return type — the sandbox already
announced every assertion as it happened, and 039's lesson about not restructuring what already
works applied twice over, once to `runScript`'s throw and once to `PremanError.abortsGroup`, which
was already the flag that separates a request's own failure from an inherited one. The cost is
stated as the thing the fix buys and cannot un-buy: a script that throws halfway now persists the
variables it set before it threw.

042 is the first record to reopen a cost another one accepted knowingly, and it does it without
reversing anything: 038 priced "a repository-local workspace stops being self-contained" and named
the mitigation as a link named after the repository you just cloned, and 042 observes that a name a
person can act on is a name the resolver can act on. So the file keeps 038's single canonical
spelling — including from the method picker, which is why the writer's second boundary shipped in
the same phase as the reader's fallback rather than after it — and only what is _read_ gains a
second root. It is also the first to argue that a repair should stay visible after it stops being
needed: a link a repo-local workspace no longer needs is still needed by a workspace elsewhere, so
`via` distinguishes the two rather than letting the row read as plain healthy. Its costs are stated
as the two it cannot avoid: a deliberate repoint is overridden for a workspace inside a matching
clone, and a clone whose directory was renamed still gets nothing automatic — compensated only by a
pre-filled path, which is a suggestion and says so.

043 is the second record about getting something in, and the first about getting one request in
rather than a whole workspace. Where 033's hard part was another vendor's undocumented transport,
this one's is another program's command line: every short option preman defines is also a curl
option, three of them take a value on both sides, and `parseArgs` reports nothing when it eats a
request body as a workspace path. So it is the first record whose central decision is a papercut
accepted on purpose — the `--` fence is a rule the terminal has to teach, it has no cure, and the
reasoning is here rather than only in the refusal message. It is also the first to make a plan the
unit that crosses 002's port for a write rather than for a read, which is what lets the pane show
the exact document before a file exists and what constrains that document to be clone-safe. The
rest is deliberately not new: it writes through 033's own shaping functions so an imported file and
a migrated one cannot be told apart, it declares a pasted `-proto` through 038's link because a
person confirming one named plan is exactly the case 038 drew the line for, and it declines to
invent the descriptor 006 forbids inventing — which is why a reflection-only paste is written
knowingly unrunnable and says so twice, once at import and once at send, until 129 made it a
reflected request. The costs it states are
the two it cannot argue away: one command per paste, because the protocol has one `nodeId`, and a
pasted credential written where it was pasted, because every place to move it to is a guess.

044 is 043 read backwards, and the first record whose subject is a thing preman deliberately does
_not_ do: it renders a request as a command without sending it, without running a script, and
without inventing anything. That refusal is the decision — running a pre-request script to build a
command would make the act of copying write an environment file — and it is why the record's
central artifact is two lists of what is missing rather than the words themselves. It is also the
first to state that core cannot tell a secret from a variable and to answer that by naming instead
of redacting: `revealed` reports every substitution and its scope, and sorts an inherited
credential first, because a token the request never mentions is the one nobody would have looked
for. Three refactors fall out of 029's rule rather than out of this feature — `api/selection.ts`
and `workspace/request-file.ts` exist so a copy can pick a target and read a request without
loading a transport — and two types grew a field, `TlsCertOptions.paths` and
`ResolvedMethod.protoPath`, because the resolver knew which file it opened and had never been
asked to say. In the app the command is an aside beside the editor rather than a dialog over it,
which forces the other half of the record: it is planned from the draft, so `plan-command` carries
the document being typed and not the one on disk. The cost it cannot argue away is the sharpest one
in this directory: a request whose header is set by a script copies to a command that is wrong,
says so in a caveat, and stays wrong until the Console entry point 024 already has a place for
exists.

045 is the third record about where a proto's imports come from, and the first to answer with
files this repository carries rather than with a rule about the ones it finds. 038 and 042 both
took the include dirs to be ancestors of the spec, which is a walk that climbs — so it can reach a
repository's own tree and never a sibling one, and `import "google/api/annotations.proto"` had no
way to resolve at all. The alternatives were all cheaper: protobufjs already ships two of the files
in its own package, `protobuf.common()` looks like a registration point for the rest, and an extra
include dir in `preman.yaml` would have been a day's work. The first covers a quarter of the
imports observed, the second cannot be reached because the map is checked against an
already-resolved absolute path, and the third asks every user of every workspace to perform the
same setup — the objection 038 raised against per-machine paths, arriving from the other side. So
59 files are vendored closed under `import`, and the two costs are stated rather than solved: one
of them, `google/api/service.proto`, does not load anywhere, for a reason that reproduces with the
directory deleted; and the root is appended last so a repository's own copy still wins, which means
two workspaces on one machine can resolve the same import to different files and neither will
mention it.

046 is what a workspace with two requests named `Freeze` in one folder proved: the rule that
ambiguity is an error and lists its candidates degenerates when the candidates render as the same
string, and there is no third option — every selector tier matched display names, so neither
request could be run by any string at all. The fix is that the unique thing was always there and
unused. A file is unique, stable, and openable, so `RequestEntry` carries it, a selector tier
matches it, and only the rows that collide are labelled with it; the alternatives were an ordinal
in the path, which changes when a sibling is added, and rejecting the duplicate at load, which
would make a workspace preman's own import wrote unloadable. The window had it worst and knew it
best: `nodeId` is a file and was being converted back into a name before being handed to core.
The second half is the one to reopen if it ages badly — the engine host now emits `RunEvent`s core
did not, for a run core declined to start, because the host is the only layer holding both the
node the window asked for and the throw. It reuses 019's `build` stage rather than adding a
`selection` one, on the grounds that the reader's question is still "did this reach the wire".
What it buys is the literal complaint that opened it: a request that failed before the run began
now paints a failure instead of leaving the previous response on screen with nothing said. What it
costs is that `preman list` still prints both rows identically, so the duplicate is only visible
once you have already tripped over it.

047 is the same workspace's second complaint and the more embarrassing one, because the first
answer to it was written, tested and then reversed. Two commented-out fields made a gRPC body
unparseable, and the strict reading — refuse it, list the offending lines — was defensible right up
until you notice that Postman's body editor accepts comments and drops them, so the file was
correct for the tool that wrote it. A comment is not the ambiguous half of a document; it is the
half everything in this space already agrees is not data, so there was no guess to protect the
author from. The removal reuses 023's length-preserving mask, which buys the thing deletion would
have put at risk: when a body fails to parse for some other reason, the engine's position still
points at the author's line. Its first draft said "the gRPC body alone" and was wrong within a day,
which is the more useful half of the record: the rule is what preman parses, so GraphQL variables
were always on the same side of it and a raw HTTP body — bytes the far end defines and preman only
interpolates — was always on the other. The editor had to follow the engine or call a body broken
that was about to be sent, and the sharp end of that was not colour but Beautify, which refused a
valid body and blamed two token mistakes that were not in it. So the scanner is written twice, once
each side of the renderer fence, which is the right duplication: it is a definition of JSON's
syntax and not any behaviour of preman's. What it costs is that preman now accepts a superset of
JSON, so a body that round-trips here is not proof that the file is JSON.

048 finishes what 047 started and is mostly a story about how little was missing. `Cmd+/` had been
bound the whole time — `defaultKeymap` binds it to a command that asks the language for its comment
markers and gives up quietly when there are none — so the shortcut worked in scripts and in YAML
and did nothing in the one editor that had just been taught to paint a comment. Two markers, read
out of the scanner rather than restated, so the toggle cannot write a form the mask would fail to
recognise. The part worth reopening is that it is offered in the raw HTTP body too, which 047 puts
firmly on the other side of its line: those bytes go out verbatim, so `//` typed there reaches the
server. The alternative — a flag threaded from the two panes that parse — was written out and
rejected, on the grounds that it makes a keystroke conditional on something invisible while leaving
the louder signal, the colour, saying the opposite. If that turns out wrong, the thing to change is
the painting and not the shortcut. Its smaller consequence is that `test/` can now spell
`@codemirror` at all, aliased for the same reason `electron` was: `toggleComment` is a
`StateCommand` and wants a state, not a window, so the assertion can be the document that comes
back instead of the constant that went in.

049 is two decisions because one of them could not be taken alone. The Auth tab could not author
auth — it declined to name the credentials of the four schemes core supports, and it rejected the
array shape that ADR 033's migration writes, so a migrated request authenticated on the wire and
showed an empty tab — and its hint said the empty type inherits from the folder without ever
naming the folder. Telling the truth about the second required somewhere to send the reader, and a
group was the one document this app could read and not open. So a collection became a tab, its
Auth pane is the request's pane imported rather than reimplemented, and the inherit arm names the
ancestor as a button. Its costs are named in the file: choosing `Inherit from parent` deletes the
block, because the absence of the key is the only spelling of inheritance the format has; and gRPC
still has no Auth tab, which was a defensible trade when the credentials editor did not exist and
is now merely a thing that was not asked for.

050 came out of 049 immediately, and from a real workspace rather than from reading. Once the Auth
tab showed the block it was holding, one request showed a correct bearer token beside a header
reading `Authorization: Bearer $KEY` — shell syntax preman sends literally — and the header was
winning. Reading `postman-runtime` settled it: every authorizer removes the authored header before
adding its own, so Postman has no precedence rule here at all, and preman's opposite direction had
a warning but no ADR and no comment, four lines above a reference sentence claiming Postman
alignment for inheritance. So the block wins, replacing in place under core's spelling of the name,
and the Headers pane says so before the send — which is where Postman shows it too. It is a
behaviour change for any workspace that declares both, with the warning as its only notice, and it
flipped the two tests that had asserted the old direction.

051 is the first record to reverse something that was never argued for, only admitted. `cancelRun`
carried a comment saying core had no cancellation and that Phase 2 had deliberately not added one —
a true description of a Cancel button that stopped the reporting and let the request finish. It held
up as long as every response was finite, because `--timeout` destroys the socket even when nobody
asks. Streaming removes that floor: a `text/event-stream` ends when the server says so, the exchange
timer has to be cleared for it, and a Cancel that only looks away would leak one socket per press
into a process with no reference left that could close it. So the signal now goes all the way down —
including into `pm.sendRequest`, which is the other place a cancelled run can still be holding one.
The alternative, killing the utility process, was rejected for taking the whole workspace with it
(012). What it cost is small and specific: a function that exists only because `aborted` is readonly
and the compiler would otherwise narrow it across the `await` the second check is there for, and a
gap of up to one script timeout when the cancel lands inside `node:vm`, which is bounded where the
socket was not.

052 is what 051 was clearing the way for, and its shape is one optional argument: a caller of
`invokeHttp` that passes a stream sink gets a `text/event-stream` read as it arrives, and a caller
that passes nothing gets the buffered exchange it always got. That the desktop passes one and the
CLI does not is the record's real content. Handing over a sink means giving up `timeoutMs` after the
head, which a window can afford because someone is watching and there is a button, and which CI
cannot afford at all. The head therefore goes out early carrying `headersMs` and no `durationMs`,
which loosens the event contract enough to be worth writing down: `response-head` is no longer the
last word, and `stream-end` exists to deliver the number it could not carry. The frames are batched
in the engine on a 32ms tick, because the renderer loses a race against a token stream long before
the network does, and the window keeps a bounded ring of the newest thousand for 013's reason,
which does not weaken just because the bytes arrived in pieces. Two costs are worth knowing before
reading the code: a gzipped event-stream is read the buffered way and says nothing about it, and a
cancelled stream ends as a success with a warning where a cancelled request ends as a transport
failure — the same word, one function apart, meaning two defensible but different things.

053 moves a default rather than adding a capability: the pretty-print toggle had been one click away
on every response, and every API preman is pointed at returns minified JSON. What is worth reading is
not that JSON is now formatted on arrival but that the automatic pass reuses the toggle's own
predicate and its own two-megabyte limit, refusing a second, lower threshold that would have been
cheaper and would have produced a state nobody could explain — a toggle offered, enabled, and silent.
It costs a repaint, because gating the first frame on a round trip would have been the worse trade,
and it narrows 013 by name: the pane will still not hold a body, except this one, up to the cap the
reader could always have reached by hand.

054 is the first record whose decision was forced rather than chosen. 018 signs the app ad hoc, and
an ad-hoc-signed bundle can never satisfy its own previous designated requirement, so Squirrel.Mac
— which every Electron updater delegates to on macOS — is not misconfigured here, it is
structurally unavailable. What is left is a signature preman owns, and that is the whole cost of the
record: the project now operates a distribution root key with no Gatekeeper behind it and no
revocation path, mitigated by custody rather than by code. 018 keeps its file and its number and
gains one line saying which of its consequences stopped being true; 002 finally has the updater it
assigned to main in the first week. Two risks are named and were deliberately not spiked — whether
macOS 26's app-bound data protection lets a self-updated build read its own `state.json`, and
whether TCC re-prompts — and the phase 0 change to `store.ts`, which is worth having on its own,
is what will tell us if the first one bites.

055 is a retraction inside 054 rather than a new capability. The updater shipped announcing itself
with a bar across the window, which meant `Banner` — the component `design-system.md` files under
"saying something went wrong" — grew a tone whose whole job was to say nothing was wrong. The
argument was legible in the pixels: a release announcement was the same width and the same shape as
a dead engine, and it charged a permanent row of the window for as long as the user's answer was
"not now". Moving it into the title bar costs the guarantee that the user sees it — accepted on
purpose, and the honest half of the trade — and buys back two things the bar could not have: the
accent stops needing a carve-out, because in the chrome the chip really is the thing you came to
press, and `downloading` becomes showable at all, since a control reporting its own press in place
is the opposite problem from a strip reporting it back at the presser. The third tone and its icon
are deleted rather than kept warm.

056 is the first amendment made _by_ an invariant rather than to one. 035 refused to render the log
in one sentence of its Consequences, and the clause after it — that the file contains nothing worth
redacting, by construction — is exactly what makes the refusal unnecessary: a window drawing the
file decides nothing the writer had not already decided. What is bought is the question Reveal
cannot answer, "what happens when I do this", which a file manager turns into a loop nobody runs
twice. The cost is that loosening 035's rule about what may be written is now a reversal of two
records, and the second has a window in it. It deliberately does not copy 040's shape: the sampler
stops when its pane unmounts because a reading nobody is watching is worthless, and a log line
nobody is watching is the only kind worth having.

057 writes the runner's rules down a second time. preman already knows that `body.content` beside
`body.formdata` is ignored — `buildBody` returns warnings next to its bytes — but only ever says so
while a request is going out, which is both too expensive and, for a mutating request, not an
affordable question at all. The workspace that prompted it had multipart parts under `body.content`:
the schema passed them through, the desktop grid painted nothing, and a run would have POSTed no
body and no `Content-Type` while staying silent. `preman lint` therefore restates the checks
statically and grades them, error against warning, with `--strict` for CI. The cost is the
duplication, paid down by naming each rule and pinning it to the branch it mirrors; the thing
deliberately not attempted is variables, because a `{{token}}` a script sets at run time is
unresolved at rest for good reason.

058 is ported from another app rather than argued from scratch: TableCraft's
decisions 141 and 150, taken together. The panes become rounded `canvas` islands on a `frame` that
no theme declares — it is stepped from `panel` until it reaches JetBrains' 1.2:1 against `canvas`,
stopped early where the chrome's text would fail the audit, with a `line` edge making up whatever
separation the cap cost. A frame token was refused because 42 of the 43 themes are generated from
palettes that have no such colour; JetBrains' own frame was refused because it misses its own floor.
Islands is the default and Classic a setting, density gains a gap and a radius, and every floating
surface takes its radius from one ladder with two shadows keyed on the colour scheme. The gutter
deliberately does not follow the radius, because at 12px it already clears it. The cost is about
10px each way of the window, a rounded clip over the virtualized panes that has to be read against
the perf budgets, and README media that is stale until it is re-recorded. No control moves:
TableCraft's stripes were drafted and dropped, so the toggles and the environment picker stay put.

059 follows TableCraft again, this time glyph by glyph: every verb the two apps share draws the same
Phosphor mark, and Send, Run and Cancel take TableCraft's rounded run glyphs. Two swaps fix preman's
own mistakes on the way — Copy and Duplicate had shared one glyph, and Format wore the braces the
body is made of. Icons go to 16px in every density and weight starts to mean something: filled
beside a label or on a status, bold to confirm a copy. A density token for the size was refused
because no preset varies it; the cost is relearned glyphs and stale README media.

060 lets the terminal open a workspace in the window. `preman open` asks LaunchServices for the app
by bundle identifier, which starts it or hands the running one an `open-file`; the app also reads a
folder off argv. A single-instance lock was refused because on macOS it adds nothing and would
make `bun run desktop` defer to the installed build, and a URL scheme because `open-file` is
already the operating system's message for the same thing. The cost is a macOS-only command and a
bundle identifier spelled in two places.

061 gives environments a second home outside the checkout, under the user's config directory keyed
by the workspace's absolute path, so a personal token never becomes a file in someone else's
repository. A gitignored folder was refused because it needs every repository's cooperation, and an
override layer because it adds a scope. It also fills the collection scope from the collection's
definition, never written back by scripts. The cost is personal environments orphaned when a
checkout moves.

062 lets a hot core function have a Rust port under `crates/`, checked against cases recorded from the
TypeScript, loaded as an optional Node-API build for the CLI and the desktop engine. The TypeScript
stays as the reference and the fallback when no build loads. Per-platform npm packages were
refused in favour of five builds in one package. The cost is about 1MB per platform in every
bundle, a Rust toolchain in CI and the release, and YAML error wording that differs from the
TypeScript's. 063 supersedes it: the Node-API builds are gone, and the TypeScript reads
every header itself again.

063 replaces Node and Electron with Rust and Tauri, and supersedes 001. Scripts run in an embedded
QuickJS on the same library builds, so 001's argument is answered rather than overruled; gRPC is a
hand-written HTTP/2 client kept to grpc-js's wire. Every unit was recorded from the TypeScript and
diffed against it, and the CLI replays 741 recorded invocations. The TypeScript stayed as the
reference until the migration branch deleted it and was merged. The cost is library error text that
reads differently, an en-US-only `Intl` in scripts, and a desktop app that rides each platform's
webview.

064-082 are the migration's own decisions, condensed: seventy-seven ADRs taken one round at a time in
[`docs/migration/DECISIONS.md`](../migration/DECISIONS.md), regrouped by what they govern now, and
each citing its sources. They are records written after the fact rather than at the moment of
choice, so each states what the choice cost as it was measured then. 064 is the shape of the
repository and 065 the contract it keeps: same files, flags and exit codes, with library error text
the one thing allowed to differ — and 069, splicing YAML edits, the one place the bytes change on
purpose, which is what 005 was reaching for and could not get from the Document API. 066 is the
proof: the recordings of the TypeScript stay as cargo tests and are never re-recorded, because once
the TypeScript is gone they are the only evidence the port equals it. 067 and 068 split 002: the
renderer fence becomes a layering test and a wasm build that cannot link the engine, and the engine
host becomes a process of the app's own binary because a thread cannot survive an abort. 070 and 071
are the engine's two hard parts, the sandbox and the wire, each hand-written where a library would
have changed what users see. 072 is the window, and supersedes the React and Radix records while
keeping 014's editor as the one JavaScript island; 073 is its single `unsafe` module. 074 and 075
carry the Electron app's users over: their `state.json` read in place, and an updater that reads the
Electron app's own manifest name on darwin-arm64. 076 is what ships, 077 what the app can say about
itself without Node, 078 how the window is tested on WebKit, 079 how the budget is read now that
there is no Chromium to read it from, 080 how the README is filmed, and 081 how the switch happened:
by merging, with no switch left behind. 082 lists the places the rebuilt window deliberately differs
from the Electron one, so that a parity report against any of them finds its answer.

083 came with the first Rust release: 0.10.0 could not publish 076's scoped platform packages, so
npm ships one unscoped `preman` again, as it did before the port, with all five binaries inside.

084 came from a review of the proto workflow: Send and Generate read different protos, so it
makes the request's own `schema.location` the one schema both use, and turns 038's declared
specs into the picker's catalogue.

085 came from the same review. It changes preman's own words on purpose, against 065: a `.proto` that does not load says where,
a missing import names the file it probably meant, and `run` gives a missing `schema.location`
`lint`'s hint. The recordings stay; the new text is kept as known differences beside them.

086 came from the same review: a grpcurl paste with no `-proto` warned of an error a send never
raises, and now quotes `no usable schema for`, kept as known differences the way 085 keeps its own. 129
supersedes it: that paste now imports as a reflected request, with no warning.

087 is that review's item 5. It supersedes 038's uniform rule in part: a proto in the workspace's
own checkout is declared relative and needs no link, a link is opt-in for it, a link's root is
derived from the file's imports, and `protos link` reports what compiles and fails when one does
not. The cost is two path styles in one `resources.yaml`.

088 came from the same review: the request's proto, invisible in Settings, is a chip in the method
bar, described by one read-only engine call, and a request with no method says so before Send.
089 is that review's CLI item: `run --proto` and `--import-path` for one run, `import grpcurl`
keeping `-import-path`, `protos --check`, and lint's `grpc-method-unknown`.

090 closes that review's item 3: a workspace lists extra include directories under
`protos.includeDirs` in `.postman/preman.yaml`, after the derived ones and before the bundled google
protos, which the Protos pane writes. It reverses 045's rejection of a user-set include dir, since a
committed file is set up once rather than by every user; the cost is a second place that says where
imports come from.

091 closes that review's item 11: `preman copy` gave an `onMessage` script the reason meant for a
script that sets a header, and now gives it its own, kept as known differences like 085's.

092 gives agents a way in: the app serves MCP on `127.0.0.1` behind a token, with its own binary as
a stdio bridge, and asks separately before an agent may run or edit. It lives in the app rather than
in the engine or the CLI because the app already holds the warm engines and the window that shows
what the agent did.

093 makes 085's place something a click reaches: the shell finds an editor that takes a line
(`$VISUAL`, `$EDITOR`, then the known CLIs installed) and opens the failing file there, from every
surface that shows a proto failure's location. Without one the file opens in its default app and
the label no longer names the place.

094 replaces 054's signing key after it was lost: 0.12.0 is signed with a new one, installs on
older builds update by hand once, and the app now trusts a list of keys so the next rotation can be
shipped ahead of the switch instead of stranding anyone.

095 builds the response history 015 deferred, now that 092 lets agents send requests too: the
shell records every request a run sent from the events it already sees, marks an agent's runs with
the client and the reason it gave, and keeps it all in one SQLite file in the profile, beside
`state.json` and readable by the user alone. `preman run` writes the same file, so a request an
agent sends from a terminal shows in the app too.
096 redraws Settings: a side list of views grouped by purpose, and every view in rows of a label
beside its controls, with switches for what turns on and off and a confirmation before the MCP
token is replaced. 097 says a failure where it went wrong: a request's in its editor, a setting's
above its view, and only what has no pane of its own (the engine's state, the tree, the palette, a
file) floats as an alert in the workspace's bottom-right corner (or top right, from Settings)
instead of a bar that pushed the whole workspace down.

098 takes the e2e suites off the user's screen: `cargo xtask e2e headless` runs them in a Linux
container under Xvfb, with openbox for focus and one display per app so several spec files run at
once. It is the WebKitGTK run 078 left for later; perf and the README media stay on the Mac.

099 lets agents drive the window: tools that open, read, edit, send and close tabs, located by
collection and folder, asked of the page and answered within 5 s, opening in the background unless
the user chose otherwise. The window says what agents are doing with a chip in the status bar, an
Agents section beside Collections and Environments in the sidebar, and a robot mark on what an
agent opened or edited.

100 keeps what an agent writes out of the collection: a request it creates or edits is a draft in
the app's profile, shown as a grey or marked row where it will go, sent as it stands without
writing a file, and written only when the user saves it.

101 takes the order 039 refused: a request's pre-request scripts see it as authored,
`{{variables}}` and all, and everything on the wire, the auth block included, resolves once after
them, as Postman does, for HTTP and gRPC alike. It came from a query string that carried the
previous run's id; its cost is that a script reads templates where it used to read values.

102 puts the CLI inside the desktop app: the release CLI is embedded in the app's binary, so every
update carries it on every platform, Settings → Command line installs it on the PATH without an
administrator, and each newer app that starts brings the installed copy up to date.

103 reads a form body from `body.content`, as the Postman format writes it: `urlencoded` fields and
`formdata` parts alike, in the runner, lint, the Body tab and `pm.request.body.formdata`. preman's
own `body.urlencoded` and `body.formdata` keep working, but lint asks to move them, because Postman
drops them and sends no body.

104 makes a flow Postman's own `.flow` file under `postman/flows/`: preman runs the kinds it knows,
keeps every other node and key byte for byte, writes by splicing one value, and stores its own kinds
in `flow.nodes` under the `preman/` namespace. The format comes from public sample files, not from
the Postman app; whether Postman keeps `preman/` nodes on save is unverified, and if it does not the
cost is a move to `flow.modules["preman"]`.

105 records a flow run as the events it emitted, in the history file beside the requests: three
tables and a migration, a replay that is the live run's own code path, and a run bounded by a
kept-items rule rather than by how long it ran, so the middle of a long unmatched stream is lost
unless `--log` kept it.

106 raises 079's size budget for the embedded page to 3.75 MiB of wasm and 4.75 MiB in all. The
page was already 3.17 MB of wasm against 2.5 MiB before flows, since no CI workflow weighs it; the
flow canvas adds 589 KB, and getting back under would mean cutting more than the canvas weighs. The
cost is 0.6 MB more wasm for the webview to compile; a size pass or a lazily loaded canvas reopens
it.

107-110 came with the flow's logic and loop blocks. 107 writes Evaluate under Postman's own id and
the other eight under `preman/`, because the export that would name Postman's ids was never made;
each descriptor has `aliases` so the rename is a reading change first. 108 sends a skip down a
branch not taken, so a run ends when the work is done rather than stuck, and a flow that wired a
request's Failure output now completes where it used to stop. 109 puts a loop's frame on the packet
instead of running each pass as a sub-graph, so one card stays one node, and bounds a polling cycle
with `--max-loop`. 110 runs TypeScript and FQL in the QuickJS preman already has, on a thread of its
own, and accepts that its JSONata and Luxon subset may answer a query at an edge differently from
Postman. 111 raises 106's page budgets to 4 MiB of wasm and 5 MiB in all: the rest of flows had
used all but 6 KB of 106's headroom, and the blocks add 85 KB of wasm.

112 brings Postman's Data group: `value/reference@2` becomes Select, the constant it used to be
becomes String, Number, Bool, Null, List or Record, a Get Variable is wired to its Create Variable
by the engine so that loops and skips treat it as a wire, dates are milliseconds in UTC, and a
configuration's `{{variables}}` come from `--var` and the run's environment.

113 gives a Request block an input for every `{{variable}}` its request uses, read from the request
when the flow compiles, instead of one per entry the flow wrote; a variable nothing binds still
comes from the environment, and Postman's empty `{kind: null, value: null}` entry no longer sends
`null`.

114 makes a Request block write what its scripts set in the environment to the environment file
when Postman's "Allow scripts to update environment variables" is on, as `preman run` does; a block
without the setting does not write, a block preman adds starts with it on, and `--no-save` holds for
a whole flow run.

115 layers that setting: a block's own key, else the flow's default, else the workspace's, both
kept in `.postman/preman.yaml`, else on; new blocks inherit, and a write refused says which layer
refused it.

116 puts flows in folders the way Postman's Local View writes them, plain subdirectories of
`postman/flows`; a rename or a move refuses a taken name, and every place that writes a flow's path
down follows it: `preman.yaml`, Postman's resource files, Module blocks, the history and the page.

117 makes globals writable, so the token box for an undefined name offers Postman's Add to:
the chosen environment, the tab's collection and globals, winner first, with the environment chosen
from inside the box when none is.

118 turns the box's _Value in_ label into a layer picker, and lets it move the winning value to
another layer, removing it from its own: preman's first removal of a variable.

119 records the README GIFs in Catppuccin Mocha, seeded through the profile and checked on the
canvas, and copies them over `docs/media/` once every scene passes; 080 copied them by hand.

120 publishes the guide as a website on GitHub Pages, generated from `docs/` at build time with no
copy of its own, coloured by the app's Catppuccin tokens and laid out after Raycast's `DESIGN.md`,
and deployed when a release is published.

121 makes the editors suggest as you type: variable names after `{{`, header names and values, a
gRPC message's fields and enum values, and in scripts the `pm` API, `require()`'s packages, the
names a `pm.<scope>.get` reads and the sandbox's built-ins. Variables, generators and message fields
come from the engine; the header list and the `pm` tree are written in the page, and the tree is
pinned to the sandbox's real surface. No variable's value is shown. It also raises 111's page
budgets to 4.5 MiB of wasm and 5.25 MiB in all: the suggestions put the wasm 114 KB over 4 MiB,
spread over the page's own code with no cheap cut.

122 gives preman a local HTTP listener that answers from the workspace's saved Postman
examples and captures every call it receives, so one port is both a mock and a webhook receiver.
Matching is exact and a tie between requests is an error answer listing them; captures are kept in
`history.sqlite`; the desktop runs the listener in the workspace's engine host. Tests read the
calls back from `/__preman/calls` on the same port, answers take Postman's template forms, and a
captured call opens as a draft request to replay. gRPC is left out.

123 makes `preman lint` parse a gRPC message, GraphQL variables, a `json` body and a request's
own scripts with the parsers the run uses, `{{tokens}}` standing in for values, and has the desktop
editors ask the engine for the same findings as you type: an underline, the line number in the
severity's colour, and a row under the editor that moves the caret there. An invalid `json` body is
a warning, because preman sends it as written.

124 adds Kafka as a third request kind, `kafka-request`, in Postman's own file layout with one
preman key, `preman`: on a message for protobuf and Avro values, and on a consumer for a read from
the start of the run, a filter, a read that never stops on a count, and decoding. It runs on the rskafka client: TLS through
preman-tls, SASL `PLAIN` and `SCRAM`, a murmur2 partitioner that matches the Java client, and
Avro in the Confluent wire format. Reads fetch from offsets preman chooses and never join a
consumer group, and every layer from the fetch to the page has a memory limit. rskafka keeps
headers in a sorted map, so a repeated header key keeps only its last value. Committed tests run
against an in-process fake broker; live checks are ignored tests that read a remote cluster from
the environment or an untracked `.env.local`, and no real cluster's names, addresses or
credentials, nor the company's, enter the repository.

125 raises 121's whole-page budget to 5.5 MiB for the mock server's pane, which on top of the
lint work put the page 9 KB over 5.25 MiB. The wasm line holds and stays at 4.5 MiB.

126 reads Postman 12's code mocks (`postman/mocks/<slug>/config.yaml` and a script per
scenario) unchanged and runs them in preman's QuickJS sandbox behind a Node `http` facade rather
than in a Node process. preman's listener owns each mock's port, so its calls are captured like
example calls; scenarios, conditions, sessions and `pm.state` follow Postman, with the state in
`history.sqlite`. Scripts that need `fs`, outgoing requests or npm packages are named before they
start and do not run. Calls into one code mock run one at a time, which Postman's Node does not.

127 raises the wasm line to 5 MiB for the code mock pane, which put the wasm 81 KB over
4.5 MiB, and the whole page to 5.75 MiB, which the Kafka merge put 1.4 KB over 5.5 MiB.

128 runs server, client and bidi gRPC methods from the same request file, the method's descriptor
saying which kind it is. A client or bidi request's `message.content` may be an array, sent in
order and then half-closed; each message is a frame on 052's wire, the body is the received
messages as a capped array, as 124 caps a Kafka read, and `onMessage` runs once per received
message. The CLI's deadline covers the whole call and the window's only the wait for headers, so a
stream a person is typing into is not cut off; a cancelled stream is a finished one. The cost is a
file with an array that Postman opens and cannot send as a stream.

129 asks the server for a request's schema by reflection, when `schema.source` is `reflection` or
the run says `--reflect`, with the request's own metadata and auth. The answer is cached in memory
and never written, so 006 stands. It supersedes 086, whose warning was for a grpcurl paste with no
`-proto` that could not run: such a paste now imports as a reflected request. The spelling
`source: reflection` is a guess at Postman's.

130 raises the whole page to 6.25 MiB. `main` was already 19 KB over 5.75 MiB before gRPC streams
reached the window, and they add 12 KB of wasm. The wasm line holds at 5 MiB.

131 adds SQL as a fourth kind, `sql-request`, which is preman's own rather than Postman's
`data-request`: connections are named in `.postman/connections.yaml`, `{{vars}}` in a query
become quoted names where a name goes and bound parameters elsewhere, and a write runs in a transaction the user commits. MySQL, TiDB, Postgres and
SQLite run on three drivers.

132 moves the pull request's evidence video into the box: `cargo xtask evidence` grabs the app's
window off its X display with ffmpeg at 30 fps, where the README recorder's WebDriver snapshots came
at one or two a second and turned a flow into slides. The README GIFs stay on the macOS host.

133 shows the database a SQL request reaches: the engine reads the connection in the active
environment and answers the product, whose Simple Icons logo the bar draws in a theme token fitted
to 3:1. Format lays a query out and refuses, text untouched, whenever it would change a token.

134 lets the app edit `.postman/connections.yaml`: fields and url are one value split by a shared
codec, every write splices one value, a test connects once and reads the version, and a literal
password is warned about and can move into a personal environment.

`TEMPLATE.md` is the shape of a new one.
