/**
 * The CodeMirror island (ADR-015), bundled into `editor.js` as the global `PremanEditor`.
 *
 * The editor is the Electron app's own: the theme, the highlight style, the keymap and the
 * `{{token}}`-aware JSON language are imported from `packages/desktop/src/renderer/ui/` and not
 * copied, so both apps type into one editor. What this file adds is the seam - one `create` and two
 * message unions - which is everything the Dioxus page may know about it.
 */
import { closeBrackets, closeBracketsKeymap } from "@codemirror/autocomplete";
import { history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, foldGutter, foldKeymap, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type StateField } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  tooltips,
} from "@codemirror/view";

import { EDITOR_KEYMAP } from "@preman/desktop/renderer/ui/editorKeymap.js";
import { SELECTING_ATTRIBUTE, THEMES } from "@preman/desktop/renderer/ui/editorTheme.js";
import { editability } from "@preman/desktop/renderer/ui/findPanel.js";
import { HIGHLIGHT_STYLE } from "@preman/desktop/renderer/ui/highlight.js";
import {
  jsonTemplate,
  NOTHING_ASKED,
  setUnresolved,
  tokenClicks,
  unresolvedField,
  type UnresolvedNames,
} from "@preman/desktop/renderer/ui/template.js";

import type { EditorCommand, EditorEvent, EditorHandle, EditorInit, UnresolvedMessage } from "./protocol.js";

import "../shell.css";

/** `CodeEditor.tsx`'s: a document idle this long commits itself. */
const IDLE_COMMIT_MS = 300;

function toUnresolved(message: UnresolvedMessage | null): UnresolvedNames {
  return message == null ? NOTHING_ASKED : { names: new Set(message.names), environment: message.environment };
}

export function create(parent: HTMLElement, init: EditorInit, emit: (event: EditorEvent) => void): EditorHandle {
  const language$ = new Compartment();
  const theme$ = new Compartment();
  const editable$ = new Compartment();
  // Installed on the first answer and not before: a linter over a document nobody asked about
  // costs a typing burst its worst keystroke (`CodeEditor.tsx`), and can report nothing.
  let lint: StateField<UnresolvedNames> | null = null;
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  let committed = init.doc;

  function commit(view: EditorView): void {
    if (idleTimer !== undefined) clearTimeout(idleTimer);
    idleTimer = undefined;
    const doc = view.state.doc.toString();
    if (doc === committed) return;
    committed = doc;
    emit({ type: "commit", doc });
  }

  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc: init.doc,
      extensions: [
        history(),
        drawSelection(),
        indentOnInput(),
        bracketMatching(),
        closeBrackets(),
        highlightActiveLine(),
        SELECTING_ATTRIBUTE,
        highlightSelectionMatches(),
        syntaxHighlighting(HIGHLIGHT_STYLE, { fallback: true }),
        keymap.of([
          ...closeBracketsKeymap,
          ...EDITOR_KEYMAP,
          ...searchKeymap,
          ...historyKeymap,
          ...foldKeymap,
          indentWithTab,
        ]),
        EditorView.lineWrapping,
        tooltips({ parent: document.body }),
        theme$.of(THEMES[init.variant]),
        language$.of(jsonTemplate()),
        lineNumbers(),
        highlightActiveLineGutter(),
        foldGutter(),
        editable$.of(editability(init.readOnly)),
        tokenClicks((name) => {
          emit({ type: "tokenClick", name });
        }),
        EditorView.updateListener.of((update) => {
          if (!update.docChanged) return;
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          idleTimer = setTimeout(() => {
            commit(update.view);
          }, IDLE_COMMIT_MS);
        }),
        EditorView.domEventHandlers({
          blur: (_event, instance) => {
            commit(instance);
            return false;
          },
        }),
      ],
    }),
  });

  function post(command: EditorCommand): void {
    switch (command.type) {
      case "setDoc":
        if (command.doc === view.state.doc.toString()) return;
        committed = command.doc;
        view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: command.doc } });
        return;
      case "setVariant":
        view.dispatch({ effects: theme$.reconfigure(THEMES[command.variant]) });
        return;
      case "setReadOnly":
        view.dispatch({ effects: editable$.reconfigure(editability(command.readOnly)) });
        return;
      case "setUnresolved": {
        const unresolved = toUnresolved(command.unresolved);
        if (lint === null) {
          if (unresolved === NOTHING_ASKED) return;
          lint = unresolvedField();
          view.dispatch({ effects: language$.reconfigure(jsonTemplate(lint)) });
        }
        view.dispatch({ effects: setUnresolved.of(unresolved) });
        return;
      }
      case "focus":
        view.focus();
        return;
    }
  }

  emit({ type: "ready" });
  return {
    post,
    destroy() {
      // The last thing typed is committed before the view goes: unmounting must not lose it.
      commit(view);
      view.destroy();
    },
  };
}
