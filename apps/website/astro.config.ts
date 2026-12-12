import { readFileSync } from "node:fs";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import starlightLinksValidator from "starlight-links-validator";
import { docsRoute, readDocsIndex } from "./scripts/guide.js";
import {
  BASE_PATH,
  DOCS_ROUTE,
  MEDIA_ROUTE,
  REPOSITORY_URL,
  repositoryFileUrl,
  SITE_DESCRIPTION,
  SITE_ORIGIN,
  SITE_TITLE,
} from "./scripts/site.js";
import { codeThemes } from "./scripts/tokens.js";

const README = new URL("../../README.md", import.meta.url);
const TOKENS = new URL("./src/styles/tokens.css", import.meta.url);
const docsGroups = readDocsIndex(readFileSync(README, "utf8"));

export default defineConfig({
  site: SITE_ORIGIN,
  base: BASE_PATH,
  trailingSlash: "always",
  integrations: [
    starlight({
      title: SITE_TITLE,
      description: SITE_DESCRIPTION,
      logo: { src: "./src/generated/logo.png", alt: SITE_TITLE },
      favicon: "/icons/icon-32.png",
      head: [{ tag: "link", attrs: { rel: "apple-touch-icon", href: `${BASE_PATH}icons/icon-256.png` } }],
      social: [{ icon: "github", label: "GitHub", href: REPOSITORY_URL }],
      customCss: ["./src/styles/tokens.css", "./src/styles/site.css"],
      expressiveCode: {
        themes: codeThemes(readFileSync(TOKENS, "utf8")),
        useStarlightDarkModeSwitch: true,
        styleOverrides: {
          borderRadius: "var(--site-radius-code)",
          borderColor: "transparent",
          codeFontFamily: "var(--site-font-mono)",
          codeBackground: "var(--color-panel)",
          frames: { shadowColor: "transparent" },
        },
      },
      components: {
        Header: "./src/components/Header.astro",
        Hero: "./src/components/Hero.astro",
        ThemeProvider: "./src/components/ThemeProvider.astro",
        ThemeSelect: "./src/components/ThemeSelect.astro",
      },
      sidebar: [
        { label: "Overview", link: DOCS_ROUTE },
        ...docsGroups.map((group) => ({
          label: group.label,
          items: group.pages.map((page) =>
            page.slug === undefined
              ? { label: page.label, link: repositoryFileUrl(page.path) }
              : { label: page.label, link: docsRoute(page.slug) },
          ),
        })),
      ],
      plugins: [starlightLinksValidator({ exclude: [`${MEDIA_ROUTE}**`, `${BASE_PATH}media/**`] })],
    }),
  ],
});
