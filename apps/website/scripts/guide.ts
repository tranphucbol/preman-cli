import { posix } from "node:path";
import { DOCS_ROUTE, MEDIA_ROUTE, repositoryEditUrl, repositoryFileUrl, repositoryTreeUrl, withBase } from "./site.js";

export const GUIDE_DIRECTORY = "docs/guide";
/** Pages outside the guide the site carries, by repository path. Everything else opens on GitHub. */
export const EXTRA_PAGES: Readonly<Record<string, string>> = { "docs/reference.md": "reference" };
const MEDIA_DIRECTORY = "docs/media/";
const DOCUMENTATION_HEADING = "## Documentation";
const GROUP_LINE = /^\*\*(.+)\*\*$/;
const INDEX_ENTRY_LINE = /^- \[([^\]]+)\]\((docs\/[A-Za-z0-9/_.-]+\.md)\):\s*(.*)$/;
const GUIDE_PAGE = /^docs\/guide\/([a-z0-9-]+)\.md$/;
const CONTINUATION_LINE = /^ {2}\S/;
const FENCE = /^\s*(```|~~~)/;
const INLINE_CODE = /(`+[^`]*?`+)/;
const MARKDOWN_LINK = /(\]\()([^)\s]+)((?:\s+"[^"]*")?\))/g;
/** The guide shows its GIFs as `<img src>`, the way the README does, to give them a width. */
const HTML_ATTRIBUTE = /(\b(?:src|href)=")([^"]+)(")/g;
const EXTERNAL_TARGET = /^(?:[a-z][a-z0-9+.-]*:|#|\/)/i;

export interface DocsIndexEntry {
  label: string;
  /** The page's path in the repository, as the README links it. */
  path: string;
  description: string;
  /** Set when the site carries the page: its route is `/docs/<slug>/`. */
  slug?: string;
}

export interface DocsGroup {
  label: string;
  pages: DocsIndexEntry[];
}

export class DocsIndexError extends Error {
  override name = "DocsIndexError";
}

/** The slug of a page the site carries, or undefined when the page stays on GitHub. */
export function sitePageSlug(path: string): string | undefined {
  return GUIDE_PAGE.exec(path)?.[1] ?? EXTRA_PAGES[path];
}

function documentationSection(readme: string): string[] {
  const lines = readme.split("\n");
  const start = lines.indexOf(DOCUMENTATION_HEADING);
  if (start < 0) {
    throw new DocsIndexError(
      `README.md has no "${DOCUMENTATION_HEADING}" section; restore it, the sidebar is built from it.`,
    );
  }
  const end = lines.findIndex((line, index) => index > start && line.startsWith("## "));
  return lines.slice(start + 1, end < 0 ? lines.length : end);
}

/** Plain text for frontmatter and card attributes: drops Markdown code marks and link syntax. */
export function plainText(markdown: string): string {
  return markdown
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/`/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function sentence(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** The README's Documentation index: its bold group lines and the pages under each, in order. */
export function readDocsIndex(readme: string): DocsGroup[] {
  const groups: DocsGroup[] = [];
  let entry: DocsIndexEntry | undefined;
  for (const line of documentationSection(readme)) {
    const group = GROUP_LINE.exec(line);
    if (group) {
      groups.push({ label: group[1] ?? "", pages: [] });
      entry = undefined;
      continue;
    }
    const match = INDEX_ENTRY_LINE.exec(line);
    if (match) {
      const current = groups.at(-1);
      if (!current) {
        throw new DocsIndexError(`"${line}" in README.md comes before any **group** line; put it under one.`);
      }
      const path = match[2] ?? "";
      entry = { label: match[1] ?? "", path, description: match[3] ?? "", slug: sitePageSlug(path) };
      current.pages.push(entry);
      continue;
    }
    if (entry && CONTINUATION_LINE.test(line)) {
      entry.description = `${entry.description} ${line.trim()}`;
      continue;
    }
    entry = undefined;
  }
  for (const group of groups) {
    for (const page of group.pages) page.description = sentence(plainText(page.description));
  }
  return groups.filter((group) => group.pages.length > 0);
}

/** A docs route without the base path, as Starlight's sidebar wants it. */
export function docsRoute(slug: string, anchor = ""): string {
  return `${DOCS_ROUTE}${slug}/${anchor}`;
}

/** Where an index entry points: its page on the site, or the file on GitHub. */
export function entryHref(entry: DocsIndexEntry): string {
  return entry.slug === undefined ? repositoryFileUrl(entry.path) : withBase(docsRoute(entry.slug));
}

/**
 * Where a link in the page at `source` (a repository path) points on the site: pages the site
 * carries and the GIFs stay on the site, anything else in the repository opens on GitHub, as the
 * README's links do.
 */
export function rewriteLink(target: string, source: string): string {
  if (EXTERNAL_TARGET.test(target)) return target;
  const [path = "", anchor] = target.split("#", 2);
  const suffix = anchor === undefined ? "" : `#${anchor}`;
  const resolved = posix.normalize(posix.join(posix.dirname(source), path));
  if (resolved.startsWith("..")) return target;
  if (resolved.startsWith(MEDIA_DIRECTORY)) return withBase(`${MEDIA_ROUTE}${resolved.slice(MEDIA_DIRECTORY.length)}`);
  const slug = sitePageSlug(resolved);
  if (slug !== undefined) return withBase(docsRoute(slug, suffix));
  if (path.endsWith("/")) return `${repositoryTreeUrl(resolved.replace(/\/$/, ""))}/${suffix}`;
  return `${repositoryFileUrl(resolved)}${suffix}`;
}

function rewriteLine(line: string, source: string): string {
  return line
    .split(INLINE_CODE)
    .map((part, index) =>
      index % 2 === 1
        ? part
        : part
            .replace(
              MARKDOWN_LINK,
              (_match, open: string, target: string, close: string) => `${open}${rewriteLink(target, source)}${close}`,
            )
            .replace(
              HTML_ATTRIBUTE,
              (_match, open: string, target: string, close: string) => `${open}${rewriteLink(target, source)}${close}`,
            ),
    )
    .join("");
}

export function rewriteLinks(markdown: string, source: string): string {
  let fence: string | undefined;
  return markdown
    .split("\n")
    .map((line) => {
      const marker = FENCE.exec(line)?.[1];
      if (marker && (fence === undefined || marker === fence)) {
        fence = fence === undefined ? marker : undefined;
        return line;
      }
      return fence === undefined ? rewriteLine(line, source) : line;
    })
    .join("\n");
}

export class GuidePageError extends Error {
  override name = "GuidePageError";
}

/** A page as a Starlight page: frontmatter from its heading and the README index, links for the site. */
export function toStarlightPage(markdown: string, entry: DocsIndexEntry): string {
  const [first = "", ...rest] = markdown.split("\n");
  if (!first.startsWith("# ")) {
    throw new GuidePageError(`${entry.path} must start with its "# Title" line.`);
  }
  const frontmatter = [
    "---",
    `title: ${JSON.stringify(plainText(first.slice(2)))}`,
    `description: ${JSON.stringify(entry.description)}`,
    `editUrl: ${JSON.stringify(repositoryEditUrl(entry.path))}`,
    "---",
  ];
  const body = rewriteLinks(rest.join("\n"), entry.path).replace(/^\n+/, "");
  return `${frontmatter.join("\n")}\n\n${body}`;
}

function attribute(value: string): string {
  return JSON.stringify(value);
}

/** The `/docs/` landing page: the README index as cards, in its groups. */
export function docsOverview(groups: readonly DocsGroup[]): string {
  const sections = groups.map((group) => {
    const cards = group.pages
      .map(
        (page) =>
          `  <LinkCard title=${attribute(page.label)} description=${attribute(page.description)} href=${attribute(entryHref(page))} />`,
      )
      .join("\n");
    return `## ${group.label}\n\n<CardGrid>\n${cards}\n</CardGrid>`;
  });
  return [
    "---",
    'title: "Documentation"',
    'description: "How to install preman, run requests from the terminal and the desktop app, and what it does exactly."',
    "editUrl: false",
    "---",
    "",
    'import { CardGrid, LinkCard } from "@astrojs/starlight/components";',
    "",
    ...sections.flatMap((section) => [section, ""]),
  ].join("\n");
}
