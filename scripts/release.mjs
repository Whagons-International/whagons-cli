#!/usr/bin/env node
// Packages prebuilt Rust `whagons` binaries into:
//   - GitHub release archives (tar.gz / zip) + SHA256SUMS.txt + install scripts
//   - npm packages: `whagons` (exposing both `whagons` and `whagons-mcp`) + 6 `whagons-cli-*` platform packages
//   - Homebrew formula: dist/homebrew/whagons.rb
//
// Usage:
//   node scripts/release.mjs 0.2.0 --from-dir prebuilt-flat
//   node scripts/release.mjs 0.2.0 --from-dir prebuilt-flat --publish
//   node scripts/release.mjs 0.2.0 --publish-only
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(new URL("..", import.meta.url).pathname);
const args = process.argv.slice(2);
const version = args.find((a) => !a.startsWith("-"));
const publish = args.includes("--publish");
const publishOnly = args.includes("--publish-only");
const dryRun = args.includes("--dry-run");
const fromDirIdx = args.indexOf("--from-dir");
const fromDir = fromDirIdx >= 0 ? resolve(args[fromDirIdx + 1] || "") : null;

if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error("usage: node scripts/release.mjs <semver> [--from-dir <dir>] [--publish] [--publish-only] [--dry-run]");
  process.exit(2);
}

const TARGETS = [
  { key: "linux-x64", osName: "linux", archName: "x86_64", npmOs: "linux", npmCpu: "x64", npmName: "whagons-cli-linux-x64", ext: "tar.gz", exe: "whagons" },
  { key: "linux-arm64", osName: "linux", archName: "arm64", npmOs: "linux", npmCpu: "arm64", npmName: "whagons-cli-linux-arm64", ext: "tar.gz", exe: "whagons" },
  { key: "darwin-x64", osName: "darwin", archName: "x86_64", npmOs: "darwin", npmCpu: "x64", npmName: "whagons-cli-darwin-x64", ext: "tar.gz", exe: "whagons" },
  { key: "darwin-arm64", osName: "darwin", archName: "arm64", npmOs: "darwin", npmCpu: "arm64", npmName: "whagons-cli-darwin-arm64", ext: "tar.gz", exe: "whagons" },
  { key: "windows-x64", osName: "windows", archName: "x86_64", npmOs: "win32", npmCpu: "x64", npmName: "whagons-cli-windows-x64", ext: "zip", exe: "whagons.exe" },
  { key: "windows-arm64", osName: "windows", archName: "arm64", npmOs: "win32", npmCpu: "arm64", npmName: "whagons-cli-windows-arm64", ext: "zip", exe: "whagons.exe" },
];

const dist = join(root, "dist");
const run = (cmd, argv, opts = {}) => execFileSync(cmd, argv, { stdio: "inherit", cwd: root, ...opts });
const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

const common = {
  version,
  license: "MIT",
  author: "Whagons",
  homepage: "https://docs.staging.whagons.com/docs/cli",
  repository: { type: "git", url: "git+https://github.com/Whagons-International/whagons-cli.git" },
  bugs: { url: "https://github.com/Whagons-International/whagons-cli/issues" },
};

if (!publishOnly) {
  if (!fromDir) {
    console.error("error: --from-dir <prebuilt-dir> is required (directory with linux-x64/whagons, darwin-arm64/whagons, ...)");
    process.exit(2);
  }
  rmSync(dist, { recursive: true, force: true });
  mkdirSync(join(dist, "archives"), { recursive: true });
  mkdirSync(join(dist, "homebrew"), { recursive: true });

  const checksums = [];
  const archiveHashes = {};

  for (const t of TARGETS) {
    const srcBin = join(fromDir, t.key, t.exe);
    if (!existsSync(srcBin)) {
      console.error(`missing prebuilt binary: ${srcBin}`);
      process.exit(1);
    }

    const pkgDir = join(dist, "npm", t.npmName);
    const binDir = join(pkgDir, "bin");
    mkdirSync(binDir, { recursive: true });
    const dstBin = join(binDir, t.exe);
    cpSync(srcBin, dstBin);
    chmodSync(dstBin, 0o755);
    cpSync(join(root, "LICENSE"), join(pkgDir, "LICENSE"));
    writeFileSync(
      join(pkgDir, "package.json"),
      JSON.stringify(
        {
          name: t.npmName,
          description: `The whagons Rust CLI & MCP binary for ${t.npmOs} ${t.npmCpu}. Install "whagons" instead.`,
          ...common,
          os: [t.npmOs],
          cpu: [t.npmCpu],
          files: ["bin", "LICENSE"],
          preferUnplugged: true,
        },
        null,
        2,
      ) + "\n",
    );
    writeFileSync(
      join(pkgDir, "README.md"),
      `# ${t.npmName}\n\nPlatform binary for the [whagons](https://www.npmjs.com/package/whagons) CLI & MCP server. Install \`whagons\` instead.\n`,
    );

    // GitHub release archive (both canonical `whagons-<os>-<arch>` name and checksums)
    const assetName = `whagons-${t.osName}-${t.archName}.${t.ext}`;
    const stageDir = join(dist, "stage", t.key);
    mkdirSync(stageDir, { recursive: true });
    cpSync(dstBin, join(stageDir, t.exe));
    cpSync(join(root, "README.md"), join(stageDir, "README.md"));
    cpSync(join(root, "LICENSE"), join(stageDir, "LICENSE"));
    const archivePath = join(dist, "archives", assetName);
    if (t.ext === "zip") {
      run("zip", ["-q", "-j", archivePath, join(stageDir, t.exe), join(stageDir, "README.md"), join(stageDir, "LICENSE")]);
    } else {
      run("tar", ["-czf", archivePath, "-C", stageDir, t.exe, "README.md", "LICENSE"]);
    }
    const digest = sha256(archivePath);
    archiveHashes[t.key] = { assetName, digest };
    checksums.push(`${digest}  ${assetName}`);
  }

  cpSync(join(root, "install", "install.sh"), join(dist, "archives", "install.sh"));
  cpSync(join(root, "install", "install.ps1"), join(dist, "archives", "install.ps1"));
  writeFileSync(join(dist, "archives", "SHA256SUMS.txt"), checksums.join("\n") + "\n");
  writeFileSync(join(dist, "archives", "checksums.txt"), checksums.join("\n") + "\n");
  rmSync(join(dist, "stage"), { recursive: true, force: true });

  // Main npm package: exposes both `whagons` and `whagons-mcp`
  const mainDir = join(dist, "npm", "whagons");
  cpSync(join(root, "npm", "whagons"), mainDir, { recursive: true });
  chmodSync(join(mainDir, "bin", "whagons.js"), 0o755);
  cpSync(join(root, "README.md"), join(mainDir, "README.md"));
  cpSync(join(root, "LICENSE"), join(mainDir, "LICENSE"));
  writeFileSync(
    join(mainDir, "package.json"),
    JSON.stringify(
      {
        name: "whagons",
        mcpName: "io.github.Whagons-International/whagons",
        description: "Unified Whagons Rust CLI and MCP server: tasks, workspaces, app functions, customer verticals, and engineering skills.",
        ...common,
        keywords: ["whagons", "cli", "mcp", "tasks", "operations", "agents", "verticals"],
        bin: {
          whagons: "bin/whagons.js",
          "whagons-mcp": "bin/whagons.js",
        },
        files: ["bin", "README.md", "LICENSE"],
        engines: { node: ">=16" },
        optionalDependencies: Object.fromEntries(TARGETS.map((t) => [t.npmName, version])),
      },
      null,
      2,
    ) + "\n",
  );

  // Homebrew formula
  const baseUrl = `https://github.com/Whagons-International/whagons-cli/releases/download/v${version}`;
  const formula = `class Whagons < Formula
  desc "Unified Whagons CLI and MCP server for people and AI agents"
  homepage "https://docs.staging.whagons.com/docs/cli"
  version "${version}"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "${baseUrl}/${archiveHashes["darwin-arm64"].assetName}"
      sha256 "${archiveHashes["darwin-arm64"].digest}"
    else
      url "${baseUrl}/${archiveHashes["darwin-x64"].assetName}"
      sha256 "${archiveHashes["darwin-x64"].digest}"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "${baseUrl}/${archiveHashes["linux-arm64"].assetName}"
      sha256 "${archiveHashes["linux-arm64"].digest}"
    else
      url "${baseUrl}/${archiveHashes["linux-x64"].assetName}"
      sha256 "${archiveHashes["linux-x64"].digest}"
    end
  end

  def install
    bin.install "whagons"
    bin.install_symlink "whagons" => "whagons-mcp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/whagons --version")
  end
end
`;
  writeFileSync(join(dist, "homebrew", "whagons.rb"), formula);

  console.log(`\nPackaged whagons ${version} into ${dist}`);
  for (const line of checksums) console.log("  " + line);
}

if (publish || publishOnly) {
  const tag = version.includes("-") ? "next" : "latest";
  const flags = ["publish", "--access", "public", "--tag", tag];
  if (dryRun) flags.push("--dry-run");
  for (const t of TARGETS) {
    run("npm", flags, { cwd: join(dist, "npm", t.npmName) });
  }
  if (!dryRun) {
    const registry = (process.env.npm_config_registry || "https://registry.npmjs.org").replace(/\/$/, "");
    const deadline = Date.now() + 15 * 60 * 1000;
    let pending = TARGETS.map((t) => t.npmName);
    while (pending.length > 0) {
      const served = await Promise.all(
        pending.map((name) => fetch(`${registry}/${name}/${version}`).then((r) => r.ok, () => false)),
      );
      pending = pending.filter((_, i) => !served[i]);
      if (pending.length === 0) break;
      if (Date.now() > deadline) {
        console.error(`still not served after 15 minutes: ${pending.join(", ")}`);
        process.exit(1);
      }
      console.log(`waiting for npm registry to serve ${pending.join(", ")}`);
      await new Promise((r) => setTimeout(r, 15000));
    }
  }
  run("npm", flags, { cwd: join(dist, "npm", "whagons") });
  console.log(`\nPublished whagons@${version} (${tag})`);
}
