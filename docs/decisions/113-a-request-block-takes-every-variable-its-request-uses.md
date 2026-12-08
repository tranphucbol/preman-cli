# 113: A Request block takes every variable its request uses

Status: Accepted

## Decision

A Request block has one input per `{{variable}}` its request uses, not only one per entry of the
node's `requestVariables` list. When the flow compiles, the engine reads the request file and scans
the parts that are sent: the URL, params, path variables, headers and other lists without their
switched-off rows, the body in every mode, auth, and a gRPC request's message and metadata. It
scans the text for tokens, so a raw body that is not valid JSON counts. Dynamic variables (`$guid`)
and variables only a script reads are left out; each variable is listed once, in the order the
file first uses it.

A variable the list does not name gets an implied input, `requestVariables|{{name}}`. Nothing is
written to the flow file for it. Wired, it sends the whole packet; unwired, the request reads it
from `--var` and the environment as it does today. When the page wires it or picks a path for it,
the page writes the entry, and from then on it is an ordinary listed variable.

An entry Postman wrote with no value, `{kind: null, value: null}`, is no longer a literal `null`:
it is an unbound variable, and the environment answers it.

## Rationale

The card drew one port per `requestVariables` entry because plan 034 treated the list as the
flow's declaration of what it binds. Postman does not: it lists every variable the request uses as
a named input, and writes an entry for each, `{kind: null, value: null}` until something is bound.
A flow made in preman had an empty list, so a request using nine variables showed none, and the
reader could not see what the request needed or wire into it. The public samples have 530 such
entries.

The alternative was to do what Postman does and write an entry for every used variable into the
file, on open or on save. That turns opening a flow into an edit, rewrites files the user did not
touch (record 069 keeps an edit to the value it changes), and goes stale when the request changes
under the flow. Implying the ports at compile time keeps the file as written and follows the
request as it is now.

The null entry was a bug of its own: it overrode the environment with the text `null`.

## Consequences

- A request that gains or loses a variable gains or loses an input the next time the flow
  compiles. A wire into an implied input whose variable has since gone is a wire to a port the
  node no longer has, and the flow says so like any other.
- Compiling a flow now reads each request file it names, once per Request block.
- The scan is a plain token scan, not an evaluation: a variable inside a disabled row is left out,
  a variable a pre-request script sets is still an input, and one only a script reads is not.
- A card listing more than eight variables starts folded to its header, as Postman folds named
  inputs. The side panel names the unbound ones under the request's variables.
- The sample engine shows only what the fixtures hold, so the page's check of this runs against the
  live engine.
