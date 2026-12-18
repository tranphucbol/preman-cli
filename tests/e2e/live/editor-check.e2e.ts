import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { MOD, closeAll, open, waitForTree } from "../support.js";

// The editors ask the engine what Send and `preman lint` would find wrong while the text is typed
// (record 123): an underline on the place, the line number in the severity's colour, and a row
// under the text that names it. The spec file has its own copy of the workspace
// (wdio.live.conf.ts), so the JSON body request it writes is seen by nothing else.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "payment");
const JSON_BODY_FILE = join(COLLECTION, "Json Body.request.yaml");
const XML_BODY_FILE = join(COLLECTION, "Xml Body.request.yaml");
const LONG_BODY_FILE = join(COLLECTION, "Long Body.request.yaml");
const FIXTURE_ROW_COUNT = 7;
const WRITTEN_ROW_COUNT = 3;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const MESSAGE = "#request-editor [data-editor='json-template']";
const SCRIPT = "#request-editor [data-editor='javascript']";
const ERROR_RANGE = ".cm-lintRange-error";
const WARNING_RANGE = ".cm-lintRange-warning";
const ROW = ".cm-checkRow";
const LINT_TOOLTIP = ".cm-tooltip-lint";
const CHECK_TIMEOUT_MS = 10_000;
// A body every token of which is the kind the masking must not mistake for broken JSON (D7).
const JSON_BODY = `$kind: http-request
name: Json Body
url: "{{http_url}}/orders"
method: POST
body:
  type: json
  content: |-
    {
      "id": {{order_id}},
      "name": "{{name}}"
    }
order: 40
`;
// Text nobody parses: an xml body is sent as written, so it is never checked as JSON.
const XML_BODY = `$kind: http-request
name: Xml Body
url: "{{http_url}}/orders"
method: POST
body:
  type: xml
  content: |-
    <order id="{{order_id}}">
      <name>{{name}}</name>
    </order>
order: 41
`;
// Long enough to scroll, so the last line, and the token box it opens, sit on the check row.
const LONG_BODY_PADDING_LINES = 40;
const LONG_BODY_TOKEN = "{{name}}";
const LONG_BODY = `$kind: http-request
name: Long Body
url: "{{http_url}}/orders"
method: POST
body:
  type: json
  content: |-
    {
${Array.from({ length: LONG_BODY_PADDING_LINES }, (_, i) => `      "field_${i}": ${i},`).join("\n")}
      "name": "${LONG_BODY_TOKEN}"
    }
order: 42
`;

async function shoot(name: string): Promise<void> {
  if (SCREENSHOT_DIR) await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

/** The serial of the answer the row shows; it rises with each answer that lands. */
async function answered(editor: string): Promise<number> {
  const value = await $(`${editor} ${ROW}`).getAttribute("data-answered");
  return Number(value ?? "0");
}

/** Waits for an answer newer than `after`, so "nothing found" is read from an answer, not a pause. */
async function nextAnswer(editor: string, after: number): Promise<void> {
  await browser.waitUntil(async () => (await answered(editor)) > after, {
    timeout: CHECK_TIMEOUT_MS,
    timeoutMsg: "the engine's check never answered",
  });
}

/** Puts the caret at the end of `line` (1-based) and types `keys`. */
async function typeAtLineEnd(editor: string, line: number, keys: string[]): Promise<void> {
  await $(`${editor} .cm-content`).click();
  await browser.keys([MOD, Key.Home]);
  for (let step = 1; step < line; step += 1) await browser.keys(Key.ArrowDown);
  await browser.keys(Key.End);
  for (const key of keys) await browser.keys(key);
}

async function lineNumberColour(
  editor: string,
  severity: string,
): Promise<{ line: string; colour: string; token: string }> {
  return browser.execute(
    (scope: string, kind: string) => {
      const marked = document.querySelector(`${scope} .cm-gutterElement.cm-checkLine-${kind}`);
      const probe = document.createElement("span");
      probe.style.color = kind === "error" ? "var(--color-danger)" : "var(--color-warn)";
      document.body.append(probe);
      const token = getComputedStyle(probe).color;
      probe.remove();
      return {
        line: marked?.textContent ?? "",
        colour: marked === null ? "" : getComputedStyle(marked).color,
        token,
      };
    },
    editor,
    severity,
  );
}

describe("the editor's check", () => {
  before(async () => {
    writeFileSync(JSON_BODY_FILE, JSON_BODY);
    writeFileSync(XML_BODY_FILE, XML_BODY);
    writeFileSync(LONG_BODY_FILE, LONG_BODY);
    await waitForTree(FIXTURE_ROW_COUNT + WRITTEN_ROW_COUNT);
  });

  after(async () => {
    await closeAll();
  });

  it("givenTheEchoMessage_whenACommaIsDeleted_thenTheNextLineIsUnderlinedAndNamedInTheRow", async () => {
    await open("Echo");
    await $("#request-tab-body").click();
    await nextAnswer(MESSAGE, 0);
    await expect($(`${MESSAGE} ${ERROR_RANGE}`)).not.toBeExisting();
    const before = await answered(MESSAGE);

    await typeAtLineEnd(MESSAGE, 2, [Key.Backspace]);

    await nextAnswer(MESSAGE, before);
    await expect($(`${MESSAGE} ${ERROR_RANGE}`)).toBeExisting();
    await expect($(`${MESSAGE} ${ROW}`)).toHaveText(expect.stringContaining("Line 3, column 3"));
    const number = await lineNumberColour(MESSAGE, "error");
    expect(number.line).toBe("3");
    expect(number.colour).toBe(number.token);
    await shoot("check-message-invalid");

    await $(`${MESSAGE} ${ERROR_RANGE}`).moveTo();
    await expect($(LINT_TOOLTIP)).toHaveText(expect.stringContaining("the request fails before it is sent"));
    await shoot("check-message-tooltip");
  });

  it("givenAFinding_whenItsRowIsClicked_thenTheCaretMovesToIt", async () => {
    await $(`${MESSAGE} .cm-content`).click();
    await browser.keys([MOD, Key.Home]);
    await $(`${MESSAGE} ${ROW}`).click();

    await expect($(`${MESSAGE} .cm-activeLine`)).toHaveText(expect.stringContaining('"amount"'));
    await browser.waitUntil(
      () =>
        browser.execute(
          (scope: string) => document.activeElement === document.querySelector(`${scope} .cm-content`),
          MESSAGE,
        ),
      { timeoutMsg: "the text did not take focus back from the row" },
    );
    await shoot("check-caret-after-row");
  });

  it("givenTheBrokenMessage_whenTheCommaIsTypedBack_thenTheUnderlineClears", async () => {
    const before = await answered(MESSAGE);

    await typeAtLineEnd(MESSAGE, 2, [","]);

    await nextAnswer(MESSAGE, before);
    await expect($(`${MESSAGE} ${ERROR_RANGE}`)).not.toBeExisting();
    await expect($(`${MESSAGE} ${ROW}`)).toBeDisabled();
  });

  it("givenTheAfterResponseScript_whenAParenIsTypedOnLineTwo_thenLineTwoIsUnderlined", async () => {
    await $("#request-tab-scripts").click();
    await $("#script-phase-test").click();
    await nextAnswer(SCRIPT, 0);
    const before = await answered(SCRIPT);

    await typeAtLineEnd(SCRIPT, 2, [")"]);

    await nextAnswer(SCRIPT, before);
    await expect($(`${SCRIPT} ${ERROR_RANGE}`)).toBeExisting();
    await expect($(`${SCRIPT} ${ROW}`)).toHaveText(expect.stringContaining("Line 2"));
    await $(`${SCRIPT} ${ERROR_RANGE}`).moveTo();
    await expect($(LINT_TOOLTIP)).toHaveText(expect.stringContaining("This does not parse"));
    await shoot("check-script-error");
  });

  it("givenAJsonBodyWithTokens_whenChecked_thenNothingIsUnderlined", async () => {
    await open("Json Body");
    await $("#request-tab-body").click();

    await nextAnswer(MESSAGE, 0);

    expect(await $$(`${MESSAGE} ${ERROR_RANGE}, ${MESSAGE} ${WARNING_RANGE}`).length).toBe(0);
    await expect($(`${MESSAGE} ${ROW}`)).toBeDisabled();
    await shoot("check-token-body-clean");
  });

  it("givenTheJsonBody_whenACommentIsTyped_thenItIsAWarning", async () => {
    const before = await answered(MESSAGE);

    await typeAtLineEnd(MESSAGE, 2, [..." // note"]);

    await nextAnswer(MESSAGE, before);
    await expect($(`${MESSAGE} ${WARNING_RANGE}`)).toBeExisting();
    await expect($(`${MESSAGE} ${ERROR_RANGE}`)).not.toBeExisting();
    await expect($(`${MESSAGE} ${ROW}`)).toHaveText(expect.stringContaining("Line 2"));
    const number = await lineNumberColour(MESSAGE, "warning");
    expect(number.line).toBe("2");
    expect(number.colour).toBe(number.token);
  });

  it("givenAnXmlBody_whenShown_thenNothingIsChecked", async () => {
    await open("Xml Body");
    await $("#request-tab-body").click();

    await expect($(`${MESSAGE} .cm-content`)).toHaveText(expect.stringContaining("<order"));
    await expect($(`${MESSAGE} ${ROW}`)).not.toBeExisting();
    expect(await $$(`${MESSAGE} ${ERROR_RANGE}, ${MESSAGE} ${WARNING_RANGE}`).length).toBe(0);
  });

  it("givenATokenOnTheLastLine_whenClicked_thenTheTokenBoxPaintsOverTheCheckRow", async () => {
    await open("Long Body");
    await $("#request-tab-body").click();
    await nextAnswer(MESSAGE, 0);
    await $(`${MESSAGE} .cm-content`).click();
    await browser.keys([MOD, Key.End]);

    const at = await tokenPoint(MESSAGE, LONG_BODY_TOKEN);
    await browser.action("pointer").move(at).down().up().perform();
    await expect($("#token-box")).toBeDisplayed();

    // CodeMirror puts its panels at `z-index: 300`; the box is a `z-menu` surface and only wins
    // while the editor keeps those layers to itself.
    const hit = await browser.execute((scope: string) => {
      const box = document.querySelector("#token-box")?.getBoundingClientRect();
      const row = document.querySelector(`${scope} .cm-checkRow`)?.getBoundingClientRect();
      if (!box || !row) return { overlaps: false, inBox: false };
      const overlaps = box.top < row.top && box.bottom > row.bottom;
      const top = document.elementFromPoint(box.left + box.width / 2, row.top + row.height / 2);
      return { overlaps, inBox: top?.closest("#token-box") !== null };
    }, MESSAGE);
    expect(hit).toEqual({ overlaps: true, inBox: true });
    await shoot("check-token-box-over-row");
  });
});

/** The viewport point of a character inside `token`'s first occurrence in `editor`'s text. */
async function tokenPoint(editor: string, token: string): Promise<{ x: number; y: number }> {
  const point = await browser.execute(
    (scope: string, text: string) => {
      const line = [...document.querySelectorAll(`${scope} .cm-line`)].find((l) => l.textContent?.includes(text));
      if (!line) return null;
      // A character inside the name: the braces' edges resolve to the text beside the token.
      const target = (line.textContent ?? "").indexOf(text) + 3;
      const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
      let seen = 0;
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const length = node.textContent?.length ?? 0;
        if (seen + length > target) {
          const range = document.createRange();
          range.setStart(node, target - seen);
          range.setEnd(node, target - seen + 1);
          const rect = range.getBoundingClientRect();
          return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
        }
        seen += length;
      }
      return null;
    },
    editor,
    token,
  );
  if (!point) throw new Error(`${token} is not on screen in ${editor}`);
  return point;
}
