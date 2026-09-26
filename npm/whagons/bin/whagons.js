#!/usr/bin/env node
// Launcher for the whagons CLI. npm installs exactly one platform package
// (an optional dependency with os/cpu constraints); this script finds its
// native binary and runs it with the same arguments, stdio and exit code.
"use strict";

const { spawnSync } = require("child_process");
const fs = require("fs");

const PLATFORMS = {
  "linux x64": "whagons-cli-linux-x64",
  "linux arm64": "whagons-cli-linux-arm64",
  "darwin x64": "whagons-cli-darwin-x64",
  "darwin arm64": "whagons-cli-darwin-arm64",
  "win32 x64": "whagons-cli-windows-x64",
  "win32 arm64": "whagons-cli-windows-arm64",
};

function binaryPath() {
  if (process.env.WHAGONS_BINARY) return process.env.WHAGONS_BINARY;
  const key = `${process.platform} ${process.arch}`;
  const pkg = PLATFORMS[key];
  if (!pkg) {
    console.error(`whagons: no prebuilt binary for ${key}. Supported: ${Object.keys(PLATFORMS).join(", ")}.`);
    process.exit(1);
  }
  const exe = process.platform === "win32" ? "whagons.exe" : "whagons";
  try {
    return require.resolve(`${pkg}/bin/${exe}`);
  } catch {
    console.error(
      `whagons: the platform package ${pkg} is not installed.\n` +
        `Reinstall with optional dependencies and fresh registry data: npm install -g whagons --include=optional --prefer-online\n` +
        `Or install the standalone binary: curl -fsSL https://docs.staging.whagons.com/install.sh | sh`,
    );
    process.exit(1);
  }
}

const binary = binaryPath();
if (process.platform !== "win32") {
  try {
    fs.accessSync(binary, fs.constants.X_OK);
  } catch {
    try {
      fs.chmodSync(binary, 0o755);
    } catch {
      // Fall through; spawnSync reports the real error.
    }
  }
}

const result = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  console.error(`whagons: ${result.error.message}`);
  process.exit(1);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
}
process.exit(result.status === null ? 1 : result.status);
