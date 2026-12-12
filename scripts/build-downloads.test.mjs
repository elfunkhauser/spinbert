import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { buildDownloads } from "./build-downloads.mjs";

function fixture(t) {
  const repo = mkdtempSync(join(tmpdir(), "spinbert-downloads-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  mkdirSync(join(repo, "apps/desktop/src-tauri"), { recursive: true });
  writeFileSync(join(repo, "apps/desktop/src-tauri/tauri.conf.json"), JSON.stringify({ version: "0.2.0", productName: "Spinbert" }));
  writeFileSync(join(repo, ".gitignore"), "target/\n");
  const git = args => execFileSync("git", args, { cwd: repo, encoding: "utf8" }).trim();
  git(["init", "-q"]);
  git(["config", "user.name", "Test"]);
  git(["config", "user.email", "test@example.invalid"]);
  git(["config", "commit.gpgsign", "false"]);
  git(["add", "."]);
  git(["commit", "-qm", "Initial"]);
  const head = git(["rev-parse", "HEAD"]);
  const calls = [];
  const logs = [];
  const exec = (command, args, options) => {
    calls.push([command, args, options]);
    if (command === "git") {
      if (args[0] === "ls-remote") return "";
      if (args[0] === "fetch") return execFileSync("git", ["fetch", "-q", ".", head], options);
      return execFileSync(command, args, options);
    }
    if (command === "gh") {
      if (args[0] === "api") return "";
      assert.deepEqual(args.slice(0, 3), ["release", "create", "v0.2.0"]);
      assert.equal(readFileSync(args[3], "utf8"), "universal-apple-darwin");
      assert.equal(readFileSync(args[4], "utf8"), "x86_64-pc-windows-msvc");
      return "";
    }
    if (command === "cargo") return JSON.stringify({ target_directory: join(repo, "target") });
    if (command === "rustup") return "aarch64-apple-darwin\nx86_64-apple-darwin\n";
    assert.equal(command, "corepack");
    const target = args[args.indexOf("--target") + 1];
    const bundle = args[args.indexOf("--bundles") + 1];
    assert.deepEqual(JSON.parse(args[args.indexOf("--config") + 1]), { bundle: { createUpdaterArtifacts: false } });
    assert.equal(options.env.TAURI_SIGNING_PRIVATE_KEY, undefined);
    assert.equal(options.env.SPINBERT_STRAVA_URL, "https://spinbert-strava-origin.lukasfankhauser.at/");
    const dir = join(options.env.CARGO_TARGET_DIR, target, "release/bundle", bundle);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, bundle === "dmg" ? "Spinbert_0.2.0_universal.dmg" : "Spinbert_0.2.0_x64-setup.exe"), target);
    return "";
  };
  return { repo, git, head, calls, logs, options: { repo, exec, log: text => logs.push(text), now: new Date("2026-12-02T12:00:00Z") } };
}

test("publishes both installers with release metadata and removes staging files", t => {
  const f = fixture(t);
  buildDownloads({ ...f.options, platform: "darwin" });
  const [, args] = f.calls.find(([cmd, args]) => cmd === "gh" && args[0] === "release");
  assert.ok(args[3].endsWith("/Spinbert-macOS.dmg"));
  assert.ok(args[4].endsWith("/Spinbert-Windows-setup.exe"));
  assert.ok(!existsSync(args[3]));
  assert.ok(!existsSync(args[4]));
  assert.equal(args[args.indexOf("--title") + 1], "v0.2.0");
  assert.equal(args[args.indexOf("--target") + 1], f.head);
  assert.equal(args[args.indexOf("--notes") + 1], `Version 0.2.0\nBuild date (UTC) 2026-12-02T12:00:00.000Z\nSource commit ${f.head}`);
  assert.ok(f.calls.some(([cmd, args]) => cmd === "corepack" && args.includes("cargo-xwin")));
  assert.equal(f.git(["rev-parse", "HEAD"]), f.head);
  assert.equal(f.git(["status", "--porcelain"]), "");
});

test("dry run prints artifact paths without building or contacting GitHub", t => {
  const f = fixture(t);
  buildDownloads({ ...f.options, platform: "darwin", dryRun: true });
  assert.ok(!f.calls.some(([cmd]) => ["corepack", "gh"].includes(cmd)));
  assert.ok(f.logs.some(line => line.includes(join("universal-apple-darwin", "release", "bundle", "dmg", "Spinbert_0.2.0_universal.dmg"))));
  assert.ok(f.logs.some(line => line.includes("Spinbert-Windows-setup.exe")));
});

test("reports the missing Rust target before building", t => {
  const f = fixture(t);
  const exec = (command, args, options) => command === "rustup"
    ? "x86_64-apple-darwin\n" : f.options.exec(command, args, options);
  assert.throws(() => buildDownloads({ ...f.options, platform: "darwin", dryRun: true, exec }),
    /rustup target add aarch64-apple-darwin/);
});

test("refuses staged, unstaged and untracked source changes before build tools", t => {
  const f = fixture(t);
  writeFileSync(join(f.repo, "outside.txt"), "untracked");
  assert.throws(() => buildDownloads({ ...f.options, platform: "darwin" }), /clean working tree/);
  f.git(["add", "outside.txt"]);
  assert.throws(() => buildDownloads({ ...f.options, platform: "darwin" }), /clean working tree/);
  f.git(["reset", "--hard", "HEAD"]);
  writeFileSync(join(f.repo, ".gitignore"), "changed");
  assert.throws(() => buildDownloads({ ...f.options, platform: "darwin" }), /clean working tree/);
  assert.ok(f.calls.every(([cmd]) => cmd === "git"));
});

test("refuses existing tags or releases, an active updater feed, and unpushed commits", t => {
  const f = fixture(t);
  const build = (exec = f.options.exec) => buildDownloads({ ...f.options, platform: "darwin", exec });
  f.git(["tag", "v0.2.0"]);
  assert.throws(() => build(), /already exists locally/);
  f.git(["tag", "-d", "v0.2.0"]);
  assert.throws(() => build((cmd, args, options) => args[0] === "ls-remote"
    ? `${f.head}\trefs/tags/v0.2.0` : f.options.exec(cmd, args, options)), /already exists on origin/);
  for (const [result, message] of [["v0.2.0\n", /release v0.2.0 already exists/], ["latest.json\n", /updater feed has been published/]]) {
    assert.throws(() => build((cmd, args, options) => cmd === "gh" ? result : f.options.exec(cmd, args, options)), message);
  }
  f.git(["commit", "--allow-empty", "-qm", "Unpushed"]);
  assert.throws(() => build(), /Push the release source to origin\/main/);
  assert.ok(!f.calls.some(([cmd]) => cmd === "corepack"));
});

test("a missing installer cannot publish stale assets", t => {
  const f = fixture(t);
  const dir = join(f.repo, "target/windows/x86_64-pc-windows-msvc/release/bundle/nsis");
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "Spinbert_0.2.0_x64-setup.exe"), "stale");
  const exec = (command, args, options) => command === "corepack" && args.includes("nsis")
    ? "" : f.options.exec(command, args, options);
  assert.throws(() => buildDownloads({ ...f.options, platform: "darwin", exec }), /Missing build artifact/);
  assert.ok(!f.calls.some(([cmd, args]) => cmd === "gh" && args[0] === "release"));
  assert.equal(f.git(["status", "--porcelain"]), "");
});
