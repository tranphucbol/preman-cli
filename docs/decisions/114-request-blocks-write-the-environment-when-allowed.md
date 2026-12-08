# 114: A Request block writes the environment when Postman's setting allows it

Status: Accepted; a block without the setting is read by
[115](115-whether-scripts-write-the-environment-is-layered.md) instead, and new blocks no longer
write it

## Decision

A Request block reads Postman's `scriptsModifyEnvVars`, the setting Postman shows as "Allow scripts
to update environment variables". When it is `true`, what the request's scripts set with
`pm.environment.set` is written to the run's environment file when the request ends, exactly as
`preman run` writes it. The next block reads the new value, and so does the next run. When it is
`false`, or the block has no such key, nothing is written and the next block reads the file as it
was.

- A block preman adds starts with `scriptsModifyEnvVars: true` and `trackGlobalEnvironment: true`,
  the settings Postman writes into a new block. They come from the kind's descriptor (`starts`), so
  the page adds them without knowing what a request is. A block read from a file keeps what the file
  says.
- The side panel shows the setting with the request's other settings. Turning it writes only that
  value into the flow file (record 069).
- Only the environment scope is written. Request variables and `--var` are local scope and never
  reach the file. Neither do collection variables or globals, as for `preman run`.
- `preman flow run --no-save` writes nothing, whatever a block allows, as `preman run --no-save`
  does.
- The engine keeps a copy of the run's environment for blocks that read it outside a request, such
  as a configuration's `{{variables}}`. A write updates that copy, so those blocks see the new value
  as the next request does.
- A block that writes leaves a note in the log, `saved order_no=o-42 → postman/environments/QC.environment.yaml`,
  in the words the CLI uses after `preman run`.
- `trackGlobalEnvironment` is kept for Postman and read by nothing here.

## Rationale

A flow that chains requests through the environment, the way they run one by one, sent stale values:
`Create Order` set `ac_order_no` in its post-response script, and `Confirm Pay` sent yesterday's
order number. The flow engine ran each request with the runner's default arguments, and `save` is
`false` there, so every script write was dropped. Record 010 says script writes to the environment
persist exactly as they do from the CLI; flows broke that.

Postman documents the setting on the HTTP and gRPC Request blocks
([HTTP Request](https://learning.postman.com/flows/latest-v-12/reference/blocks/http-request.md#additional-settings),
[gRPC Request](https://learning.postman.com/flows/latest-v-12/reference/blocks/grpc-request.md#additional-settings),
[requests and variables](https://learning.postman.com/flows/latest-v-12/build-flows/configure/requests-and-variables.md#environment-variables)):
when it is on, the new values stay in the environment after the block runs, through the rest of the
flow and after the run ends, as when the request runs on its own; when it is off, the changes reset
when the block's run completes. It is on by default in a new block. Every one of the 513 request
blocks in the public sample flows has the key, all of them `true`.

Postman does not document `trackGlobalEnvironment`. 508 of those blocks have it `true` and 5 have it
`false`, every one of them with an `environment` of its own, so the samples do not say what it does.
Its name reads as "follow the environment the workspace has selected" or as "let scripts change
globals". preman already runs every block with the run's environment, whatever the block's
`environment` says, and never writes globals from a script, so either reading leaves nothing to do.
It is kept so a Postman round trip keeps it.

Two choices had a real alternative.

- A block without the key could read as on, Postman's default for a new block and the CLI's default.
  It reads as off. Postman writes the key on every block, so a block without it was written by preman
  before this record, by someone who never saw the setting, and a flow run that used to leave the
  environment file alone would start writing it. Requests in a flow are often calls that change
  something; the file changing under a run nobody changed is the surprise to avoid. New blocks start
  on, so a flow built from now on reads as it does in Postman.
- The engine could keep script writes in memory for the run and never write the file. Postman's
  words are that the values stay after the run ends, and record 010 says the file is written; a run
  that sees values the file then forgets would differ from both.

## Consequences

- A flow whose blocks have the setting on now changes its environment file, as running its
  requests one by one does. The file is part of the workspace, so `git status` shows it.
- A flow written by an earlier preman needs the setting turned on, block by block, in the side
  panel or in the file, before its blocks hand values to each other through the environment.
- The page's new-block settings come from the descriptor's `starts`; an agent adding a block through
  the engine without them gets a block that does not write, as an old file does.
- Blocks that write run one at a time, in readiness order, behind the same turn every request
  takes, so two writes never race on the file.
