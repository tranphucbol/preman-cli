import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { GUIDE_DIRECTORY, readDocsIndex } from "../scripts/guide.js";

/**
 * The guide's writing rules that a script can hold (CONTRIBUTING.md, Write the guide): every page
 * is in the README index and starts with its title, prose paragraphs stay under the word limit, and
 * every relative link and image points at a file that exists.
 */
const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const PARAGRAPH_WORD_LIMIT = 120;
const FENCE = /^\s*(```|~~~)/;
const NOT_PROSE = /^\s*(#|\||[-*+] |\d+\. |>|<|!\[)/;
const RELATIVE_TARGET = /(?:\]\(|\b(?:src|href)=")(?![a-z][a-z0-9+.-]*:|#|\/)([^)\s"#]+)/gi;
const INLINE_CODE = /`+[^`]*?`+/g;

const readme = readFileSync(join(ROOT, "README.md"), "utf8");
const guidePages = readdirSync(join(ROOT, GUIDE_DIRECTORY))
  .filter((name) => name.endsWith(".md"))
  .map((name) => `${GUIDE_DIRECTORY}/${name}`);

function read(path: string): string {
  return readFileSync(join(ROOT, path), "utf8");
}

/** Prose lines grouped into paragraphs, without fences, headings, lists, tables, quotes and HTML. */
function paragraphs(markdown: string): string[] {
  const found: string[] = [];
  let current: string[] = [];
  let fence: string | undefined;
  const close = () => {
    if (current.length > 0) found.push(current.join(" "));
    current = [];
  };
  for (const line of markdown.split("\n")) {
    const marker = FENCE.exec(line)?.[1];
    if (marker && (fence === undefined || marker === fence)) {
      close();
      fence = fence === undefined ? marker : undefined;
      continue;
    }
    if (fence !== undefined) continue;
    if (line.trim() === "" || NOT_PROSE.test(line)) {
      close();
      continue;
    }
    current.push(line.trim());
  }
  close();
  return found;
}

function words(text: string): number {
  return text.split(/\s+/).filter(Boolean).length;
}

function outsideCode(markdown: string): string {
  return markdown
    .split(FENCE)
    .filter((_part, index) => index % 4 === 0)
    .join("\n")
    .replace(INLINE_CODE, "");
}

describe("the guide", () => {
  test("given the guide pages when the README index is read then each page is listed once", () => {
    const indexed = readDocsIndex(readme).flatMap((group) => group.pages.map((page) => page.path));

    expect(guidePages.filter((path) => !indexed.includes(path))).toEqual([]);
    expect(new Set(indexed).size).toBe(indexed.length);
  });

  test.each(guidePages)("given %s when read then it starts with its title", (path) => {
    expect(read(path).startsWith("# ")).toBe(true);
  });

  test.each(guidePages)(
    `given %s when its paragraphs are counted then each stays under ${PARAGRAPH_WORD_LIMIT} words`,
    (path) => {
      const long = paragraphs(read(path))
        .filter((paragraph) => words(paragraph) >= PARAGRAPH_WORD_LIMIT)
        .map((paragraph) => `${words(paragraph)} words: ${paragraph.slice(0, 80)}...`);

      expect(long).toEqual([]);
    },
  );

  test.each([...guidePages, "docs/reference.md", "README.md"])(
    "given %s when its relative links are resolved then each file exists",
    (path) => {
      const missing = [...outsideCode(read(path)).matchAll(RELATIVE_TARGET)]
        .map((match) => match[1] ?? "")
        .filter((target) => !existsSync(join(ROOT, dirname(path), decodeURI(target))));

      expect(missing).toEqual([]);
    },
  );
});
