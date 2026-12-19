import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { MOD, closeAll, closeSettings, open, pick, row, waitForTree } from "../support.js";

// The SQL fixture workspace on its committed SQLite file (tests/e2e/sql.ts): one collection, four
// requests.
const FIXTURE_ROW_COUNT = 5;
const ENVIRONMENT = "local";
// staging leaves db unset, so no connection is named.
const UNSET_ENVIRONMENT = "staging";
const QUERY = "#sql-query .cm-content";
const ONE_LINE = "UPDATE orders SET status = 'cancelled' WHERE status = 'pending'";
// UPDATE, the table, SET, its assignment, WHERE, its condition.
const FORMATTED_LINES = 6;
const ORDERS_ID = "postman/collections/shop/Orders By Merchant.request.yaml";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const LIGHT_THEME = "jetbrains-light";
const SETTLE_MS = 400;

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function theme(id: string): Promise<void> {
  await $("#open-settings").click();
  await pick("#settings-theme", id);
  await closeSettings();
}

async function run(): Promise<void> {
  await $("#request-send").click();
  await expect($("#response-pane[data-status='done']")).toBeDisplayed();
}

describe("a SQL request against the shop's SQLite file", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await pick("#environment-select", ENVIRONMENT);
  });

  // A failed test leaves a picture of the window behind, since the box shows nothing.
  afterEach(async function () {
    if (this.currentTest?.state === "failed") await shoot(`failed-${this.currentTest.title}`);
  });

  after(closeAll);

  it("givenOrdersByMerchant_whenOpened_thenTheBarShowsItsConnectionAndTheQueryTab", async () => {
    await open("Orders By Merchant");
    await expect($("#request-editor")).toHaveAttribute("data-node", ORDERS_ID);
    await expect($("#sql-connection")).toHaveValue("{{db}}");
    await expect($("#request-send")).toHaveText(expect.stringContaining("Run"));
    await expect($("#request-tab-body")).toBeDisplayed();
    await expect($("#sql-query")).toHaveText(expect.stringContaining("FROM {{table}}"));
    await expect($("#request-tab-params")).not.toBeExisting();
  });

  it("givenOrdersByMerchant_whenTheEnvironmentLosesDb_thenTheBarSaysWhichVariableIsNotSet", async () => {
    await expect($("#sql-target")).toHaveAttribute("data-brand", "sqlite");
    await expect($("#sql-target-name")).toHaveText("SQLite");
    await $("#sql-target").moveTo();
    await expect($("#sql-target-card [data-hop='db']")).toHaveText(expect.stringContaining("shop"));
    await shoot("sql-target-preman-dark");
    await pick("#environment-select", UNSET_ENVIRONMENT);
    await expect($("#sql-target")).toHaveAttribute("data-brand", "database");
    await expect($("#sql-target-name")).toHaveText("Not set");
    await $("#sql-target").moveTo();
    await expect($("#sql-target-card [data-missing='db']")).toHaveText(`{{db}} is not set in ${UNSET_ENVIRONMENT}`);
    await pick("#environment-select", ENVIRONMENT);
    await expect($("#sql-target")).toHaveAttribute("data-brand", "sqlite");
  });

  it("givenTheConnectionPicker_whenOpened_thenItListsTheWorkspacesConnections", async () => {
    await $("#sql-connections").click();
    await expect($("#sql-connection-list [data-connection='shop']")).toHaveText(expect.stringContaining("shop.db"));
    await expect($("#sql-connection-list [data-connection='perf_db']")).toHaveText(
      expect.stringContaining("perf.db.internal:3306"),
    );
    await expect($("#sql-connection-list [data-connection='mysql']")).toBeDisplayed();
    await browser.keys("Escape");
    await expect($("#sql-connection-list")).not.toBeExisting();
  });

  it("givenOrdersByMerchant_whenRun_thenItsRowsFillTheGrid", async () => {
    await run();
    await expect($("#response-tab-rows")).toBeDisplayed();
    await expect($("#response-tab-headers")).not.toBeExisting();
    await expect($("#sql-summary")).toHaveText("4 rows");
    await expect($("#sql-columns")).toHaveText(expect.stringContaining("created_at"));
    await expect($$("#sql-rows [data-row]")).toBeElementsArrayOfSize(4);
    await $("#sql-rows [data-cell='1:3']").click();
    await expect($("#sql-cell")).toHaveText("gift wrap");
    await shoot("sql-rows-preman-dark");
    await theme(LIGHT_THEME);
    await shoot(`sql-rows-${LIGHT_THEME}`);
    await theme("preman-dark");
  });

  it("givenCancelPending_whenRunReadOnly_thenThePaneSaysTheWriteWasRefused", async () => {
    await open("Cancel Pending");
    await run();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("this request is read-only"));
    await shoot("sql-refused-preman-dark");
  });

  it("givenCancelPendingOnOneLine_whenFormatted_thenItIsLaidOutAndUndoPutsItBack", async () => {
    await open("Cancel Pending");
    await expect($(QUERY)).toHaveText(ONE_LINE);
    await $("#sql-format").click();
    await expect($(QUERY)).toHaveText(expect.stringContaining("SET"));
    await expect($$(`${QUERY} .cm-line`)).toBeElementsArrayOfSize(FORMATTED_LINES);
    await shoot("sql-formatted-preman-dark");
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await $(QUERY).click();
    await browser.keys([MOD, "z"]);
    await expect($(QUERY)).toHaveText(ONE_LINE);
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
  });

  it("givenMissingColumn_whenTypedIntoAndUndone_thenTheTabIsCleanAgain", async () => {
    await open("Missing Column");
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
    const saved = await $(QUERY).getText();
    await $(QUERY).click();
    await browser.keys(["End", "x"]);
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await browser.keys([MOD, "z"]);
    await expect($(QUERY)).toHaveText(saved);
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
  });

  it("givenMarkShipped_whenRunAndCommitted_thenTheRowsStayChanged", async () => {
    await open("Mark Shipped");
    await run();
    await expect($("#sql-hold")).toHaveText(expect.stringContaining("Rolls back after"));
    await shoot("sql-hold-preman-dark");
    await $("#sql-commit").click();
    await expect($("#sql-finished")).toHaveText("Committed.");
    await expect($("#response-summary")).toHaveText(expect.stringContaining("COMMITTED"));
    await open("Orders By Merchant");
    await run();
    await expect($("#sql-rows [data-cell='0:1']")).toHaveText("shipped");
  });

  it("givenMissingColumn_whenRun_thenTheServersErrorNamesTheColumn", async () => {
    await open("Missing Column");
    await run();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("merchant"));
    await expect($("#response-failure")).toHaveText(expect.stringContaining("The statement was refused"));
    await shoot("sql-error-preman-dark");
  });

  it("givenTheLogoPreference_whenChosen_thenTheSidebarDrawsTheDatabasesLogo", async () => {
    await expect(row("Orders By Merchant").$("[data-sql-mark='label']")).toBeDisplayed();
    await $("#open-settings").click();
    await $("#sql-mark-logo").click();
    await closeSettings();
    await expect(row("Orders By Merchant").$("[data-sql-mark='logo'] [data-glyph='sqlite']")).toBeDisplayed();
    await shoot("sql-logo-preman-dark");
    await $("#open-settings").click();
    await $("#sql-mark-label").click();
    await closeSettings();
    await expect(row("Orders By Merchant").$("[data-sql-mark='label']")).toBeDisplayed();
  });
});
