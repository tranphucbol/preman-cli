// Writes everything the site reads from the rest of the repository, before `astro dev` and
// `astro build` (record 120). Every output is git-ignored; the colour tokens are not written here
// but by `cargo xtask codegen`, from the app's themes.
//   bun run --cwd apps/website sync
import { copyFile, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { docsOverview, GUIDE_DIRECTORY, readDocsIndex, toStarlightPage } from "./guide.js";
import { gifSize } from "./media.js";
import { DOCS_ROUTE, type MediaSize, withBase } from "./site.js";

const WEBSITE = join(dirname(fileURLToPath(import.meta.url)), "..");
const REPOSITORY = join(WEBSITE, "..", "..");
const CONTENT = join(WEBSITE, "src", "content", "docs");
const DOCS_OUTPUT = join(CONTENT, "docs");
const GENERATED = join(WEBSITE, "src", "generated");
const PUBLIC_MEDIA = join(WEBSITE, "public", "media");
const PUBLIC_ICONS = join(WEBSITE, "public", "icons");
const MEDIA_SOURCE = join(REPOSITORY, "docs", "media");
const ICON_SOURCE = join(REPOSITORY, "apps", "desktop", "icons");
/** The app's own icon sizes: the favicon, the Apple touch icon and the header logo at 2x. */
const ICONS = { "icon-32.png": "32x32.png", "icon-256.png": "128x128@2x.png" } as const;

/** Starlight warns at build time without a `404` entry in the docs collection. */
const NOT_FOUND_PAGE = `---
title: "Page not found"
template: splash
editUrl: false
pagefind: false
---

That page is not here. Try the search above or the [documentation](${withBase(DOCS_ROUTE)}).
`;

class SyncError extends Error {
  override name = "SyncError";
}

async function syncPages(): Promise<number> {
  const readme = await readFile(join(REPOSITORY, "README.md"), "utf8");
  const groups = readDocsIndex(readme);
  const carried = groups.flatMap((group) => group.pages).filter((page) => page.slug !== undefined);
  const indexed = new Set(carried.map((page) => page.slug));
  const guide = (await readdir(join(REPOSITORY, GUIDE_DIRECTORY))).filter((file) => file.endsWith(".md"));
  const missing = guide.map((file) => file.slice(0, -".md".length)).filter((slug) => !indexed.has(slug));
  if (missing.length > 0) {
    throw new SyncError(`List ${missing.join(", ")} in README.md's Documentation index; the sidebar is built from it.`);
  }
  await mkdir(DOCS_OUTPUT, { recursive: true });
  for (const page of carried) {
    const markdown = await readFile(join(REPOSITORY, page.path), "utf8");
    await writeFile(join(DOCS_OUTPUT, `${page.slug}.md`), toStarlightPage(markdown, page));
  }
  await writeFile(join(DOCS_OUTPUT, "index.mdx"), docsOverview(groups));
  await writeFile(join(CONTENT, "404.md"), NOT_FOUND_PAGE);
  return carried.length;
}

/** Copies the GIFs and records their sizes, so a page reserves the right box before one loads. */
async function syncMedia(): Promise<number> {
  await mkdir(PUBLIC_MEDIA, { recursive: true });
  const gifs = (await readdir(MEDIA_SOURCE)).filter((file) => file.endsWith(".gif")).sort();
  const sizes: Record<string, MediaSize> = {};
  for (const file of gifs) {
    await copyFile(join(MEDIA_SOURCE, file), join(PUBLIC_MEDIA, file));
    sizes[file] = gifSize(await readFile(join(MEDIA_SOURCE, file)));
  }
  await writeFile(join(GENERATED, "media.json"), `${JSON.stringify(sizes, null, 2)}\n`);
  return gifs.length;
}

async function syncIcons(): Promise<void> {
  await mkdir(PUBLIC_ICONS, { recursive: true });
  await Promise.all(
    Object.entries(ICONS).map(([target, source]) => copyFile(join(ICON_SOURCE, source), join(PUBLIC_ICONS, target))),
  );
  await copyFile(join(ICON_SOURCE, ICONS["icon-256.png"]), join(GENERATED, "logo.png"));
}

async function main(): Promise<void> {
  await Promise.all(
    [CONTENT, GENERATED, PUBLIC_MEDIA, PUBLIC_ICONS].map((path) => rm(path, { recursive: true, force: true })),
  );
  await mkdir(GENERATED, { recursive: true });
  const [pages, gifs] = await Promise.all([syncPages(), syncMedia(), syncIcons()]);
  console.log(`website: ${pages} pages, ${gifs} GIFs`);
}

await main();
