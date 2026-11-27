# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- YAML edits change only the edited value and keep the rest of the file byte for byte; edit cases compare the parsed result, not the bytes (DECISIONS ADR-013).
- preman's own messages (PremanError text, details[], hints) match the original byte for byte; only error text that comes from a library may differ, and each such difference is listed in rust/DECISIONS.md (ADR-003).
- The dx CLI version must equal the dioxus crate version exactly (0.7.10 now); bump both together (ADR-014).
- In Dioxus a key only remounts inside a list: to remount one element when a value changes, wrap it in a one-item for.
