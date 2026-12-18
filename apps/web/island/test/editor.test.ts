/**
 * The editor rules that cannot be checked by reading them.
 *
 * Both are facts about CodeMirror's cascade rather than about the style object, and both were
 * once wrong in a way that looked entirely reasonable in a diff: the selection band was styled,
 * with the right token, in a rule that lost — first to a base-theme selector with two more
 * classes in it, and then, on the one line that mattered, to an opaque active line painted above
 * the layer the band is drawn on. The editor reported no error and simply showed nothing.
 *
 * So what is asserted here is not "the band has a colour". It is the shape of the selector and
 * the kind of colour, which is the part a later simplification would take out.
 */
import { describe, expect, it } from "bun:test";

import { completionFor, offersData, offersOnMount } from "../src/ui/completion.js";
import { SELECTING_CLASS, THEME_SPEC } from "../src/ui/editorTheme.js";

/** The class CodeMirror's own base theme reaches the focused band through. Five classes deep. */
const SELECTION_LAYER = ".cm-selectionLayer";
const SELECTION_BACKGROUND = ".cm-selectionBackground";
const ACTIVE_LINE = ".cm-activeLine";
const ACCENT = "--color-accent";
/** The row tint. Correct for a tree row, 1.2:1 against the panel, and never the band. */
const ROW_TINT = "--color-selected";
const TRANSPARENT = "transparent";
const COMPLETION_LIST = ".cm-tooltip.cm-tooltip-autocomplete";
const HIGHLIGHTED = "[aria-selected]";
const POPOVER_RADIUS = "var(--radius-popover)";
const MENU_LAYER = "var(--z-index-menu)";
const CONTROL_HEIGHT = "var(--spacing-control)";
const HOVER_TINT = "var(--color-hover)";
const COMPLETION_SELECTOR = /autocomplete|completion/;
const COLOUR_PROPERTY = /^(color|background|backgroundColor|borderColor)$/;
const TOKEN_COLOUR = /^var\(--color-[a-z-]+\)$/;

const RULES: Readonly<Record<string, Record<string, string>>> = THEME_SPEC;

function selectorsMentioning(fragment: string): string[] {
  return Object.keys(RULES).filter((selector) => selector.includes(fragment));
}

describe("the editor theme", () => {
  it("givenTheSelectionRule_whenRead_thenItMatchesTheBaseThemeSelectorDepth", () => {
    const [selector, ...rest] = selectorsMentioning(SELECTION_BACKGROUND);

    expect(rest).toEqual([]);
    expect(selector).toBeDefined();
    // Without this, `&.cm-focused .cm-selectionBackground` is three classes against the base
    // theme's five and an editable editor paints CodeMirror's #233 no matter what is written here.
    expect(selector).toContain(SELECTION_LAYER);
    // And a read-only editor never carries `.cm-focused` at all, so the bare selector has to be
    // in the same rule rather than left behind on the old token.
    expect(selector?.split(/,\s*/)).toContain(SELECTION_BACKGROUND);
  });

  it("givenTheSelectionRule_whenRead_thenTheFillIsDerivedFromTheAccentAndNotTheRowTint", () => {
    const selector = selectorsMentioning(SELECTION_BACKGROUND)[0] ?? "";
    const fill = RULES[selector]?.backgroundColor ?? "";

    expect(fill).toContain(ACCENT);
    expect(fill).not.toContain(ROW_TINT);
  });

  it("givenASelection_whenTheActiveLineIsPainted_thenItStepsOutOfTheBandsWay", () => {
    const [selector, ...rest] = selectorsMentioning(`.${SELECTING_CLASS}`);

    expect(rest).toEqual([]);
    expect(selector).toContain(ACTIVE_LINE);
    expect(RULES[selector ?? ""]?.backgroundColor).toBe(TRANSPARENT);
  });

  it("givenTheCompletionList_whenRead_thenItWearsThePopoverRung", () => {
    const list = RULES[COMPLETION_LIST] ?? {};

    expect(list.borderRadius).toBe(POPOVER_RADIUS);
    expect(list.zIndex).toBe(MENU_LAYER);
    expect(RULES[`${COMPLETION_LIST} > ul > li`]?.height).toBe(CONTROL_HEIGHT);
  });

  it("givenTheHighlightedOption_whenRead_thenItIsTheHoverTintAndNotTheRowTint", () => {
    const [selector, ...rest] = selectorsMentioning(HIGHLIGHTED);

    expect(rest).toEqual([]);
    // Four classes, one deeper than the base theme's `&dark .cm-tooltip-autocomplete ul
    // li[aria-selected]`: any fewer and CodeMirror's blue wins the cascade.
    expect(selector).toBe(`${COMPLETION_LIST} > ul > li${HIGHLIGHTED}`);
    expect(RULES[selector ?? ""]?.background).toBe(HOVER_TINT);
    expect(RULES[selector ?? ""]?.background).not.toContain(ROW_TINT);
  });

  it("givenTheEditorRoot_whenRead_thenItIsolatesCodeMirrorsOwnLayers", () => {
    // The base theme's panels sit at `z-index: 300`; outside a stacking context of the editor's
    // own they cover any page surface on the `--z-index-*` ladder, the token box included.
    expect(RULES["&.cm-editor"]?.isolation).toBe("isolate");
  });

  it("givenTheCompletionRules_whenRead_thenEveryColourIsAToken", () => {
    const completionRules = Object.entries(RULES).filter(([selector]) => COMPLETION_SELECTOR.test(selector));
    const colours = completionRules.flatMap(([, rule]) =>
      Object.entries(rule)
        .filter(([property]) => COLOUR_PROPERTY.test(property))
        .map(([, value]) => value),
    );

    expect(colours.length).toBeGreaterThan(0);
    for (const colour of colours) expect(colour).toMatch(TOKEN_COLOUR);
  });
});

describe("the completion list's install", () => {
  it("givenAnFqlEditor_whenEditable_thenItCarriesTheList", () => {
    expect(completionFor(offersOnMount("fql"), false)).not.toEqual([]);
  });

  it("givenAnFqlEditor_whenReadOnly_thenItCarriesNoList", () => {
    expect(completionFor(offersOnMount("fql"), true)).toEqual([]);
  });

  it("givenAPlainEditor_whenMounted_thenItCarriesNoList", () => {
    for (const language of ["json", "json-template", "javascript", "yaml", "text"] as const) {
      expect(completionFor(offersOnMount(language), false)).toEqual([]);
    }
  });

  it("givenAMessageShape_whenSent_thenItInstallsTheListAndAFailedOneDoesNot", () => {
    const shape = { root: "a.B", messages: { "a.B": { fields: [] } }, warnings: [] };
    expect(offersData({ type: "setMessageShape", shape })).toBe(true);
    expect(offersData({ type: "setMessageShape", shape: null })).toBe(false);
  });

  it("givenVariables_whenSent_thenOnlyANonEmptyListInstallsTheList", () => {
    const name = { name: "greeting", scope: "environment" as const, layer: "LOCAL" };
    expect(offersData({ type: "setVariables", variables: { names: [name], dynamic: [] } })).toBe(true);
    expect(offersData({ type: "setVariables", variables: { names: [], dynamic: ["$guid"] } })).toBe(true);
    expect(offersData({ type: "setVariables", variables: { names: [], dynamic: [] } })).toBe(false);
  });

  it("givenAScriptContext_whenSent_thenItInstallsTheList", () => {
    expect(offersData({ type: "setScriptContext", context: { protocol: "http", phase: "before" } })).toBe(true);
  });
});
