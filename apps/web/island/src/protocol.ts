/**
 * The messages between the Dioxus page and the CodeMirror island.
 *
 * `apps/web/src/editor.rs` declares the same unions as serde enums; its test
 * `messages_have_the_island_shape` pins the JSON both sides write. Change one, change both.
 */

import type { MessageShape } from "./model/messageCompletion.js";
import type { CheckFinding } from "./ui/check.js";
import type { ScriptContext } from "./model/pmSurface.js";
import type { Scope } from "./types.js";

export type Variant = "dark" | "light";

/** `preman-protocol`'s `TextKind`: which text the engine checks, read the way the runner reads it. */
export type TextKind = "grpc-message" | "graphql-variables" | "http-json-body" | "script";

/** `CodeEditor.tsx`'s `CodeLanguage`. */
export type Language =
  "json" | "json-template" | "yaml" | "javascript" | "typescript" | "fql" | "xml" | "sql" | "shell" | "text";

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
  /** Ask the engine what is wrong with the text (`checkRequest`), read as this kind; null asks nothing. */
  readonly check: TextKind | null;
  /** Ask the engine to lay the text out (`formatRequest`) on `FORMAT_KEY` or a `format` command. */
  readonly format: boolean;
}

export interface UnresolvedMessage {
  readonly names: readonly string[];
  readonly environment: string;
}

/**
 * The names an editor offers after `{{` or in `pm.environment.get('…')`: the engine's, with the
 * scope that wins, the scopes under it, and no values.
 */
export interface VariablesMessage {
  readonly names: readonly {
    readonly name: string;
    readonly scope: Scope;
    readonly layer: string;
    readonly shadowed?: readonly Scope[];
  }[];
  readonly dynamic: readonly string[];
}

export type EditorCommand =
  | { readonly type: "setDoc"; readonly doc: string }
  | { readonly type: "setVariables"; readonly variables: VariablesMessage }
  /** A gRPC message's fields, from the engine; null when the schema did not resolve. */
  | { readonly type: "setMessageShape"; readonly shape: MessageShape | null }
  /** Where a script runs, which decides the pm members its editor offers. */
  | { readonly type: "setScriptContext"; readonly context: ScriptContext }
  | { readonly type: "setVariant"; readonly variant: Variant }
  | { readonly type: "setReadOnly"; readonly readOnly: boolean }
  | { readonly type: "setUnresolved"; readonly unresolved: UnresolvedMessage | null }
  | { readonly type: "focus" }
  | { readonly type: "reveal"; readonly from: number; readonly to: number }
  | { readonly type: "openFind" }
  /** The toolbar's Format: the same ask as the key. */
  | { readonly type: "format" }
  | { readonly type: "measure" }
  /** The engine's answer to the `checkRequest` with the same serial. */
  | { readonly type: "checkResult"; readonly serial: number; readonly findings: readonly CheckFinding[] }
  | {
      readonly type: "findResult";
      readonly serial: number;
      readonly result: { readonly total: number; readonly capped: boolean } | null;
    }
  /** The engine's answer to the `formatRequest` with the same serial; null when it refused. */
  | { readonly type: "formatResult"; readonly serial: number; readonly text: string | null };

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
  /** The editor took the focus: the page fetches what it offers on the first one, not on mount. */
  | { readonly type: "focus" }
  | { readonly type: "tokenClick"; readonly name: string; readonly at: TokenRect }
  | { readonly type: "edge"; readonly edge: ScrollEdge }
  | { readonly type: "findSearch"; readonly serial: number; readonly query: string }
  | { readonly type: "findStep"; readonly index: number }
  /** The text to check; the answer comes back as `checkResult` with the same serial. */
  | { readonly type: "checkRequest"; readonly serial: number; readonly doc: string }
  /** The text to format, the selection or the whole query; the answer is `formatResult`. */
  | { readonly type: "formatRequest"; readonly serial: number; readonly text: string };

export interface EditorHandle {
  post(command: EditorCommand): void;
  destroy(): void;
}
