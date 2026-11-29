#!/usr/bin/env node
// The `preman` npm package: all five binaries under bin/<platform>-<arch>/ and this launcher, which
// runs the one for this machine and hands it the terminal (record 083). CommonJS and Node's
// built-ins only, so it runs on any Node npm runs on.
"use strict";
const { accessSync, chmodSync, constants, existsSync, readdirSync, statSync } = require("node:fs");
const { join } = require("node:path");
const { spawnSync } = require("node:child_process");

// A binary somewhere else, for a build from source or a platform the package has no build for;
// the same escape hatch esbuild offers as ESBUILD_BINARY_PATH.
const BINARY_PATH_ENV = "PREMAN_BINARY_PATH";
const USAGE_EXIT = 1;
const EXECUTABLE = 0o755;

function fail(lines) {
  process.stderr.write(lines.map((line) => `${line}\n`).join(""));
  process.exit(USAGE_EXIT);
}

// npm keeps the executable bit of packed files, but a tarball repacked by another tool may not;
// restore it rather than fail with EACCES, when the install is ours to write.
function ensureExecutable(path) {
  if (process.platform === "win32") return;
  try {
    accessSync(path, constants.X_OK);
  } catch {
    try {
      chmodSync(path, EXECUTABLE);
    } catch {
      // Not ours to change: spawning reports the real error.
    }
  }
}

function binaryPath() {
  const override = process.env[BINARY_PATH_ENV];
  if (override) return override;
  const key = `${process.platform}-${process.arch}`;
  const exe = join(__dirname, key, process.platform === "win32" ? "preman.exe" : "preman");
  if (!existsSync(exe)) {
    const supported = readdirSync(__dirname).filter((name) => statSync(join(__dirname, name)).isDirectory());
    fail([
      `error: preman has no build for ${key}`,
      `  supported: ${supported.join(", ")}`,
      `  or build it from source and set ${BINARY_PATH_ENV} to the binary`,
    ]);
  }
  ensureExecutable(exe);
  return exe;
}

const result = spawnSync(binaryPath(), process.argv.slice(2), { stdio: "inherit" });
if (result.error) fail([`error: could not start preman: ${result.error.message}`]);
// Die of the same signal, so a shell sees Ctrl-C as Ctrl-C and not as an exit code.
if (result.signal) process.kill(process.pid, result.signal);
process.exit(result.status ?? USAGE_EXIT);
