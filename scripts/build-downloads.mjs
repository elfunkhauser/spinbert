import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const root = fileURLToPath(new URL("../", import.meta.url));

// Apps call the service directly so registration limits see the client address.
export const officialStravaUrl = "https://spinbert-strava-origin.lukasfankhauser.at/";

export const macTarget = "universal-apple-darwin";

export function checkMacTargets(run) {
  const installed = run("rustup", ["target", "list", "--installed"]).trim().split(/\s+/);
  const missing = ["aarch64-apple-darwin", "x86_64-apple-darwin"].filter(target => !installed.includes(target));
  if (missing.length) {
    throw new Error(`Missing Rust targets for universal macOS builds. Run: rustup target add ${missing.join(" ")}`);
  }
}

export function buildDownloads({ repo = root, platform = process.platform, dryRun = false,
  exec = execFileSync, log = console.log, now = new Date() } = {}) {
  if (platform !== "darwin") throw new Error("Build on macOS to produce both installers.");
  const desktop = join(repo, "apps/desktop");
  const run = (cmd, args, options = {}) => exec(cmd, args, { cwd: desktop, encoding: "utf8", ...options });
  const git = args => run("git", args).trim();
  const cleanSource = () => {
    if (git(["status", "--porcelain", "--untracked-files=all"])) {
      throw new Error("Release requires a clean working tree.");
    }
  };
  cleanSource();
  const head = git(["rev-parse", "HEAD"]);
  const { version, productName } = JSON.parse(readFileSync(join(desktop, "src-tauri/tauri.conf.json"), "utf8"));
  const githubRepo = "elfunkhauser/spinbert";
  const tag = `v${version}`;
  const notes = `Version ${version}\nBuild date (UTC) ${now.toISOString()}\nSource commit ${head}`;
  const checkRemote = () => {
    if (git(["tag", "--list", tag])) throw new Error(`Tag ${tag} already exists locally.`);
    if (git(["ls-remote", "--refs", "origin", `refs/tags/${tag}`])) {
      throw new Error(`Tag ${tag} already exists on origin.`);
    }
    const releases = run("gh", ["api", `repos/${githubRepo}/releases`, "--paginate", "--jq",
      '.[] | .tag_name, (select(.draft == false) | .assets[].name | select(. == "latest.json"))'
    ]).trim().split("\n");
    if (releases.includes(tag)) throw new Error(`GitHub release ${tag} already exists.`);
    if (releases.includes("latest.json")) {
      throw new Error("An updater feed has been published. Use scripts/release-desktop.mjs to publish both installers and the updater feed.");
    }
    git(["fetch", "--no-tags", "origin", "refs/heads/main"]);
    if (git(["rev-list", "-1", head, "--not", "FETCH_HEAD"])) {
      throw new Error("Push the release source to origin/main before publishing.");
    }
  };
  if (!dryRun) checkRemote();
  const { target_directory: targetDir } = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--no-deps", "--locked"]));
  checkMacTargets(run);
  const builds = [
    { target: macTarget, bundle: "dmg", dir: targetDir, args: [],
      name: `${productName}_${version}_universal.dmg`,
      destination: "Spinbert-macOS.dmg" },
    { target: "x86_64-pc-windows-msvc", bundle: "nsis", dir: join(targetDir, "windows"),
      args: ["--runner", "cargo-xwin"],
      name: `${productName}_${version}_x64-setup.exe`, destination: "Spinbert-Windows-setup.exe" },
  ];
  for (const build of builds) {
    build.artifact = join(build.dir, build.target, "release/bundle", build.bundle, build.name);
    const args = ["pnpm", "tauri", "build", "--ci", "--target", build.target, ...build.args,
      "--bundles", build.bundle, "--config", JSON.stringify({ bundle: { createUpdaterArtifacts: false } }), "--", "--locked"];
    log(`Build: corepack ${args.join(" ")}`);
    log(`Asset: ${build.artifact} -> ${build.destination}`);
    if (!dryRun) {
      rmSync(build.artifact, { force: true });
      const env = { ...process.env, CARGO_TARGET_DIR: build.dir, SPINBERT_STRAVA_URL: officialStravaUrl };
      // These downloads do not use updater or platform signing credentials.
      for (const key of Object.keys(env)) {
        if (key.startsWith("TAURI_SIGNING_") || key.startsWith("APPLE_") || key.startsWith("WINDOWS_CERTIFICATE")) delete env[key];
      }
      run("corepack", args, { stdio: "inherit", env });
      if (!statSync(build.artifact, { throwIfNoEntry: false })?.isFile()) throw new Error(`Missing build artifact: ${build.artifact}`);
    }
  }
  log(`GitHub release ${githubRepo} ${tag}:\n${notes}`);
  if (dryRun) return;
  cleanSource();
  if (git(["rev-parse", "HEAD"]) !== head) throw new Error("The release source changed during the build.");
  checkRemote();
  const staging = mkdtempSync(join(tmpdir(), "spinbert-release-"));
  try {
    const assets = builds.map(build => {
      const path = join(staging, build.destination);
      copyFileSync(build.artifact, path);
      return path;
    });
    run("gh", ["release", "create", tag, ...assets, "--repo", githubRepo, "--target", head,
      "--title", tag, "--notes", notes, "--latest"], { stdio: "inherit" });
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values } = parseArgs({ options: { "dry-run": { type: "boolean" } } });
  buildDownloads({ dryRun: values["dry-run"] });
}
