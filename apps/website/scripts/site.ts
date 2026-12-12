export const SITE_TITLE = "preman";
export const SITE_TAGLINE = "Run your Postman workspace from the terminal, CI and a desktop app";
export const SITE_DESCRIPTION =
  "A CLI and a desktop app that run the HTTP and unary gRPC requests of a Postman workspace saved as files, with no account and no cloud.";

export const REPOSITORY_SLUG = "tranphucbol/preman-cli";
export const REPOSITORY_URL = `https://github.com/${REPOSITORY_SLUG}`;
export const REPOSITORY_BRANCH = "main";
export const RELEASES_URL = `${REPOSITORY_URL}/releases`;
export const ISSUES_URL = `${REPOSITORY_URL}/issues/new`;

/**
 * GitHub Pages serves a project site under the repository's name, so every page lives below
 * `BASE_PATH` (record 118). Astro prefixes it on its own routes and Starlight on the sidebar; links
 * the sync writes into Markdown carry it themselves, through `withBase`.
 */
export const SITE_ORIGIN = "https://tranphucbol.github.io";
export const BASE_PATH = "/preman-cli/";

/** Routes below `BASE_PATH`, without it. */
export const DOCS_ROUTE = "/docs/";
export const MEDIA_ROUTE = "/media/";

export interface MediaSize {
  width: number;
  height: number;
}

/** A route as the browser asks for it: `/docs/` becomes `/preman-cli/docs/`. */
export function withBase(route: string): string {
  return `${BASE_PATH.replace(/\/$/, "")}${route}`;
}

/** A path in the repository as GitHub shows it on the default branch. */
export function repositoryFileUrl(path: string): string {
  return `${REPOSITORY_URL}/blob/${REPOSITORY_BRANCH}/${path}`;
}

export function repositoryTreeUrl(path: string): string {
  return `${REPOSITORY_URL}/tree/${REPOSITORY_BRANCH}/${path}`;
}

export function repositoryEditUrl(path: string): string {
  return `${REPOSITORY_URL}/edit/${REPOSITORY_BRANCH}/${path}`;
}
