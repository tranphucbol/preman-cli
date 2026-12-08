# 109: A loop is a frame on the packet

Status: Accepted

## Decision

A loop is not a sub-graph. Every packet carries a frame, a list of `FrameKey { node, firing, index,
total }`, one per loop it is inside, outermost first; the scheduler uses it to pair inputs and to
close loops.

- **For and Repeat open a frame** (`role: loop-open`): each item leaves with the frame it arrived
  with plus one key for this firing and its index. `total` is how many passes the firing opened,
  which is what `3/10` counts to.
- **Inputs pair by frame, then by arrival.** A block takes one packet per input from the same frame;
  with empty frames that is the positional pairing every flow had before, unchanged.
- **Data from outside a loop is held.** An input of a block inside a loop body (or on a cycle) fed
  only from outside it keeps its latest packet and pairs it with every pass, picking the packet
  whose frame is the longest prefix of the pass's. `flow lint` warns, because Postman will not draw
  that wire.
- **Collect closes the nearest loop upstream** (`role: loop-close`), found at compile time by
  walking back from its `item` input; a Collect fed by no loop or by two is a compile error naming
  them. The scheduler keeps a frame table per Collect: it fires once arrivals (items and skips)
  reach the total, with the items in index order and skips left out, at the parent frame. An empty
  list closes at once with `[]`.
- **A cycle compiles when it can end**: through a block that listens (an await or a source), or
  through a router with an output whose wires all leave the cycle. A node on a cycle may run
  `--max-loop` times (default 1000); one more stops the run with
  `StopReason::LoopLimit { node, title, count }`. Only nodes on a cycle count; a block inside a For
  over ten thousand items is not a runaway.
- **Delay runs each packet** (`concurrency: each`): firings overlap and their packets leave in the
  order they arrived, so a loop's passes are not serialised by a wait.

## Rationale

The alternative was to run each pass as a nested graph, the way a module runs. That gives every
pass its own state for free and costs everything the canvas shows: a request inside a loop would be
a different node per pass, lineage and the I/O panel would have to learn about copies, and a block
inside the loop could not read a value from outside it. A frame on the packet keeps one node per
block, which is also what Postman draws.

Pairing by frame then arrival was chosen over pairing by arrival alone because a pass that waits
(a Delay on one branch) would otherwise pair with the next pass's packet. Binding Collect at compile
time, rather than to whichever loop's packets reach it first, turns an ambiguous flow into an error
before anything is sent.

## Consequences

- Events carry `frame` on `firing-start`, `emit` and `skipped`, empty and omitted outside loops, so
  logs of flows without loops are unchanged. The log's rows gain a `pass` the CLI prints as `[3/10]`.
- The page shows a loop's last pass on its cards, a pass picker in the I/O panel that moves the
  replay, a log folded per pass and one timeline bar per loop with a tick per pass.
- Framed packets are exempt from the 1000-packet queue cap; a loop is bounded by its list.
- A loop cannot stop early (no break); a block that wants to stop a For has to drop the remaining
  items with an If. A polling cycle is bounded only by `--max-loop` and the run's timeout.
- A For over 10,000 items through an Evaluate runs in about 1.5 s on an M4
  (`crates/preman-flow/tests/perf.rs`, budget 5 s).
