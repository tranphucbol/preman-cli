import { describe, expect, test } from "bun:test";
import {
  DocsIndexError,
  GuidePageError,
  docsOverview,
  readDocsIndex,
  rewriteLink,
  rewriteLinks,
  toStarlightPage,
} from "../scripts/guide.js";

const BLOB = "https://github.com/tranphucbol/preman-cli/blob/main";
const README = `# preman

## Documentation

**Using preman**

- [Install](docs/guide/install.md): the npm package, the archives and
  the desktop app.
- [Running from the terminal](docs/guide/cli.md): \`preman run\` and its options.

**Reference**

- [Reference](docs/reference.md): every option.
- [Decisions](docs/decisions/README.md): why it is built this way.

## Not supported
`;

describe("readDocsIndex", () => {
  test("given the README index when read then groups keep their order and pages join continuation lines", () => {
    const groups = readDocsIndex(README);

    expect(groups.map((group) => group.label)).toEqual(["Using preman", "Reference"]);
    expect(groups[0]?.pages[0]).toEqual({
      label: "Install",
      path: "docs/guide/install.md",
      description: "The npm package, the archives and the desktop app.",
      slug: "install",
    });
    expect(groups[0]?.pages[1]?.description).toBe("Preman run and its options.");
  });

  test("given reference.md and a decision when read then the site carries the reference and not the decision", () => {
    const [, reference] = readDocsIndex(README);

    expect(reference?.pages.map((page) => page.slug)).toEqual(["reference", undefined]);
  });

  test("given a README without the section when read then it says to restore it", () => {
    expect(() => readDocsIndex("# preman\n")).toThrow(DocsIndexError);
  });
});

describe("rewriteLink", () => {
  test("given a guide page when rewritten then it is the page's route under the base path", () => {
    expect(rewriteLink("cli.md#in-ci", "docs/guide/flows.md")).toBe("/preman-cli/docs/cli/#in-ci");
    expect(rewriteLink("../reference.md#flows", "docs/guide/flows.md")).toBe("/preman-cli/docs/reference/#flows");
  });

  test("given a GIF when rewritten then it is the copy the site serves", () => {
    expect(rewriteLink("../media/flow.gif", "docs/guide/flows.md")).toBe("/preman-cli/media/flow.gif");
  });

  test("given a file the site does not carry when rewritten then it opens on GitHub", () => {
    expect(rewriteLink("../decisions/116-flows-live-in-folders-of-postman-flows.md", "docs/guide/flows.md")).toBe(
      `${BLOB}/docs/decisions/116-flows-live-in-folders-of-postman-flows.md`,
    );
    expect(rewriteLink("../../tests/fixtures/ws/", "docs/guide/cli.md")).toBe(
      "https://github.com/tranphucbol/preman-cli/tree/main/tests/fixtures/ws/",
    );
  });

  test("given a URL, an anchor or a path outside the repository when rewritten then it is kept", () => {
    expect(rewriteLink("https://example.com/a.md", "docs/guide/cli.md")).toBe("https://example.com/a.md");
    expect(rewriteLink("#options", "docs/guide/cli.md")).toBe("#options");
    expect(rewriteLink("../../../outside.md", "docs/guide/cli.md")).toBe("../../../outside.md");
  });
});

describe("rewriteLinks", () => {
  test("given links in prose, an img tag, inline code and a fence when rewritten then only prose and the tag change", () => {
    const markdown = [
      'See [the CLI](cli.md) and <img src="../media/flow.gif" width="800">.',
      "Write `[x](cli.md)` literally.",
      "```md",
      "[x](cli.md)",
      "```",
    ].join("\n");

    expect(rewriteLinks(markdown, "docs/guide/flows.md").split("\n")).toEqual([
      'See [the CLI](/preman-cli/docs/cli/) and <img src="/preman-cli/media/flow.gif" width="800">.',
      "Write `[x](cli.md)` literally.",
      "```md",
      "[x](cli.md)",
      "```",
    ]);
  });
});

describe("toStarlightPage", () => {
  const entry = { label: "Flows", path: "docs/guide/flows.md", description: "Flows on a canvas.", slug: "flows" };

  test("given a guide page when converted then its heading becomes the title and the body follows", () => {
    const page = toStarlightPage("# Flows\n\nRun [it](cli.md).\n", entry);

    expect(page).toBe(
      [
        "---",
        'title: "Flows"',
        'description: "Flows on a canvas."',
        'editUrl: "https://github.com/tranphucbol/preman-cli/edit/main/docs/guide/flows.md"',
        "---",
        "",
        "Run [it](/preman-cli/docs/cli/).",
        "",
      ].join("\n"),
    );
  });

  test("given a page without a title line when converted then it says which page", () => {
    expect(() => toStarlightPage("Flows\n", entry)).toThrow(GuidePageError);
  });
});

describe("docsOverview", () => {
  test("given the index when rendered then each group is a card grid and GitHub pages link out", () => {
    const overview = docsOverview(readDocsIndex(README));

    expect(overview).toContain("## Using preman");
    expect(overview).toContain('href="/preman-cli/docs/install/"');
    expect(overview).toContain(`href="${BLOB}/docs/decisions/README.md"`);
  });
});
