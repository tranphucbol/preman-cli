/**
 * The messages between the Dioxus page and the CodeMirror island.
 *
 * `rust/desktop/ui/src/editor.rs` declares the same unions as serde enums; its test
 * `messages_have_the_island_shape` pins the JSON both sides write. Change one, change both.
 */

export type Variant = "dark" | "light";

export interface EditorInit {
  readonly doc: string;
  readonly variant: Variant;
  readonly readOnly: boolean;
}

export interface UnresolvedMessage {
  readonly names: readonly string[];
  readonly environment: string;
}

export type EditorCommand =
  | { readonly type: "setDoc"; readonly doc: string }
  | { readonly type: "setVariant"; readonly variant: Variant }
  | { readonly type: "setReadOnly"; readonly readOnly: boolean }
  | { readonly type: "setUnresolved"; readonly unresolved: UnresolvedMessage | null }
  | { readonly type: "focus" };

export type EditorEvent =
  | { readonly type: "ready" }
  | { readonly type: "commit"; readonly doc: string }
  | { readonly type: "tokenClick"; readonly name: string };

export interface EditorHandle {
  post(command: EditorCommand): void;
  destroy(): void;
}
