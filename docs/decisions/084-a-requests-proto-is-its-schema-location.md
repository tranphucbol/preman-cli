# 084: A request's proto is its schema.location; declarations are a catalogue

Status: Accepted

## Decision

A gRPC request is built from one schema, the one Send has always used: the `.proto` its
`schema.location` names, else the `methodDescriptor` embedded in it. `preman-grpc`'s
`resolve_schema` is that choice, and both Send and **Generate** start there. Generate asks with the
request's node and the draft on screen, not a bare `methodPath`, so the template it writes is for
the schema the next Send will load, with the same errors when there is none.

`localResources.specs` in `.postman/resources.yaml` is a catalogue. It decides what the method
picker offers and which directories seed every proto's import roots. It does not decide what a
request is sent with.

The picker lists the declared protos' methods plus those of the request's own proto when it is not
declared, marked `undeclared`. Choosing one writes `methodPath` and `schema.location` to the draft,
as before, and opens the **Protos** pane with the declaration staged through the existing reviewed
plan (`plan_specs`, then `apply_spec_plan` on Apply). The two files are written by two separate,
reviewed steps: the request on Save, `resources.yaml` on Apply, each a one-value splice (record 069).

`preman lint` gains `grpc-schema-undeclared`, a warning for a `schema.location` that exists on disk
but that `localResources.specs` does not list. A missing location stays
`grpc-schema-descriptor-only`'s or `grpc-schema-absent`'s.

This amends record 038's picker: it still reads `localResources.specs`, but no longer only that.

## Rationale

Before this, Send and Generate read different sources. Send resolved `schema.location` alone;
Generate looked the method up in the declared specs alone. A request whose proto was not declared
sent fine and could not generate; a request whose location was wrong generated a template it could
not send; a descriptor-only request saved by Postman sent and then failed to generate with
`no declared spec defines ...`, listing methods from a different proto. The guide described
declaration as what drives lookup, which was true of Generate and false of Send.

Making Send read the declarations instead would break every request Postman saved, since Postman
never required the list. Making Generate read the request's schema keeps Send byte for byte and
gives one answer to "which proto is this request using". The declarations keep the job they are
good at: one place to browse and to seed import roots for a workspace's protos.

The picker writing `resources.yaml` directly was the alternative to staging a plan. It was
rejected: a plan shows the link it would create and loads the proto first, and record 038 made that
review the only way a proto is declared.

## Consequences

- `EngineCall::MessageSkeleton` takes `nodeId` and an optional `draft`; the old
  `methodPath`/`at` form still answers from the declared specs, for the recorded Electron calls.
  `EngineCall::ListMethods` takes an optional `draft`, and `MethodChoice` gains `undeclared`.
- A template from an embedded descriptor writes bundled google types in proto field names, as a
  send from it encodes them; one from a `.proto` keeps the camelCase it always had.
- Generate on a request with no schema at all now fails with Send's `no usable schema` error,
  rather than finding the method in some declared spec.
- `preman lint` reports a new warning on workspaces whose requests point at protos they never
  declared; it exits `0` unless `--strict`, which a CI job running `--strict` will now notice.
- The guide (`docs/guide/protos.md`) leads with a request's proto file and treats declaration and
  links as later sections.
