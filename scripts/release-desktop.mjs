import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { checkMacTargets, macTarget, officialStravaUrl } from "./build-downloads.mjs";

const { values: { out, "base-url": baseUrl, config: override, "allow-insecure-test-build": allowInsecure } } = parseArgs({
  options: {
    out: { type: "string" }, "base-url": { type: "string" }, config: { type: "string" },
    "allow-insecure-test-build": { type: "boolean" },
  },
});
if (out === "" || baseUrl === "" || Boolean(out) !== Boolean(baseUrl)) throw new Error("Provide both --out <dir> and --base-url <url>.");
if (baseUrl && !baseUrl.startsWith("https://")) {
  if (!allowInsecure) throw new Error("--base-url must use HTTPS. Pass --allow-insecure-test-build only for a localhost test feed.");
  console.warn("\n*** WARNING: INSECURE TEST BUILD. The updater fetches over plain HTTP. Never distribute these artifacts. ***\n");
}
if (override !== undefined && !out) throw new Error("--config requires --out and --base-url.");
const desktop = fileURLToPath(new URL("../apps/desktop/", import.meta.url));
const run = (cmd, args) => execFileSync(cmd, args, { cwd: desktop, encoding: "utf8" }).trim();
const statusArgs = ["status", "--porcelain", "--untracked-files=all"];
const head = out ? null : run("git", ["rev-parse", "HEAD"]);
if (head && run("git", statusArgs)) throw new Error("Publishing requires a clean working tree.");
if (!/^(aarch64|x86_64)-apple-darwin$/.test(run("rustc", ["--print", "host-tuple"]))) throw new Error("Build on an Apple Silicon or Intel Mac.");
checkMacTargets(run);

const defaults = JSON.parse(readFileSync(join(desktop, "src-tauri/tauri.conf.json"), "utf8"));
const config = override === undefined ? {} : JSON.parse(
  override.trimStart().startsWith("{") ? override : readFileSync(resolve(override), "utf8"),
);
const { version = defaults.version, productName = defaults.productName } = config;
if (typeof productName !== "string" || /[/\\]/.test(productName)) throw new Error("Invalid product name.");
const repo = "elfunkhauser/spinbert";
const tag = `v${version}`;
const ref = `refs/tags/${tag}`;
if (head && run("git", ["tag", "--list", tag]) && run("git", ["rev-parse", `${ref}^{commit}`]) !== head) {
  throw new Error(`Local tag ${tag} points to a different commit.`);
}
const base = new URL((baseUrl ?? `https://github.com/${repo}/releases/download/${tag}`).replace(/\/+$/, "") + "/");
if (!["https:", "http:"].includes(base.protocol)) throw new Error("--base-url must be an HTTP or HTTPS directory URL.");
const key = join(homedir(), ".tauri/spinbert-updater.key");
config.bundle = { ...config.bundle, createUpdaterArtifacts: true };
if (out) config.plugins = {
  ...config.plugins,
  updater: {
    endpoints: [new URL("latest.json", base).href],
    dangerousInsecureTransportProtocol: base.protocol === "http:",
    ...config.plugins?.updater,
  },
};
const { target_directory } = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--no-deps", "--locked"]));
const bundle = join(target_directory, macTarget, "release/bundle/macos");
const dmg = join(bundle, "../dmg", `${productName}_${version}_universal.dmg`);
const windowsTarget = "x86_64-pc-windows-msvc";
const windowsTargetDir = join(target_directory, "windows");
const builds = [
  {
    platforms: ["darwin-aarch64", "darwin-x86_64"], target: macTarget, bundle,
    name: `${productName}.app.tar.gz`, args: head ? ["--bundles", "app,dmg"] : [], env: {},
  },
  {
    platforms: ["windows-x86_64"], target: windowsTarget,
    bundle: join(windowsTargetDir, windowsTarget, "release/bundle/nsis"),
    name: `${productName}_${version}_x64-setup.exe`,
    args: ["--runner", "cargo-xwin", "--bundles", "nsis"],
    env: { CARGO_TARGET_DIR: windowsTargetDir },
  },
];

// Tauri warns on a mismatched signing key but still exits successfully.
function keyId(encoded) {
  const payload = Buffer.from(encoded, "base64").toString().split("\n")[1];
  return Buffer.from(payload, "base64").subarray(2, 10);
}
const updaterKeyId = keyId(config.plugins?.updater?.pubkey ?? defaults.plugins.updater.pubkey);
if (head) rmSync(dmg, { force: true });
const platforms = {};
const assets = [];
for (const build of builds) {
  const artifact = join(build.bundle, build.name);
  const signaturePath = artifact + ".sig";
  for (const path of [artifact, signaturePath]) rmSync(path, { force: true });
  execFileSync("corepack", ["pnpm", "tauri", "build", "--ci", "--target", build.target, ...build.args,
    "--config", JSON.stringify(config), "--", "--locked"], {
    cwd: desktop, stdio: "inherit", env: { ...process.env, ...build.env, SPINBERT_STRAVA_URL: officialStravaUrl, TAURI_SIGNING_PRIVATE_KEY: key },
  });
  if (![artifact, signaturePath].every(path => statSync(path, { throwIfNoEntry: false })?.isFile())) {
    throw new Error(`${build.target} build did not produce ${build.name} and its signature.`);
  }
  const signature = readFileSync(signaturePath, "utf8").trim();
  if (!signature) throw new Error(`${build.target} updater signature is empty.`);
  if (!keyId(signature).equals(updaterKeyId)) {
    throw new Error(`${build.target} signature does not match the configured updater key.`);
  }
  const entry = { signature, url: new URL(encodeURIComponent(build.name), base).href };
  for (const platform of build.platforms) platforms[platform] = entry;
  assets.push(artifact, signaturePath);
}
const dir = out ? resolve(out) : bundle;
if (out) {
  mkdirSync(dir, { recursive: true });
  for (const path of assets) {
    const destination = join(dir, basename(path));
    if (path !== destination) copyFileSync(path, destination);
  }
}
const manifest = join(dir, "latest.json");
writeFileSync(manifest, JSON.stringify({ version, platforms }, null, 2) + "\n");
if (head) {
  const refs = Object.fromEntries(run("git", ["ls-remote", `git@github.com:${repo}.git`, ref, `${ref}^{}`])
    .split("\n").filter(Boolean).map(line => {
      const [sha, name] = line.split("\t");
      return [name, sha];
    }));
  const taggedCommit = refs[`${ref}^{}`] ?? refs[ref];
  if (taggedCommit && taggedCommit !== head) throw new Error(`GitHub tag ${tag} points to a different commit.`);
  if (run("git", ["rev-parse", "HEAD"]) !== head || run("git", statusArgs)) {
    throw new Error("The release source changed during the build.");
  }
  if (!statSync(dmg, { throwIfNoEntry: false })?.isFile()) throw new Error("Missing macOS DMG.");
  const staging = mkdtempSync(join(tmpdir(), "spinbert-release-"));
  try {
    const macInstaller = join(staging, "Spinbert-macOS.dmg");
    const windowsInstaller = join(staging, "Spinbert-Windows-setup.exe");
    copyFileSync(dmg, macInstaller);
    copyFileSync(join(builds[1].bundle, builds[1].name), windowsInstaller);
    execFileSync("gh", ["release", "create", tag, ...assets, manifest, macInstaller, windowsInstaller,
      "--repo", repo, "--target", head, "--latest"], { stdio: "inherit" });
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}
