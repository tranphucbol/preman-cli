/**
 * The one completion list an editor carries (record 121).
 *
 * Sources are not passed here. Each language contributes its own through language data
 * (`autocomplete`), so one editor can hold several side by side - the template editor's variables
 * and a message's fields - and the list asks whichever the caret is in.
 *
 * The list itself is installed by `main.ts` only once an editor has something to offer, and never
 * in a read-only one: an extension that cannot report anything is absent rather than inert
 * (record 025), and a list over a response body would offer edits nobody can make.
 */
import { autocompletion } from "@codemirror/autocomplete";
import type { Extension } from "@codemirror/state";

import type { EditorCommand, Language } from "../protocol.js";

/** Options drawn at once. The sidebar filter's cap: a longer list is a query to narrow, not read. */
export const MAX_RENDERED = 50;

/**
 * The list, with CodeMirror's keymap: Enter accepts, Escape closes, Ctrl+Space opens it anywhere.
 * Tab stays indent, because the island binds it to `indentWithTab` and the grids to focus.
 */
export function completionExtension(): Extension {
  return autocompletion({
    icons: false,
    activateOnTyping: true,
    closeOnBlur: true,
    maxRenderedOptions: MAX_RENDERED,
  });
}

/**
 * Languages whose completions are known when the editor mounts. Every other editor carries no list
 * until the page sends it something to offer.
 */
const STATIC_COMPLETION: ReadonlySet<Language> = new Set<Language>(["fql"]);

/** Whether an editor of `language` starts out with something to offer. */
export function offersOnMount(language: Language): boolean {
  return STATIC_COMPLETION.has(language);
}

/** The list an editor carries: one only while it has something to offer and can be edited. */
export function completionFor(offering: boolean, readOnly: boolean): Extension {
  return offering && !readOnly ? completionExtension() : [];
}

/**
 * Whether a command hands an editor its first thing to offer, which installs the list: any variable
 * name or generator, a message shape, or a script's context. A failed shape is null and installs
 * nothing.
 */
export function offersData(command: EditorCommand): boolean {
  switch (command.type) {
    case "setVariables":
      return command.variables.names.length > 0 || command.variables.dynamic.length > 0;
    case "setMessageShape":
      return command.shape !== null;
    case "setScriptContext":
      return true;
    default:
      return false;
  }
}
