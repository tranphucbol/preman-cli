// Lays out the npm package of the Rust CLI (record 083): one unscoped `preman`, as every release
// up to 0.9.0 was, holding all five binaries and a launcher that runs the one for this machine.
//   node npm/pack.mjs <version> <binaries-dir> <out-dir>
// <binaries-dir> holds one directory per Rust target with the binary in it, as the release
// workflow downloads them: <binaries-dir>/aarch64-apple-darwin/preman, .../preman.exe on Windows.
// Writes <out-dir>/preman/ and prints its path, the one package to publish.
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..");
const EXECUTABLE = 0o755;

// Rust target -> Node's `process.platform`/`process.arch`, which name the directory the launcher
// looks in. The Linux builds are static musl, so the same binary runs on glibc and musl
// distributions.
const TARGETS = [
  { target: "aarch64-apple-darwin", os: "darwin", cpu: "arm64" },
  { target: "x86_64-apple-darwin", os: "darwin", cpu: "x64" },
  { target: "aarch64-unknown-linux-musl", os: "linux", cpu: "arm64" },
  { target: "x86_64-unknown-linux-musl", os: "linux", cpu: "x64" },
  { target: "x86_64-pc-windows-msvc", os: "win32", cpu: "x64" },
];

// What the published `preman` 0.x manifest says about itself, kept so the package page does not
// change owner, licence or links. The version is not here because the tag is the only version.
const CLI_MANIFEST = join(ROOT, "npm", "manifest.json");
const INHERITED = ["name", "description", "license", "repository", "homepage"];

// The `google/**` import root (`bundled_proto_root`). The binary looks for it in `vendor/` beside
// itself; nothing in the recorded cases imports from it, so a package without it would pass them
// and fail on the first `google/api` import a user has.
const VENDOR = join(ROOT, "crates", "preman-workspace", "vendor");

const SEMVER = /^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$/;

function usage(message) {
  process.stderr.write(`error: ${message}\n  usage: node npm/pack.mjs <version> <binaries-dir> <out-dir>\n`);
  process.exit(1);
}

const [version, binaries, out] = process.argv.slice(2);
if (!version || !binaries || !out) usage("expected three arguments");
if (!SEMVER.test(version)) usage(`'${version}' is not a semver version`);

const cli = JSON.parse(readFileSync(CLI_MANIFEST, "utf8"));
const outDir = resolve(out);
rmSync(outDir, { recursive: true, force: true });

const pkg = join(outDir, "preman");
const platforms = [];
for (const { target, os, cpu } of TARGETS) {
  const exe = os === "win32" ? "preman.exe" : "preman";
  const source = join(resolve(binaries), target, exe);
  if (!existsSync(source)) usage(`no ${target} binary at ${source}`);
  const dir = join(pkg, "bin", `${os}-${cpu}`);
  mkdirSync(dir, { recursive: true });
  copyFileSync(source, join(dir, exe));
  chmodSync(join(dir, exe), EXECUTABLE);
  cpSync(VENDOR, join(dir, "vendor"), { recursive: true });
  platforms.push(`${os}-${cpu}`);
}

copyFileSync(join(HERE, "launcher.cjs"), join(pkg, "bin", "preman.js"));
chmodSync(join(pkg, "bin", "preman.js"), EXECUTABLE);
copyFileSync(join(ROOT, "README.md"), join(pkg, "README.md"));
copyFileSync(join(ROOT, "LICENSE"), join(pkg, "LICENSE"));
copyFileSync(join(ROOT, "NOTICE"), join(pkg, "NOTICE"));
writeFileSync(
  join(pkg, "package.json"),
  `${JSON.stringify(
    {
      ...Object.fromEntries(INHERITED.map((key) => [key, cli[key]])),
      version,
      type: "commonjs",
      bin: { preman: "bin/preman.js" },
      files: ["bin"],
      engines: { node: ">=18" },
    },
    null,
    2,
  )}\n`,
);

process.stdout.write(`${pkg}\n`);
