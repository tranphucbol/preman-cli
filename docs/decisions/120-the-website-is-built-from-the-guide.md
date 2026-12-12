# 120: The website is built from the guide

Status: Accepted

## Decision

preman has a docs website at <https://tranphucbol.github.io/preman-cli/>. It is an Astro and
Starlight site in `apps/website`, a private package that holds no copy of the docs and no colour of
its own.

- `scripts/sync.ts` runs before `astro dev` and `astro build`. Each `docs/guide/*.md` and
  `docs/reference.md` becomes a page: its `# ` heading is the title, its line in the README's
  `## Documentation` index is the description, and its edit link points at the file on GitHub. The
  index is also the sidebar and the `/docs/` overview, so a guide page missing from it fails the
  build. Links are rewritten as they are copied: a GIF to the site's `/media/`, a page the site
  carries to its route, any other repository path to GitHub on `main`. Everything sync writes is
  git-ignored.
- The decisions, `design-system.md`, `performance.md` and the migration archive stay on GitHub; the
  sidebar links to them there.
- The colours are the app's. A `site-tokens` binary in `preman-appearance` writes
  `apps/website/src/styles/tokens.css` from the Catppuccin themes, dark (Mocha) on `:root` and light
  under `[data-theme="light"]`, and `cargo xtask codegen --check` fails when it is stale. The code
  block themes are built from the same file's syntax tokens. `site.css` says which token each
  surface takes and never holds a hex. Fonts are the system's, as in the app.
- The site opens dark. A button in the header switches to light and remembers it; the reader's
  system setting does not choose, because the app opens dark too.
- The layout follows Raycast's `DESIGN.md` from the awesome-design-md collection: surfaces step up
  in tone instead of being drawn with hairlines, the landing page's display type is large and tight,
  and cards, code frames, buttons and keys carry a lit top edge and a faint ring instead of a drop
  shadow.
- `.github/workflows/website.yml` builds the site from a tag and deploys it to GitHub Pages when a
  release is published, skipping prereleases, or by hand with a tag. `ci.yml` builds it on every
  push, so a broken link fails there first.
- How to write a guide page is in `CONTRIBUTING.md`. `apps/website/test/docs.test.ts` holds the
  parts a test can check: every guide page is in the index once, opens with its title, keeps prose
  paragraphs under 120 words, and links only to files and images that exist.

## Rationale

The README had grown into the manual. Flows alone took fifty lines of it, the guide pages had no
place to be read except GitHub's file view, and nothing checked that a page was listed or that its
links still worked. A site gives the guide a sidebar, search and a landing page, but a second copy of
the text would drift from the first within a release. Generating the pages from `docs/` keeps one
source: a pull request that changes behaviour edits the guide page, and the site follows.

The site deploys from a release tag, not from `main`, so it describes the preman people can install.
A guide change merged after a release waits for the next one, or for a manual run.

Taking the tokens from `preman-appearance` is the same rule the app follows: a colour is a token and
never a hex. The site looks like the app in its screenshots and changes with it.

Three layouts from awesome-design-md were tried on the same pages, with screenshots of the home page
and a guide page each:

- Mintlify is the common docs look: hairlines between every region, pill buttons, ringed cards,
  uppercase group labels. It read as a generic docs template, and its lines are not how the app
  separates its own surfaces.
- OpenCode.ai sets everything in monospace, with square corners and a narrow left-aligned column. It suits a
  terminal tool, but preman is also a desktop app with rounded panels, and long guide pages in a
  monospace face are slower to read.
- Raycast uses a tone ladder with no hairlines, large display type and lit edges. It is the closest
  to the app in the GIFs beside it, a dark desktop app whose panels step up in tone, and it keeps
  the guide pages in a proportional face.

## Consequences

- Astro, Starlight and the links validator are a second toolchain in `bun.lock`. A Starlight
  upgrade can break the four components the site overrides (`Header`, `Hero`, `ThemeProvider`,
  `ThemeSelect`).
- `tokens.css` is a generated file that is committed, like the app's themes. It is regenerated with
  `cargo xtask codegen` and never edited by hand.
- The lit edges, gradients and the hero's glow are decoration the app does not have. They are mixed
  from ink and accent tokens so they hold in both themes, but a new theme pair can need them tuned.
- Turning Pages on is a repository setting, not code: Settings → Pages → Source is **GitHub
  Actions**, and the `github-pages` environment allows tags matching `v*`.
- The site has no Downloads page or changelog. Its download links go to GitHub Releases.
- The README is no longer the manual. It changes for a Highlight, the Quick start or the
  Documentation index, and behaviour is written in the guide.
