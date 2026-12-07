/**
 * The messages between the Dioxus page and the CodeMirror island.
 *
 * `apps/web/src/editor.rs` declares the same unions as serde enums; its test
 * `messages_have_the_island_shape` pins the JSON both sides write. Change one, change both.
 */

export type Variant = "dark" | "light";

/** `CodeEditor.tsx`'s `CodeLanguage`. */
export type Language =
  "json" | "json-template" | "yaml" | "javascript" | "typescript" | "fql" | "xml" | "shell" | "text";

/**
 * What a view is built from. Like `CodeEditor.tsx`'s mount effect, a change to any of these but
 * `doc` builds a new view: the page remounts the island rather than reconfiguring it.
 */
export interface EditorInit {
  readonly doc: string;
  readonly variant: Variant;
  readonly readOnly: boolean;
  readonly language: Language;
  readonly gutter: boolean;
  readonly placeholder: string;
  /** Report `{{token}}` clicks; an editor that does not ask carries no click handler. */
  readonly tokenClicks: boolean;
  /** Report reaching either end of the scroller, for the windowed body viewer. */
  readonly edges: boolean;
  /** The find bar counts the engine's hits (`findSearch`/`findStep`) rather than the document's. */
  readonly remoteFind: boolean;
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
  | { readonly type: "focus" }
  | { readonly type: "reveal"; readonly from: number; readonly to: number }
  | { readonly type: "openFind" }
  | { readonly type: "measure" }
  | {
      readonly type: "findResult";
      readonly serial: number;
      readonly result: { readonly total: number; readonly capped: boolean } | null;
    };

export type ScrollEdge = "top" | "bottom";

/** Where a clicked token is painted, in viewport pixels: the box opened on it hangs below. */
export interface TokenRect {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

export type EditorEvent =
  | { readonly type: "ready" }
  | { readonly type: "commit"; readonly doc: string }
  | { readonly type: "tokenClick"; readonly name: string; readonly at: TokenRect }
  | { readonly type: "edge"; readonly edge: ScrollEdge }
  | { readonly type: "findSearch"; readonly serial: number; readonly query: string }
  | { readonly type: "findStep"; readonly index: number };

export interface EditorHandle {
  post(command: EditorCommand): void;
  destroy(): void;
}
