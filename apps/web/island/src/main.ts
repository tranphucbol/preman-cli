/**
 * The CodeMirror island (ADR-015), bundled into `editor.js` as the global `PremanEditor`.
 *
 * The editor is the one the Electron app had: the theme, the highlight style, the keymap, the
 * `{{token}}`-aware JSON language and the find bar live in `./ui/`. What this file adds is the seam - one `create`, one `flush` and two message unions - which is everything
 * the Dioxus page may know about it. The find bar is React, so React comes with it, mounted into
 * the one panel CodeMirror opens for it and nowhere else.
 */
import { closeBrackets, closeBracketsKeymap, startCompletion } from "@codemirror/autocomplete";
import { history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { javascript } from "@codemirror/lang-javascript";
import { json } from "@codemirror/lang-json";
import { xml } from "@codemirror/lang-xml";
import { yaml } from "@codemirror/lang-yaml";
import { bracketMatching, foldGutter, foldKeymap, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type Extension, type StateEffect, type StateField } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  placeholder as placeholderExtension,
  tooltips,
} from "@codemirror/view";
import { createElement } from "react";
import { createRoot, type Root } from "react-dom/client";

import type { RemoteFind } from "./model/find.js";
import { FORMAT_KEY, formatAsk, formatChange, type FormatAsk } from "./model/format.js";
import { tokenOpenAt } from "./model/variableCompletion.js";
import { TooltipProvider } from "./ui/Controls.js";
import { EDITOR_KEYMAP } from "./ui/editorKeymap.js";
import { completionFor, offersData, offersOnMount } from "./ui/completion.js";
import { checkAsked, checked, checkIsStale, showAnswer } from "./ui/check.js";
import { SELECTING_ATTRIBUTE, THEMES } from "./ui/editorTheme.js";
import { FindBar } from "./ui/FindBar.js";
import { editability, findKeymap, findPanel, findPanelField, openFind, type FindHost } from "./ui/findPanel.js";
import { HIGHLIGHT_STYLE } from "./ui/highlight.js";
import { fql } from "./ui/fql.js";
import { scriptJavascript, setScriptContext } from "./ui/script.js";
import { shellCommand } from "./ui/shell.js";
import { sqlTemplate } from "./ui/sql.js";
import {
  jsonTemplate,
  MASK_LIMIT_CHARS,
  NOTHING_ASKED,
  setUnresolved,
  setMessageShape,
  setVariables,
  tokenClicks,
  unresolvedField,
  type UnresolvedNames,
} from "./ui/template.js";

import type { EditorCommand, EditorEvent, EditorHandle, EditorInit, Language, UnresolvedMessage } from "./protocol.js";

import "../shell.css";

/** `CodeEditor.tsx`'s: a document idle this long commits itself. */
const IDLE_COMMIT_MS = 300;
/** `CodeEditor.tsx`'s: how near either end of the scroller counts as reaching it. */
const EDGE_THRESHOLD_PX = 200;
const SCROLL_TOP = 0;

const LANGUAGE_EXTENSION: Record<Language, (unresolved?: StateField<UnresolvedNames>) => Extension> = {
  json: () => json(),
  "json-template": (unresolved) => jsonTemplate(unresolved),
  yaml: () => yaml(),
  javascript: () => scriptJavascript(),
  typescript: () => javascript({ typescript: true }),
  fql: () => fql(),
  xml: () => xml(),
  sql: (unresolved) => sqlTemplate(unresolved),
  shell: () => shellCommand,
  text: () => [],
};

function toUnresolved(message: UnresolvedMessage | null): UnresolvedNames {
  return message == null ? NOTHING_ASKED : { names: new Set(message.names), environment: message.environment };
}

/**
 * The commit of the editor holding the focus: `pending.ts`'s registry, so `Cmd+S` saves what was
 * typed a moment ago rather than what was last committed.
 */
let focusedFlush: (() => void) | null = null;

/** Commit the focused editor now. The page calls it before it saves. */
export function flush(): void {
  focusedFlush?.();
}

export function create(parent: HTMLElement, init: EditorInit, emit: (event: EditorEvent) => void): EditorHandle {
  const language$ = new Compartment();
  const theme$ = new Compartment();
  const editable$ = new Compartment();
  const completion$ = new Compartment();
  // A language with its own list carries it from the start; one fed by the engine gets it on the
  // first answer that has something in it, like the linter below.
  let offering = offersOnMount(init.language);
  // Installed on the first answer and not before: a linter over a document nobody asked about
  // costs a typing burst its worst keystroke (`CodeEditor.tsx`), and can report nothing.
  let lint: StateField<UnresolvedNames> | null = null;
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  let committed = init.doc;
  let readOnly = init.readOnly;
  let findRoot: Root | null = null;
  let findHost: FindHost | null = null;
  let searchSerial = 0;
  let checkSerial = 0;
  let formatSerial = 0;
  const formats = new Map<number, FormatAsk>();
  let ownFlush: (() => void) | null = null;
  function release(): void {
    // Only this editor's own registration: a newer editor's must survive this one going.
    if (focusedFlush === ownFlush) focusedFlush = null;
    ownFlush = null;
  }
  const searches = new Map<number, (result: { total: number; capped: boolean } | null) => void>();

  function commit(view: EditorView): void {
    if (idleTimer !== undefined) clearTimeout(idleTimer);
    idleTimer = undefined;
    const doc = view.state.doc.toString();
    if (doc === committed) return;
    committed = doc;
    emit({ type: "commit", doc });
  }

  /**
   * Asks the engine about the text as it stands, unless nothing was typed since the last ask. Past
   * `MASK_LIMIT_CHARS` nothing is sent and what was shown is cleared (D13): the editor goes as
   * quiet there as Beautify already is.
   */
  function requestCheck(view: EditorView): void {
    if (init.check === null || !checkIsStale(view.state)) return;
    checkSerial += 1;
    const serial = checkSerial;
    view.dispatch({ effects: checkAsked.of(serial) });
    if (view.state.doc.length > MASK_LIMIT_CHARS) {
      showAnswer(view, serial, []);
      return;
    }
    emit({ type: "checkRequest", serial, doc: view.state.doc.toString() });
  }

  /** Sends the selection, or the whole query, to be laid out; the answer lands as one change. */
  function requestFormat(view: EditorView): boolean {
    if (!init.format || readOnly) return false;
    formatSerial += 1;
    const ask = formatAsk(view.state);
    formats.set(formatSerial, ask);
    emit({ type: "formatRequest", serial: formatSerial, text: ask.doc.sliceString(ask.from, ask.to) });
    return true;
  }

  const remote: RemoteFind | null = init.remoteFind
    ? {
        search(query) {
          searchSerial += 1;
          const serial = searchSerial;
          return new Promise((resolve) => {
            searches.set(serial, resolve);
            emit({ type: "findSearch", serial, query });
          });
        },
        step(index) {
          emit({ type: "findStep", index });
        },
      }
    : null;

  function renderFind(): void {
    if (findHost === null) {
      findRoot?.unmount();
      findRoot = null;
      return;
    }
    findRoot ??= createRoot(findHost.dom);
    findRoot.render(createElement(TooltipProvider, null, createElement(FindBar, { host: findHost, readOnly, remote })));
  }

  function onFindHost(host: FindHost | null): void {
    findHost = host;
    // Not inside CodeMirror's own update: React must not render while the view is mid-transaction.
    queueMicrotask(renderFind);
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
        search({ top: true, literal: true, createPanel: findPanel(onFindHost) }),
        findPanelField,
        keymap.of([
          ...(init.format ? [{ key: FORMAT_KEY, run: requestFormat, preventDefault: true }] : []),
          ...closeBracketsKeymap,
          ...EDITOR_KEYMAP,
          ...findKeymap(!init.readOnly),
          ...searchKeymap,
          ...historyKeymap,
          ...foldKeymap,
          indentWithTab,
        ]),
        EditorView.lineWrapping,
        tooltips({ parent: document.body }),
        theme$.of(THEMES[init.variant]),
        language$.of(LANGUAGE_EXTENSION[init.language]()),
        ...(init.gutter ? [lineNumbers(), highlightActiveLineGutter(), foldGutter()] : []),
        ...(init.check === null ? [] : [checked()]),
        ...(init.placeholder === "" ? [] : [placeholderExtension(init.placeholder)]),
        editable$.of(editability(init.readOnly)),
        completion$.of(completionFor(offering, init.readOnly)),
        ...(init.tokenClicks
          ? [
              tokenClicks((name, at) => {
                emit({
                  type: "tokenClick",
                  name,
                  at: { left: at.left, top: at.top, width: at.width, height: at.height },
                });
              }),
            ]
          : []),
        EditorView.updateListener.of((update) => {
          if (!update.docChanged) return;
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          idleTimer = setTimeout(() => {
            commit(update.view);
            requestCheck(update.view);
          }, IDLE_COMMIT_MS);
        }),
        EditorView.domEventHandlers({
          focus: (_event, instance) => {
            ownFlush = () => {
              commit(instance);
            };
            focusedFlush = ownFlush;
            emit({ type: "focus" });
            return false;
          },
          blur: (_event, instance) => {
            release();
            commit(instance);
            requestCheck(instance);
            return false;
          },
          scroll: (_event, instance) => {
            if (!init.edges) return false;
            const { scrollTop, scrollHeight, clientHeight } = instance.scrollDOM;
            if (scrollTop <= EDGE_THRESHOLD_PX) emit({ type: "edge", edge: "top" });
            else if (scrollHeight - (scrollTop + clientHeight) <= EDGE_THRESHOLD_PX)
              emit({ type: "edge", edge: "bottom" });
            return false;
          },
        }),
      ],
    }),
  });

  function post(command: EditorCommand): void {
    switch (command.type) {
      case "setDoc": {
        const current = view.state.doc.toString();
        // The page echoes each commit back as its doc. An echo that lands after more was typed
        // would take the newer keystrokes away, so the text this editor last committed is never news.
        if (command.doc === current || command.doc === committed) return;
        committed = command.doc;
        // Growth at the end is an append, so the windowed body viewer keeps its scroll position;
        // anything else is a different text, read from its top.
        if (command.doc.startsWith(current)) {
          view.dispatch({ changes: { from: current.length, insert: command.doc.slice(current.length) } });
        } else {
          view.dispatch({ changes: { from: 0, to: current.length, insert: command.doc } });
          view.scrollDOM.scrollTop = SCROLL_TOP;
        }
        requestCheck(view);
        return;
      }
      case "setVariables": {
        const { names, dynamic } = command.variables;
        const effects: StateEffect<unknown>[] = [setVariables.of({ names, dynamic })];
        const installing = !offering && offersData(command);
        if (installing) {
          offering = true;
          effects.push(completion$.reconfigure(completionFor(offering, readOnly)));
        }
        view.dispatch({ effects });
        if (installing && !readOnly && view.hasFocus && tokenOpenAt(view.state)) startCompletion(view);
        return;
      }
      case "setMessageShape": {
        const effects: StateEffect<unknown>[] = [setMessageShape.of(command.shape)];
        // No list is opened on arrival, unlike names: the shape lands on focus, before any key
        // is typed, and an explicit open there would offer every field to someone who only clicked.
        if (!offering && offersData(command)) {
          offering = true;
          effects.push(completion$.reconfigure(completionFor(offering, readOnly)));
        }
        view.dispatch({ effects });
        return;
      }
      case "setScriptContext": {
        const effects: StateEffect<unknown>[] = [setScriptContext.of(command.context)];
        if (!offering && offersData(command)) {
          offering = true;
          effects.push(completion$.reconfigure(completionFor(offering, readOnly)));
        }
        view.dispatch({ effects });
        return;
      }
      case "setVariant":
        view.dispatch({ effects: theme$.reconfigure(THEMES[command.variant]) });
        return;
      case "setReadOnly":
        readOnly = command.readOnly;
        view.dispatch({
          effects: [
            editable$.reconfigure(editability(command.readOnly)),
            completion$.reconfigure(completionFor(offering, command.readOnly)),
          ],
        });
        renderFind();
        return;
      case "setUnresolved": {
        const unresolved = toUnresolved(command.unresolved);
        if (lint === null) {
          if (unresolved === NOTHING_ASKED) return;
          lint = unresolvedField();
          view.dispatch({ effects: language$.reconfigure(LANGUAGE_EXTENSION[init.language](lint)) });
        }
        view.dispatch({ effects: setUnresolved.of(unresolved) });
        return;
      }
      case "focus":
        view.focus();
        return;
      case "reveal": {
        const length = view.state.doc.length;
        const from = Math.min(command.from, length);
        const to = Math.min(command.to, length);
        view.dispatch({
          selection: { anchor: from, head: to },
          effects: EditorView.scrollIntoView(from, { y: "center" }),
        });
        return;
      }
      case "openFind":
        openFind(view);
        return;
      case "format":
        requestFormat(view);
        return;
      case "formatResult": {
        const ask = formats.get(command.serial);
        formats.delete(command.serial);
        if (ask === undefined || command.text === null) return;
        const change = formatChange(view.state, ask, command.text);
        if (change !== null) view.dispatch(change);
        return;
      }
      case "measure":
        view.requestMeasure();
        return;
      case "checkResult":
        showAnswer(view, command.serial, command.findings);
        return;
      case "findResult":
        searches.get(command.serial)?.(command.result);
        searches.delete(command.serial);
        return;
    }
  }

  emit({ type: "ready" });
  requestCheck(view);
  return {
    post,
    destroy() {
      // The last thing typed is committed before the view goes: unmounting must not lose it.
      commit(view);
      release();
      for (const resolve of searches.values()) resolve(null);
      searches.clear();
      formats.clear();
      findRoot?.unmount();
      view.destroy();
    },
  };
}
