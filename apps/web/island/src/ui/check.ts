/**
 * What the engine finds wrong with an editor's text, read the way Send and `preman lint` read it
 * (record 123). The island parses nothing itself: the page asks the engine with each commit and
 * hands the answer back, tagged with the serial it was asked under.
 *
 * An answer is about the text it was asked for, and the user has usually typed since. So the field
 * keeps the changes made after the newest request and maps a landing answer through them, and maps
 * what it already holds through every edit after that. An answer to an older request is dropped: a
 * newer one is on its way, and showing the older would flash findings the text no longer has.
 *
 * The display is the underline and tooltip lint already draws, the line number in the severity's
 * colour, and a row under the text that says where in words. The row is a bottom panel, reserved
 * while the editor is checked so it never shifts the text when a finding comes or goes (D17).
 */
import { type Diagnostic, forceLinting, linter, nextDiagnostic, previousDiagnostic } from "@codemirror/lint";
import {
  type ChangeDesc,
  ChangeSet,
  type EditorState,
  type Extension,
  MapMode,
  RangeSet,
  StateEffect,
  StateField,
} from "@codemirror/state";
import { type EditorView, GutterMarker, keymap, lineNumberMarkers, type Panel, showPanel } from "@codemirror/view";

export type CheckSeverity = "error" | "warning";

/** `preman-protocol`'s `TextProblem`: `from` and `to` are UTF-16 offsets, the document's units. */
export interface CheckFinding {
  readonly severity: CheckSeverity;
  readonly message: string;
  readonly remedy: string;
  readonly from: number;
  readonly to: number;
}

export interface CheckState {
  /** The newest request's serial; 0 before the first. */
  readonly asked: number;
  /** The edits since that request, which an answer to it is mapped through when it lands. */
  readonly since: ChangeDesc;
  /** The findings shown, mapped onto the current document. */
  readonly findings: readonly CheckFinding[];
  /** The serial of the answer they came from; 0 until one landed. */
  readonly answered: number;
}

export const checkAsked = StateEffect.define<number>();
export const checkAnswered = StateEffect.define<{
  readonly serial: number;
  readonly findings: readonly CheckFinding[];
}>();

const NO_FINDINGS: readonly CheckFinding[] = [];
const FIRST_LINE_COLUMN = 1;

function emptyChanges(state: EditorState): ChangeDesc {
  return ChangeSet.empty(state.doc.length).desc;
}

/**
 * `null` when the edit deleted what the finding points at: its message would be about text that is
 * gone. An empty range, a point between two characters, survives anything but a deletion around it.
 */
export function mapFinding(finding: CheckFinding, changes: ChangeDesc): CheckFinding | null {
  if (finding.from === finding.to) {
    const at = changes.mapPos(finding.from, -1, MapMode.TrackDel);
    return at === null ? null : { ...finding, from: at, to: at };
  }
  const from = changes.mapPos(finding.from, 1);
  const to = changes.mapPos(finding.to, -1);
  return to <= from ? null : { ...finding, from, to };
}

function mapFindings(findings: readonly CheckFinding[], changes: ChangeDesc): readonly CheckFinding[] {
  if (changes.empty) return findings;
  return findings.map((finding) => mapFinding(finding, changes)).filter((finding) => finding !== null);
}

/** Answers are clamped to the document they land in: a stray offset must not throw in a decoration. */
function clamp(findings: readonly CheckFinding[], length: number): readonly CheckFinding[] {
  return findings.map((finding) => {
    const from = Math.min(Math.max(finding.from, 0), length);
    return { ...finding, from, to: Math.min(Math.max(finding.to, from), length) };
  });
}

export const checkField = StateField.define<CheckState>({
  create: (state) => ({ asked: 0, since: emptyChanges(state), findings: NO_FINDINGS, answered: 0 }),
  update: (value, transaction) => {
    let next = value;
    if (transaction.docChanged) {
      next = {
        ...next,
        since: next.since.composeDesc(transaction.changes.desc),
        findings: mapFindings(next.findings, transaction.changes.desc),
      };
    }
    for (const effect of transaction.effects) {
      if (effect.is(checkAsked)) {
        next = { ...next, asked: effect.value, since: emptyChanges(transaction.state) };
      } else if (effect.is(checkAnswered) && effect.value.serial === next.asked) {
        const answered = clamp(effect.value.findings, next.since.length);
        next = { ...next, findings: mapFindings(answered, next.since), answered: effect.value.serial };
      }
    }
    return next;
  },
});

/** Whether an edit was made since the newest request, or none was made yet: a new one is worth asking. */
export function checkIsStale(state: EditorState): boolean {
  const value = state.field(checkField, false);
  return value !== undefined && (value.asked === 0 || !value.since.empty);
}

function remedyNode(finding: CheckFinding): () => Node {
  return () => {
    const box = document.createElement("div");
    const message = document.createElement("div");
    message.textContent = finding.message;
    const remedy = document.createElement("div");
    remedy.className = "cm-checkRemedy";
    remedy.textContent = finding.remedy;
    box.append(message, remedy);
    return box;
  };
}

/** Pure, so the tests read it without a view. */
export function checkDiagnostics(state: EditorState): Diagnostic[] {
  const value = state.field(checkField, false);
  if (value === undefined) return [];
  return value.findings.map((finding) => ({
    from: finding.from,
    to: finding.to,
    severity: finding.severity,
    message: `${finding.message}. ${finding.remedy}`,
    renderMessage: remedyNode(finding),
  }));
}

class SeverityMarker extends GutterMarker {
  override readonly elementClass: string;

  constructor(readonly severity: CheckSeverity) {
    super();
    this.elementClass = `cm-checkLine-${severity}`;
  }

  override eq(other: GutterMarker): boolean {
    return other instanceof SeverityMarker && other.severity === this.severity;
  }
}

const ERROR_MARKER = new SeverityMarker("error");
const WARNING_MARKER = new SeverityMarker("warning");

/** One marker per line, an error winning over a warning on the same line. */
function severityMarkers(state: EditorState): RangeSet<GutterMarker> {
  const lines = new Map<number, CheckSeverity>();
  for (const finding of state.field(checkField).findings) {
    const line = state.doc.lineAt(finding.from).from;
    if (lines.get(line) !== "error") lines.set(line, finding.severity);
  }
  return RangeSet.of(
    [...lines].map(([from, severity]) => (severity === "error" ? ERROR_MARKER : WARNING_MARKER).range(from)),
    true,
  );
}

/** The first finding in the document, which the row names. */
export function firstFinding(state: EditorState): CheckFinding | null {
  let first: CheckFinding | null = null;
  for (const finding of state.field(checkField).findings)
    if (first === null || finding.from < first.from) first = finding;
  return first;
}

/** The row's words: where the first finding is, what it says, and how many there are. */
export function rowText(state: EditorState): { where: string; message: string; count: string } | null {
  const first = firstFinding(state);
  if (first === null) return null;
  const line = state.doc.lineAt(first.from);
  const total = state.field(checkField).findings.length;
  return {
    where: `Line ${line.number}, column ${first.from - line.from + FIRST_LINE_COLUMN}`,
    message: first.message,
    count: total > 1 ? `1 of ${total}` : "",
  };
}

function footRow(view: EditorView): Panel {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "cm-checkRow";
  row.setAttribute("aria-live", "polite");
  const where = document.createElement("span");
  where.className = "cm-checkRow-where";
  const message = document.createElement("span");
  message.className = "cm-checkRow-message";
  const count = document.createElement("span");
  count.className = "cm-checkRow-count";
  row.append(where, message, count);
  let shown: string | null = null;

  function render(state: EditorState): void {
    // What the end-to-end suites wait on: which answer the row shows, so "nothing found" is a
    // state they can see rather than a pause they guess at.
    row.dataset["answered"] = String(state.field(checkField).answered);
    const text = rowText(state);
    const severity = firstFinding(state)?.severity ?? "";
    const key = text === null ? "" : `${severity}\n${text.where}\n${text.message}\n${text.count}`;
    if (key === shown) return;
    shown = key;
    where.textContent = text?.where ?? "";
    message.textContent = text?.message ?? "";
    count.textContent = text?.count ?? "";
    row.disabled = text === null;
    row.dataset["severity"] = severity;
  }

  // Pressing the row must not take focus from the text: a blur commits the draft, and the click
  // hands focus straight back to the place it names.
  row.addEventListener("mousedown", (event) => {
    event.preventDefault();
  });
  row.addEventListener("click", () => {
    const first = firstFinding(view.state);
    if (first === null) return;
    view.dispatch({ selection: { anchor: first.from }, scrollIntoView: true });
    // WebKitGTK focuses a pressed button after its click listeners have run, so focus moved
    // here would be taken back; handing it over once the event is done keeps it on the text.
    setTimeout(() => {
      view.focus();
    }, 0);
  });
  render(view.state);
  return {
    dom: row,
    update: (update) => {
      render(update.state);
    },
  };
}

/** Run once an answer lands, so the underline does not wait out lint's own delay. */
export function showAnswer(view: EditorView, serial: number, findings: readonly CheckFinding[]): void {
  view.dispatch({ effects: checkAnswered.of({ serial, findings }) });
  forceLinting(view);
}

/** Everything a checked editor carries; an editor without a `check` kind carries none of it. */
export function checked(): Extension {
  return [
    checkField,
    linter((view) => checkDiagnostics(view.state), {
      needsRefresh: (update) =>
        update.transactions.some((transaction) => transaction.effects.some((effect) => effect.is(checkAnswered))),
    }),
    lineNumberMarkers.compute([checkField, "doc"], severityMarkers),
    showPanel.of(footRow),
    keymap.of([
      { key: "F8", run: nextDiagnostic },
      { key: "Shift-F8", run: previousDiagnostic },
    ]),
  ];
}
