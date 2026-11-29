#!/usr/bin/env node
// The `preman` npm package after the cutover: a launcher and nothing else (ADR-005). npm installs
// the one optional dependency whose `os` and `cpu` match this machine; this finds its binary and
// hands it the terminal. CommonJS and Node's built-ins only, so it runs on any Node npm runs on.
"use strict";
const { spawnSync } = require("node:child_process");

// The platforms are this package's optional dependencies, which pack.mjs writes; reading them
// here keeps one list.
const PACKAGE_PREFIX = "@preman/cli-";
const PACKAGES = require("../package.json").optionalDependencies;
// A binary somewhere else, for a build from source or a package manager that skips optional
// dependencies; the same escape hatch esbuild offers as ESBUILD_BINARY_PATH.
const BINARY_PATH_ENV = "PREMAN_BINARY_PATH";
const USAGE_EXIT = 1;

function fail(lines) {
  process.stderr.write(lines.map((line) => `${line}\n`).join(""));
  process.exit(USAGE_EXIT);
}

function binaryPath() {
  const override = process.env[BINARY_PATH_ENV];
  if (override) return override;
  const key = `${process.platform}-${process.arch}`;
  const name = `${PACKAGE_PREFIX}${key}`;
  if (!(name in PACKAGES)) {
    fail([
      `error: preman has no build for ${key}`,
      `  supported: ${Object.keys(PACKAGES)
        .map((pkg) => pkg.slice(PACKAGE_PREFIX.length))
        .join(", ")}`,
      `  or build it from source and set ${BINARY_PATH_ENV} to the binary`,
    ]);
  }
  const exe = process.platform === "win32" ? "bin/preman.exe" : "bin/preman";
  try {
    return require.resolve(`${name}/${exe}`);
  } catch {
    return fail([
      `error: the package ${name} that holds preman's binary for ${key} is not installed`,
      "  npm skips it when optional dependencies are turned off (--omit=optional, --no-optional)",
      "  or when node_modules was copied from another platform",
      "  reinstall with optional dependencies: npm i -g preman",
    ]);
  }
}

const result = spawnSync(binaryPath(), process.argv.slice(2), { stdio: "inherit" });
if (result.error) fail([`error: could not start preman: ${result.error.message}`]);
// Die of the same signal, so a shell sees Ctrl-C as Ctrl-C and not as an exit code.
if (result.signal) process.kill(process.pid, result.signal);
process.exit(result.status ?? USAGE_EXIT);
