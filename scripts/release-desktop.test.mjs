import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test("the release CLI refuses an HTTP update feed without the insecure test flag", () => {
  assert.throws(() => execFileSync(process.execPath, [fileURLToPath(new URL("./release-desktop.mjs", import.meta.url)),
    "--out", join(tmpdir(), "unused"), "--base-url", "http://127.0.0.1:8787"], { stdio: "pipe" }),
  error => error.stderr.toString().includes("--base-url must use HTTPS"));
});

test("the local release CLI writes one manifest and copies both signed updater assets", t => {
  const dir = mkdtempSync(join(tmpdir(), "spinbert-release-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  // Stub only the build tools. Use a fake key ID and never open a signing key.
  const stub = join(dir, "build-stub.mjs");
  writeFileSync(stub, `#!/usr/bin/env node
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
const [command, ...args] = process.argv.slice(1);
const targetDir = process.env.CARGO_TARGET_DIR;
if (basename(command) === "rustc") {
  console.log("aarch64-apple-darwin");
} else if (basename(command) === "rustup") {
  console.log("aarch64-apple-darwin\\nx86_64-apple-darwin");
} else if (basename(command) === "cargo") {
  console.log(JSON.stringify({ target_directory: targetDir }));
} else {
  const target = args[args.indexOf("--target") + 1];
  const config = JSON.parse(args[args.indexOf("--config") + 1]);
  const windows = target === "x86_64-pc-windows-msvc";
  assert.deepEqual(args.slice(0, 3), ["pnpm", "tauri", "build"]);
  assert.equal(config.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(config.plugins.updater.endpoints, ["http://127.0.0.1:8787/latest.json"]);
  if (windows) {
    assert.equal(args[args.indexOf("--runner") + 1], "cargo-xwin");
    assert.equal(args[args.indexOf("--bundles") + 1], "nsis");
    assert.equal(basename(targetDir), "windows");
  }
  const bundle = join(targetDir, target, "release", "bundle", windows ? "nsis" : "macos");
  const name = windows ? "Test Bike_0.2.0_x64-setup.exe" : "Test Bike.app.tar.gz";
  const signature = Buffer.from("fixture\\nKjA123456789YWJj\\n" + target).toString("base64");
  mkdirSync(bundle, { recursive: true });
  writeFileSync(join(bundle, name), target);
  writeFileSync(join(bundle, name + ".sig"), signature);
}
`, { mode: 0o700 });
  for (const command of ["rustc", "rustup", "cargo", "corepack"]) symlinkSync(stub, join(dir, command));

  const out = join(dir, "out");
  const pubkey = Buffer.from("fixture\nKjA123456789YWJj").toString("base64");
  execFileSync(process.execPath, [fileURLToPath(new URL("./release-desktop.mjs", import.meta.url)),
    "--out", out, "--base-url", "http://127.0.0.1:8787", "--allow-insecure-test-build", "--config",
    JSON.stringify({ version: "0.2.0", productName: "Test Bike", plugins: { updater: { pubkey } } })], {
    env: { ...process.env, PATH: dir + delimiter + process.env.PATH, CARGO_TARGET_DIR: join(dir, "target") },
  });

  const mac = "Test Bike.app.tar.gz";
  const windows = "Test Bike_0.2.0_x64-setup.exe";
  assert.deepEqual(readdirSync(out).sort(), [mac, mac + ".sig", windows, windows + ".sig", "latest.json"]);
  const read = name => readFileSync(join(out, name), "utf8");
  assert.equal(read(mac), "universal-apple-darwin");
  assert.equal(read(windows), "x86_64-pc-windows-msvc");
  assert.deepEqual(JSON.parse(read("latest.json")), {
    version: "0.2.0",
    platforms: {
      "darwin-aarch64": { signature: read(mac + ".sig"), url: "http://127.0.0.1:8787/Test%20Bike.app.tar.gz" },
      "darwin-x86_64": { signature: read(mac + ".sig"), url: "http://127.0.0.1:8787/Test%20Bike.app.tar.gz" },
      "windows-x86_64": { signature: read(windows + ".sig"), url: "http://127.0.0.1:8787/Test%20Bike_0.2.0_x64-setup.exe" },
    },
  });
});
