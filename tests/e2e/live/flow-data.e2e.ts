import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, waitForTree } from "../support.js";

// Postman's Data blocks run by the real engine, with no request at all. A JSON Template holds
// three people; a For sends each through a Select that reads its name, and a text Template joins
// that name to a prefix a Create Variable keeps outside the loop. Inside the loop a second Create
// Variable keeps each label and a Get Variable reads it back for the Collect, pass by pass.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/data.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const NODES = 11;
const PEOPLE = [
  { id: 1, name: "ann" },
  { id: 2, name: "bob" },
  { id: 3, name: "cy" },
];
const LABELS = ["order-ann", "order-bob", "order-cy"];
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

type Json = Record<string, unknown>;

function node(type: string, x: number, y: number, config: Json): Json {
  return { type, pos: { x, y }, config, ui: { data: {}, namedInputsExpanded: false } };
}

function wire(source: string, sourcePort: string, target: string, targetPort: string): Json {
  return { source, sourcePort, target, targetPort };
}

function reference(id: string, key: string): Json {
  return { id, type: "value/reference@2", kind: "reference", value: "", key };
}

function dataFlow(): string {
  return JSON.stringify(
    {
      version: 1,
      name: "Data",
      flow: {
        nodes: {
          p30ple01: node("preman/template@1", 0, 0, { language: "json", template: JSON.stringify(PEOPLE) }),
          s7r1ng01: node("TYPE_STRING", 0, 320, { value: "order-" }),
          cr3ate01: node("preman/create-variable@1", 360, 320, { name: "prefix" }),
          g3tvar01: node("preman/get-variable@1", 720, 320, { variable: "cr3ate01" }),
          f0r00001: node("preman/for@1", 360, 0, {}),
          s3lect01: node("value/reference@2", 720, 0, { value: "name", type: "string" }),
          t3mpl001: node("preman/template@1", 1080, 0, {
            language: "text",
            template: "{{prefix}}{{name}}",
            variables: [reference("v0pref01", "prefix"), reference("v0name01", "name")],
          }),
          cr3ate02: node("preman/create-variable@1", 1440, 0, { name: "label" }),
          g3tvar02: node("preman/get-variable@1", 1440, 320, { variable: "cr3ate02" }),
          c0llect1: node("preman/collect@1", 1800, 320, {}),
          "0utput01": node("ev/output@2", 2160, 320, {
            outputs: [{ id: "o0lab001", key: "labels", typeDef: { type: "any" } }],
          }),
        },
        connections: {
          c0nn0001: wire("p30ple01", "value", "f0r00001", "list"),
          c0nn0002: wire("s7r1ng01", "value", "cr3ate01", "data"),
          c0nn0003: wire("f0r00001", "item", "s3lect01", "in"),
          c0nn0004: wire("s3lect01", "out", "t3mpl001", "variables|v0name01"),
          c0nn0005: wire("g3tvar01", "value", "t3mpl001", "variables|v0pref01"),
          c0nn0006: wire("t3mpl001", "value", "cr3ate02", "data"),
          c0nn0007: wire("g3tvar02", "value", "c0llect1", "item"),
          c0nn0008: wire("c0llect1", "list", "0utput01", "outputs|o0lab001"),
        },
        io: { o0lab001: { type: "output", name: "labels", typeDef: { type: "any" } } },
        config: { definitions: {}, constants: {} },
      },
    },
    null,
    "\t",
  );
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function state(id: string): Promise<string> {
  return (await $(`#flow-canvas [data-node="${id}"]`).getAttribute("data-state")) ?? "";
}

describe("Postman's data blocks, run by the real engine", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    mkdirSync(join(WORKSPACE, "postman", "flows"), { recursive: true });
    writeFileSync(FLOW_FILE, dataFlow());
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the data flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
  });

  it("givenThreePeople_whenRun_thenEachLabelJoinsTheKeptPrefixToTheSelectedName", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
    await expect($('#flow-canvas [data-node="s3lect01"]')).toHaveText(expect.stringContaining("name"));
    await $("#flow-fit").click();
    await $("#flow-run").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run never completed",
    });
    for (const id of ["s7r1ng01", "g3tvar01", "s3lect01", "t3mpl001", "g3tvar02", "0utput01"]) {
      expect(await state(id)).toBe("done");
    }
    await expect($('[data-pass="t3mpl001"]')).toHaveText("3/3");
    await expect($('[data-gathered="c0llect1"]')).toHaveText("3 items");
    // The cards preview what each data block sent last.
    await expect($('[data-node="t3mpl001"] [data-preview="value"]')).toHaveText(expect.stringContaining("order-cy"));
    await expect($('[data-node="s3lect01"] [data-preview="out"]')).toHaveText(expect.stringContaining("cy"));
    await expect($('[data-node="0utput01"]')).toHaveText(expect.stringContaining(LABELS[0]));
    await shoot("flow-data-run");
  });

  it("givenTheFlowFile_whenRead_thenItKeepsPostmansSelectShape", () => {
    const doc = JSON.parse(readFileSync(FLOW_FILE, "utf8")) as { flow: { nodes: Record<string, Json> } };
    expect(doc.flow.nodes.s3lect01).toMatchObject({ type: "value/reference@2", config: { value: "name" } });
  });
});
