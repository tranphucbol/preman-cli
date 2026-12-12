/**
 * The script editor's language: lang-javascript with pm's tree offered beside its own keyword and
 * local-name completion. Which members exist depends on where the script runs, and the page says
 * so with `setScriptContext`; the names `pm.environment.get('…')` offers come with `setVariables`,
 * into the field the template editors read (record 121).
 */
import type { CompletionSource } from "@codemirror/autocomplete";
import { javascript, javascriptLanguage } from "@codemirror/lang-javascript";
import { StateEffect, StateField, type Extension } from "@codemirror/state";

import type { ScriptContext } from "../model/pmSurface.js";
import { scriptCompletions } from "../model/scriptCompletion.js";
import { NO_NAMES } from "../model/variableCompletion.js";

import { variablesField } from "./template.js";

export const setScriptContext = StateEffect.define<ScriptContext>();

/** Module-level for the reason `variablesField` is: one field the language data can read. */
export const scriptContextField = StateField.define<ScriptContext | null>({
  create: () => null,
  update: (value, transaction) => {
    let next = value;
    for (const effect of transaction.effects) if (effect.is(setScriptContext)) next = effect.value;
    return next;
  },
});

export const scriptSource: CompletionSource = (context) =>
  scriptCompletions(
    context.state.field(scriptContextField, false) ?? null,
    context.state.field(variablesField, false) ?? NO_NAMES,
  )(context);

export function scriptJavascript(): Extension {
  return [javascript(), javascriptLanguage.data.of({ autocomplete: scriptSource }), scriptContextField, variablesField];
}
