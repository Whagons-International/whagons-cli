#!/usr/bin/env node
// Builds a release: native binaries for every platform, the npm packages
// (whagons + whagons-cli-<platform>), GitHub archives and checksums.
//
//   node scripts/release.mjs 0.1.0            # build into dist/
//   node scripts/release.mjs 0.1.0 --publish  # also npm publish (platform packages first)
//
// Publishing needs `npm whoami` to succeed (a local login or NODE_AUTH_TOKEN).
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync, chmodSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(new URL("..", import.meta.url).pathname);
const version = process.argv[2];
const publish = process.argv.includes("--publish");
const dryRun = process.argv.includes("--dry-run");
if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error("usage: node scripts/release.mjs <semver> [--publish] [--dry-run]");
  process.exit(2);
}

// npmName: npm's spam filter refuses "whagons-cli-win32-*", so Windows
// packages use "windows" in the name (their os field is still win32).
const TARGETS = [
  { goos: "linux", goarch: "amd64", npmOs: "linux", npmCpu: "x64", npmName: "whagons-cli-linux-x64" },
  { goos: "linux", goarch: "arm64", npmOs: "linux", npmCpu: "arm64", npmName: "whagons-cli-linux-arm64" },
  { goos: "darwin", goarch: "amd64", npmOs: "darwin", npmCpu: "x64", npmName: "whagons-cli-darwin-x64" },
  { goos: "darwin", goarch: "arm64", npmOs: "darwin", npmCpu: "arm64", npmName: "whagons-cli-darwin-arm64" },
  { goos: "windows", goarch: "amd64", npmOs: "win32", npmCpu: "x64", npmName: "whagons-cli-windows-x64" },
  { goos: "windows", goarch: "arm64", npmOs: "win32", npmCpu: "arm64", npmName: "whagons-cli-windows-arm64" },
];

const dist = join(root, "dist");
rmSync(dist, { recursive: true, force: true });
mkdirSync(join(dist, "archives"), { recursive: true });

const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: "inherit", cwd: root, ...opts });
let commit = "unknown";
try {
  commit = execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, stdio: ["ignore", "pipe", "ignore"] }).toString().trim();
} catch {
  // No commits yet (first build) or not a git checkout.
}
const date = new Date().toISOString().replace(/\.\d+Z$/, "Z");
const pkgPath = "github.com/Whagons-International/whagons-cli/internal/buildinfo";
const ldflags = `-s -w -X ${pkgPath}.Version=${version} -X ${pkgPath}.Commit=${commit} -X ${pkgPath}.Date=${date}`;

const common = {
  version,
  license: "MIT",
  author: "Whagons",
  homepage: "https://docs.staging.whagons.com/docs/cli",
  repository: { type: "git", url: "git+https://github.com/Whagons-International/whagons-cli.git" },
  bugs: { url: "https://github.com/Whagons-International/whagons-cli/issues" },
};

const checksums = [];
const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

for (const t of TARGETS) {
  const exe = t.goos === "windows" ? "whagons.exe" : "whagons";
  const npmName = t.npmName;
  const pkgDir = join(dist, "npm", npmName);
  const binDir = join(pkgDir, "bin");
  mkdirSync(binDir, { recursive: true });
  const out = join(binDir, exe);
  console.log(`building ${t.goos}/${t.goarch}`);
  run("go", ["build", "-trimpath", "-ldflags", ldflags, "-o", out, "./cmd/whagons"], {
    env: { ...process.env, GOOS: t.goos, GOARCH: t.goarch, CGO_ENABLED: "0" },
  });
  chmodSync(out, 0o755);
  cpSync(join(root, "LICENSE"), join(pkgDir, "LICENSE"));
  writeFileSync(
    join(pkgDir, "package.json"),
    JSON.stringify(
      {
        name: npmName,
        description: `The whagons CLI binary for ${t.npmOs} ${t.npmCpu}. Install the "whagons" package instead.`,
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
  writeFileSync(join(pkgDir, "README.md"), `# ${npmName}\n\nPlatform binary for the [whagons](https://www.npmjs.com/package/whagons) CLI. Install \`whagons\` instead of this package.\n`);

  // GitHub release archive
  const base = `whagons_${version}_${t.goos}_${t.goarch}`;
  const staging = join(dist, "stage", base);
  mkdirSync(staging, { recursive: true });
  cpSync(out, join(staging, exe));
  cpSync(join(root, "README.md"), join(staging, "README.md"));
  cpSync(join(root, "LICENSE"), join(staging, "LICENSE"));
  let archive;
  if (t.goos === "windows") {
    archive = join(dist, "archives", `${base}.zip`);
    run("zip", ["-q", "-j", archive, join(staging, exe), join(staging, "README.md"), join(staging, "LICENSE")]);
  } else {
    archive = join(dist, "archives", `${base}.tar.gz`);
    run("tar", ["-czf", archive, "-C", staging, exe, "README.md", "LICENSE"]);
  }
  checksums.push(`${sha256(archive)}  ${archive.split("/").pop()}`);
}
writeFileSync(join(dist, "archives", "checksums.txt"), checksums.join("\n") + "\n");
rmSync(join(dist, "stage"), { recursive: true, force: true });

// Main package: launcher + optional platform packages.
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
      description: "Command-line interface for Whagons: tasks, workspaces and every app action, for people and AI agents.",
      ...common,
      keywords: ["whagons", "cli", "tasks", "operations", "agents", "mcp"],
      bin: { whagons: "bin/whagons.js" },
      files: ["bin", "README.md", "LICENSE"],
      engines: { node: ">=16" },
      optionalDependencies: Object.fromEntries(TARGETS.map((t) => [t.npmName, version])),
    },
    null,
    2,
  ) + "\n",
);

console.log(`\nBuilt ${version} into ${dist}`);
for (const line of checksums) console.log("  " + line);

if (publish) {
  const tag = version.includes("-") ? "next" : "latest";
  const flags = ["publish", "--access", "public", "--tag", tag];
  if (dryRun) flags.push("--dry-run");
  // Platform packages first so the main package never points at missing versions.
  for (const t of TARGETS) {
    run("npm", flags, { cwd: join(dist, "npm", t.npmName) });
  }
  // The registry can answer 404 for a new version for a few minutes. An
  // install in that window silently skips the optional platform package, so
  // publish the main package only once every platform package is served.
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
        console.error(`still not served after 15 minutes: ${pending.join(", ")}; publish whagons by hand once they are`);
        process.exit(1);
      }
      console.log(`waiting for the registry to serve ${pending.join(", ")}`);
      await new Promise((resolve) => setTimeout(resolve, 15000));
    }
  }
  run("npm", flags, { cwd: mainDir });
  console.log(`\nPublished whagons@${version} (${tag})`);
} else if (!existsSync(join(mainDir, "package.json"))) {
  process.exit(1);
}
