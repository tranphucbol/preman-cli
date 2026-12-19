import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, expect } from "@wdio/globals";

import { closeAll, ROW_SELECTOR } from "../support.js";
import { clickVisibly, pause, scene } from "./record.js";
import { ready, waitForTab } from "./steps.js";

// A SQL request run against the SQLite file of tests/fixtures/sql-ws, its rows in the response
// pane. The scene adds the database, its connection and a `shop` collection to its own workspace,
// so the other scenes' sidebar stays as filmed.
const HERE = dirname(fileURLToPath(import.meta.url));
const SHOP_DB = resolve(HERE, "..", "..", "fixtures", "sql-ws", "shop.db");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "shop");
const NAME = "Orders By Merchant";
const ROW = `${ROW_SELECTOR}[data-node-id$="/${NAME}.request.yaml"]`;
const CONNECTIONS = `shop:
  url: sqlite:shop.db
  label: Shop on SQLite
`;
const DEFINITION = `$kind: collection
name: shop
`;
const REQUEST = `$kind: sql-request
name: ${NAME}
connection: shop
query: |-
  SELECT id, status, amount, note, created_at
  FROM orders
  WHERE merchant_id = 1207
  ORDER BY id
order: 10
`;
const ROWS = 4;
const RUN_TIMEOUT_MS = 15_000;

describe("the README's media", () => {
  it("sql", async () => {
    await scene("sql", {
      async setup() {
        await ready();
        copyFileSync(SHOP_DB, join(WORKSPACE, "shop.db"));
        mkdirSync(join(WORKSPACE, ".postman"), { recursive: true });
        writeFileSync(join(WORKSPACE, ".postman", "connections.yaml"), CONNECTIONS);
        mkdirSync(join(COLLECTION, ".resources"), { recursive: true });
        writeFileSync(join(COLLECTION, ".resources", "definition.yaml"), DEFINITION);
        writeFileSync(join(COLLECTION, `${NAME}.request.yaml`), REQUEST);
        await $("#sidebar-connections [data-connection='shop']").waitForExist({
          timeoutMsg: "the shop connection never reached the sidebar",
        });
        await $(ROW).waitForExist({ timeoutMsg: "the SQL request never reached the tree" });
        await $(ROW).scrollIntoView({ block: "center" });
        await closeAll();
      },
      async run() {
        await clickVisibly(ROW);
        await waitForTab(NAME);
        await expect($("#sql-target")).toHaveAttribute("data-brand", "sqlite");
        await pause();
        await clickVisibly("#request-send");
        await $("#response-pane[data-status='done']").waitForExist({
          timeout: RUN_TIMEOUT_MS,
          timeoutMsg: "the query never finished",
        });
        await expect($("#sql-summary")).toHaveText(expect.stringContaining(`${ROWS} rows`));
        await pause(1_500);
        await clickVisibly("#sql-rows [data-cell='1:3']");
        await pause(1_500);
      },
    });
  });
});
