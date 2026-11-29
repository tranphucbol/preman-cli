// Lays out the npm packages of the Rust CLI (ADR-005, ADR-027): one package per platform holding
// its binary, and `preman`, the launcher that depends on all of them optionally. Publish the
// platform packages first: `preman` names them at this exact version.
//   node npm/pack.mjs <version> <binaries-dir> <out-dir>
// <binaries-dir> holds one directory per Rust target with the binary in it, as the release
// workflow downloads them: <binaries-dir>/aarch64-apple-darwin/preman, .../preman.exe on Windows.
// Writes <out-dir>/<platform>/ for each target and <out-dir>/preman/, and prints their paths in
// publish order.
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..");
const SCOPE = "@preman";
const EXECUTABLE = 0o755;

// Rust target -> npm `os`/`cpu`. The Linux builds are static musl, so they need no `libc` field:
// the same binary runs on glibc and musl distributions.
const TARGETS = [
  { target: "aarch64-apple-darwin", os: "darwin", cpu: "arm64" },
  { target: "x86_64-apple-darwin", os: "darwin", cpu: "x64" },
  { target: "aarch64-unknown-linux-musl", os: "linux", cpu: "arm64" },
  { target: "x86_64-unknown-linux-musl", os: "linux", cpu: "x64" },
  { target: "x86_64-pc-windows-msvc", os: "win32", cpu: "x64" },
];

// What the published `preman` 0.x manifest says about itself, kept so the package page does not
// change owner, licence or links at the cutover. Copied from `packages/cli/package.json`, which E4
// retired; the version is not here because the tag is the only version (ADR 030).
const CLI_MANIFEST = join(ROOT, "npm", "manifest.json");
const INHERITED = ["description", "license", "repository", "homepage"];

// The `google/**` import root (`bundledProtoRoot`). The binary looks for it in `vendor/` beside
// itself, as the TypeScript bundle does; nothing in the recorded cases imports from it, so a
// package without it would pass them and fail on the first `google/api` import a user has.
const VENDOR = join(ROOT, "crates", "preman-workspace", "vendor");

const SEMVER = /^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$/;

function usage(message) {
  process.stderr.write(`error: ${message}\n  usage: node npm/pack.mjs <version> <binaries-dir> <out-dir>\n`);
  process.exit(1);
}

function writeJson(path, value) {
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`);
}

const [version, binaries, out] = process.argv.slice(2);
if (!version || !binaries || !out) usage("expected three arguments");
if (!SEMVER.test(version)) usage(`'${version}' is not a semver version`);

const cli = JSON.parse(readFileSync(CLI_MANIFEST, "utf8"));
const common = Object.fromEntries(INHERITED.map((key) => [key, cli[key]]));
const outDir = resolve(out);
rmSync(outDir, { recursive: true, force: true });

const written = [];
for (const { target, os, cpu } of TARGETS) {
  const exe = os === "win32" ? "preman.exe" : "preman";
  const source = join(resolve(binaries), target, exe);
  if (!existsSync(source)) usage(`no ${target} binary at ${source}`);
  const dir = join(outDir, `${os}-${cpu}`);
  mkdirSync(join(dir, "bin"), { recursive: true });
  copyFileSync(source, join(dir, "bin", exe));
  chmodSync(join(dir, "bin", exe), EXECUTABLE);
  cpSync(VENDOR, join(dir, "bin", "vendor"), { recursive: true });
  copyFileSync(join(ROOT, "LICENSE"), join(dir, "LICENSE"));
  writeJson(join(dir, "package.json"), {
    name: `${SCOPE}/cli-${os}-${cpu}`,
    version,
    ...common,
    description: `The ${os} ${cpu} binary of preman. Install preman instead.`,
    os: [os],
    cpu: [cpu],
    files: ["bin"],
    preferUnplugged: true,
  });
  written.push(dir);
}

const launcher = join(outDir, "preman");
mkdirSync(join(launcher, "bin"), { recursive: true });
copyFileSync(join(HERE, "launcher.cjs"), join(launcher, "bin", "preman.js"));
chmodSync(join(launcher, "bin", "preman.js"), EXECUTABLE);
copyFileSync(join(ROOT, "README.md"), join(launcher, "README.md"));
copyFileSync(join(ROOT, "LICENSE"), join(launcher, "LICENSE"));
writeJson(join(launcher, "package.json"), {
  name: cli.name,
  version,
  ...common,
  type: "commonjs",
  bin: { preman: "bin/preman.js" },
  files: ["bin"],
  engines: { node: ">=18" },
  optionalDependencies: Object.fromEntries(TARGETS.map(({ os, cpu }) => [`${SCOPE}/cli-${os}-${cpu}`, version])),
});
written.push(launcher);

process.stdout.write(`${written.join("\n")}\n`);
