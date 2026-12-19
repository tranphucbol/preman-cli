import { readFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, pickItem, waitForTree } from "../support.js";

// Connections made, edited, tested, traced and deleted from the window (record 133), on a copy of
// tests/fixtures/sql-ws (sql.ts). The servers are the ones crates/preman-sql/tests/live.rs uses,
// named by PREMAN_SQL_MYSQL_URL, PREMAN_SQL_TIDB_URL and PREMAN_SQL_POSTGRES_URL; a test whose
// server is not named is skipped.
const FIXTURE_ROW_COUNT = 5;
const SHARED_ENVIRONMENT = "local";
const PERSONAL_ENVIRONMENT = "mine";
const CREATE_PERSONAL_ENVIRONMENT = "\u0000create-personal";
const MYSQL_URL = process.env.PREMAN_SQL_MYSQL_URL ?? "";
const TIDB_URL = process.env.PREMAN_SQL_TIDB_URL ?? "";
const POSTGRES_URL = process.env.PREMAN_SQL_POSTGRES_URL ?? "";
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const CONNECTIONS_FILE = join(WORKSPACE, ".postman", "connections.yaml");
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const SETTLE_MS = 400;
const ORDERS = "orders_db";
const RISK = "risk";
const LEDGER = "ledger";
const MOVED_PASSWORD = "{{ordersPw}}";

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

function connectionsFile(): string {
  return readFileSync(CONNECTIONS_FILE, "utf8");
}

/** Pastes `text` into the field: one input event carrying all of it, as a paste sends. */
async function paste(selector: string, text: string): Promise<void> {
  await $(selector).click();
  await browser.execute(
    (target: string, value: string) => {
      const field = document.querySelector<HTMLInputElement>(target);
      if (!field) throw new Error(`no ${target}`);
      field.value = value;
      field.dispatchEvent(new Event("input", { bubbles: true }));
    },
    selector,
    text,
  );
}

/** Types into a field and commits it, as leaving the field does. */
async function commit(selector: string, text: string): Promise<void> {
  await $(selector).click();
  await $(selector).setValue(text);
  await browser.keys("Enter");
}

async function newConnection(name: string, url: string): Promise<void> {
  await $("#sidebar-new-connection").click();
  await expect($("#connection-editor")).toBeDisplayed();
  await paste("#connection-url", url);
  await expect($("#connection-host")).toBeDisplayed();
  await commit("#connection-name", name);
}

async function save(): Promise<void> {
  await $("#connection-save").click();
  await expect($("#connection-editor")).toHaveAttribute("data-dirty", "false");
}

async function test(): Promise<void> {
  await $("#connection-test").click();
  await expect($("#connection-test-tag")).toBeExisting();
}

async function openConnection(name: string): Promise<void> {
  await $(`#sidebar-connections [data-connection='${name}'] button`).click();
  await expect($("#breadcrumb")).toHaveText(expect.stringContaining(name));
}

async function rightClickConnection(name: string): Promise<void> {
  await browser.execute((target: string) => {
    const row = document.querySelector(`#sidebar-connections [data-connection="${target}"]`);
    if (!row) throw new Error(`no connection row ${target}`);
    const box = row.getBoundingClientRect();
    row.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: box.x + 20, clientY: box.y + 8 }),
    );
  }, name);
}

describe("connections edited from the window", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await pick("#environment-select", CREATE_PERSONAL_ENVIRONMENT);
    await $("#ask-name").setValue(PERSONAL_ENVIRONMENT);
    await $("#ask-submit").click();
    await expect($("#environment-select")).toHaveAttribute("value", PERSONAL_ENVIRONMENT);
  });

  afterEach(async function () {
    if (this.currentTest?.state === "failed") await shoot(`failed-${this.currentTest.title}`);
  });

  after(closeAll);

  it("givenTheFixture_whenTheSidebarOpens_thenItListsTheConnectionsAndWhatIsNotSetHere", async () => {
    await expect($("#sidebar-connections [data-connection='shop']")).toBeDisplayed();
    // `mine` names none of the fixture's url variables, so the server ones reach nowhere here.
    await expect($("#sidebar-connections [data-connection='mysql']")).toHaveText(
      expect.stringContaining(`not set in ${PERSONAL_ENVIRONMENT}`),
    );
    await expect($("#sidebar-connections [data-connection='shop']")).not.toHaveText(expect.stringContaining("not set"));
  });

  it("givenAPastedMysqlUrl_whenSaved_thenTheFieldsFillAndTheFileOnlyGrows", async function () {
    if (!MYSQL_URL) this.skip();
    const before = connectionsFile();
    await newConnection(ORDERS, MYSQL_URL);
    await expect($("#connection-kind")).toHaveText(expect.stringContaining("MySQL"));
    await expect($("#connection-port")).toHaveValue(new URL(MYSQL_URL).port);
    await expect($("#connection-database")).toHaveValue("shop");
    await expect($("#connection-literal-password")).toHaveText(
      expect.stringContaining("This password is written into .postman/connections.yaml, which goes into git."),
    );
    await expect($("#connection-test-note")).toHaveText("Test reaches the database once and closes the connection.");
    await save();
    await expect($("#sidebar-connections [data-connection='orders_db']")).toBeDisplayed();
    const after = connectionsFile();
    expect(after.startsWith(before)).toBe(true);
    expect(after).toContain(`${ORDERS}:\n  url: ${MYSQL_URL}\n`);
    await shoot("connection-mysql-saved");
  });

  it("givenTheMysqlConnection_whenTested_thenTheServerAndWhereItWasReachedRead", async function () {
    if (!MYSQL_URL) this.skip();
    await test();
    await expect($("#connection-test-tag")).toHaveText("CONNECTED");
    await expect($("#connection-test-result")).toHaveText(expect.stringContaining("MySQL 8"));
    await expect($("#connection-test-result")).toHaveText(expect.stringContaining("•••••"));
    await shoot("connection-mysql-connected");
  });

  it("givenAWrongPassword_whenTested_thenTheServersMessageAndCodeRead", async function () {
    if (!MYSQL_URL) this.skip();
    await commit("#connection-password", "wrong");
    await expect($("#connection-test-note")).toHaveText("Not tested since the password changed.");
    await shoot("connection-mysql-password-changed");
    await test();
    await expect($("#connection-test-tag")).toHaveText("ERROR");
    await expect($("#connection-test-message")).toHaveText(expect.stringContaining("Access denied"));
    await expect($("#connection-test-detail")).toHaveText("MySQL 1045, SQLSTATE 28000");
    await shoot("connection-mysql-refused");
  });

  it("givenAClosedPort_whenTested_thenTheCauseReadsUnderTheMessage", async function () {
    if (!MYSQL_URL) this.skip();
    await commit("#connection-port", "1");
    await expect($("#connection-test-note")).toHaveText("Not tested since the port changed.");
    await test();
    await expect($("#connection-test-tag")).toHaveText("ERROR");
    await expect($("#connection-test-message")).toHaveText(expect.stringContaining("could not connect to MySQL"));
    await commit("#connection-port", new URL(MYSQL_URL).port);
    await commit("#connection-password", new URL(MYSQL_URL).password);
    await expect($("#connection-url")).toHaveValue(expect.stringContaining(`:${new URL(MYSQL_URL).port}/`));
  });

  it("givenALiteralPassword_whenMoved_thenThePersonalEnvironmentHoldsItAndTheTestStillPasses", async function () {
    if (!MYSQL_URL) this.skip();
    await $("#connection-move-password").click();
    await expect($("#connection-url")).toHaveValue(expect.stringContaining(MOVED_PASSWORD));
    await expect($("#connection-literal-password")).not.toBeExisting();
    await expect($("#connection-password-note")).toHaveText(
      `From your personal environment for ${PERSONAL_ENVIRONMENT}`,
    );
    await save();
    expect(connectionsFile()).toContain(MOVED_PASSWORD);
    expect(connectionsFile()).not.toContain(`:${new URL(MYSQL_URL).password}@`);
    await test();
    await expect($("#connection-test-tag")).toHaveText("CONNECTED");
    await shoot("connection-mysql-moved");
  });

  it("givenAWrongMovedPassword_whenTested_thenTheFailureNamesTheVariableAndOffersItsEditor", async function () {
    if (!MYSQL_URL) this.skip();
    await commit("#connection-user", "nobody");
    await test();
    await expect($("#connection-test-tag")).toHaveText("ERROR");
    await expect($("#connection-test-failure")).toHaveText(
      expect.stringContaining(
        `The password is ${MOVED_PASSWORD} from your personal environment for ${PERSONAL_ENVIRONMENT}.`,
      ),
    );
    await expect($("#connection-edit-variable")).toHaveText("Edit ordersPw");
    await shoot("connection-mysql-variable");
    await commit("#connection-user", new URL(MYSQL_URL).username);
    await save();
  });

  it("givenATidbUrl_whenTested_thenTidbAnswers", async function () {
    if (!TIDB_URL) this.skip();
    await newConnection(RISK, TIDB_URL);
    await expect($("#connection-kind")).toHaveText(expect.stringContaining("TiDB"));
    await test();
    await expect($("#connection-test-tag")).toHaveText("CONNECTED");
    await expect($("#connection-test-result")).toHaveText(expect.stringContaining("TiDB"));
    await save();
    await shoot("connection-tidb-connected");
  });

  it("givenAPostgresUrl_whenTested_thenPostgresAnswersAndTlsReadsOff", async function () {
    if (!POSTGRES_URL) this.skip();
    await newConnection(LEDGER, POSTGRES_URL);
    await expect($("#connection-kind")).toHaveText(expect.stringContaining("Postgres"));
    await expect($("#connection-tls")).toHaveText(expect.stringContaining("Off"));
    await expect($("#connection-schema")).toBeDisplayed();
    await test();
    await expect($("#connection-test-tag")).toHaveText("CONNECTED");
    await expect($("#connection-test-result")).toHaveText(expect.stringContaining("Postgres"));
    await save();
    await shoot("connection-postgres-connected");
  });

  it("givenRequestsNamingShopThroughDb_whenUsedByOpens_thenTheyCountWhereDbIsShop", async () => {
    await pick("#environment-select", SHARED_ENVIRONMENT);
    await openConnection("shop");
    await expect($("#connection-tab-used-by")).toHaveText(expect.stringContaining("4"));
    await $("#connection-tab-used-by").click();
    await expect($$("#connection-used-by [data-request]")).toBeElementsArrayOfSize(4);
    await expect($("#connection-used-by-note")).toHaveText(
      `Requests that write {{db}} count here when db is shop in ${SHARED_ENVIRONMENT}.`,
    );
    await shoot("connection-used-by");
  });

  it("givenShopInUse_whenDeleteIsAsked_thenTheDialogNamesTheRequestsAndCancelKeepsIt", async () => {
    await rightClickConnection("shop");
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("Delete shop?"));
    await expect($("#ask-dialog")).toHaveText(
      expect.stringContaining("Four requests name it. They stop running until they name another connection."),
    );
    await expect($$("#ask-items li")).toBeElementsArrayOfSize(4);
    await shoot("connection-delete-in-use");
    await $("#ask-cancel").click();
    await expect($("#sidebar-connections [data-connection='shop']")).toBeDisplayed();
  });

  it("givenAConnectionNoRequestNames_whenDeleted_thenItLeavesTheFileAndTheSidebar", async function () {
    if (!MYSQL_URL) this.skip();
    await rightClickConnection(ORDERS);
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining(`Delete ${ORDERS}?`));
    await expect($("#ask-items")).not.toBeExisting();
    await $("#ask-submit").click();
    await expect($(`#sidebar-connections [data-connection='${ORDERS}']`)).not.toBeExisting();
    expect(connectionsFile()).not.toContain(`${ORDERS}:`);
    expect(connectionsFile()).toContain("shop:");
  });
});
