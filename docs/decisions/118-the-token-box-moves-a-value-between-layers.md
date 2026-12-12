# 118: The token box moves a value between layers

Status: Accepted

## Decision

The token box's label for a defined name, _Value in QC_, is also a layer picker. It lists every
layer preman writes (the chosen environment, the tab's collection, globals), each with what it holds
for the name or _not set_, and a check on the one the field writes. Picking a layer beneath the
winner points the field at it, with a note, _QC overrides this._, saying why its value is not what
a run sends.

Under the list, **Move to** names the other layers. A move writes the winner's value to the chosen
layer, then removes the key from the winner, so the value now wins from there. A layer that already
holds a value reads **Replace in Globals**. The status line says **Moved** for as long as it says
**Saved**.

The engine gains `move-variable`: a `write-variable` plus the scope to remove the key from. Removal
splices the one `values` (or `variables`) entry out of the file and leaves the rest byte for byte
(069); a key that is not there is not an error.

## Rationale

The box answered "what is this" and "change it" but not "keep it somewhere else". A user who had
put a URL in one environment and wanted it in the collection, for every environment, had to open
the overlay, retype it in another column and find no way to delete the first: preman could add a
key to a file but never take one out. Because the environment wins, adding it to the collection
alone changes nothing a run sends.

A move is the operation the user means, so it is one call rather than a write and a delete the page
sequences. The engine writes first: a removal that fails leaves the value in both layers, which
still runs the same, rather than in neither.

Moves are offered only from the winning layer. Moving a value that loses would change nothing a
run sends, and the picker already edits a losing layer in place.

## Consequences

- preman can remove a variable for the first time, but only as half of a move. There is still no
  plain delete in the box or the overlay.
- Moving to a layer that holds the name replaces its value. The button says so before the press.
- Moving between the environment and the collection or globals changes what every other
  environment sees: the collection and globals are shared. The picker shows each layer's value so
  the user can see what they are replacing.
- MCP's `set_variable` gains no move.
