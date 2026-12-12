# 117: Globals are written, and the token box adds to any layer

Status: Accepted; amends 025 (globals are no longer read-only)

## Decision

preman writes the workspace's globals file. `write-variable` takes a third scope, `globals`, which
splices one value into `postman/globals/workspace.globals.yaml` the way an environment write does,
and creates the file holding that one value when the workspace has none yet, with the `name:
Globals` Postman gives it. `variables` marks the globals layer writable, so the Variables overlay
edits and adds globals like the other two layers.

The token box for a name defined nowhere is Postman's: a value field, an **Add to** list naming
every layer the key can go in, the one that would win first (the chosen environment, the tab's
collection, globals), and a footer, _Variable defined already? Switch environment_. With no
environment chosen the list says so and offers **Select** and **Create one**. Select and Switch
environment open the workspace's environments inside the box; picking one chooses it for the
window, as the toolbar does, and the box reads the name again. `Enter` in the field adds to the
first layer, as the old box's one button did. **Variables in request** opens the Variables overlay.
Postman's Vault row is left out: preman has no vault.

## Rationale

025 kept globals read-only because preman had no writer for them, and the box had to say so: one of
its five states was a value with a file to go and edit, another a name with nowhere to put it. Both
were dead ends Postman does not have. A user with no environment chosen and a request outside a
collection could see `{{trans_id}}` was undefined and do nothing about it in the window.

The writer is the environment's own: a globals file is an environment file in shape (`name`,
`values` of `key`, `value`), so `save_environment_values` splices it with the same byte-for-byte
guarantee (069). The only new path is the missing file, which Postman's Local View also creates
lazily.

Choosing an environment from inside the box rather than sending the user to the toolbar keeps the
question where it was asked. It changes the window's environment, not something local to the box,
because a box that resolved against a different environment from the Send button would be showing
one thing and sending another, which is what 025 exists to prevent.

## Consequences

- `TokenState` loses `NoEnvironment`: globals are always writable, so there is always somewhere to
  add a key. `ReadOnly` stays for a layer the engine marks unwritable, and its hint no longer names
  globals.
- A globals value is now edited in the box like any other, labelled _Value in Globals_.
- Adding a key takes a press on a layer, never a blur: appending to a file other requests read is an
  explicit act, and an empty value is legal.
- `VariableScope` gains `Globals` in both the protocol and the engine host. MCP's `set_variable`
  still takes `environment` or `collection` only; an agent that needs a global edits the file.
- Postman's globals file is shared by every request in the workspace, so a value added there by
  mistake reaches every run. The list puts globals last for that reason.
