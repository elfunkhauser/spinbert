import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const root = fileURLToPath(new URL("../", import.meta.url));
const { values: { check } } = parseArgs({ options: { check: { type: "boolean" } } });
const desktopManifest = join(root, "apps/desktop/package.json");
const readManifest = path => JSON.parse(readFileSync(path, "utf8"));
const noticeInput = file => readFileSync(join(root, "scripts/notice-inputs", file), "utf8").trimEnd();
const packages = new Map();
const visited = new Set();
const resolveManifest = (name, from) => createRequire(from).resolve.paths(name)
  .map(directory => join(directory, name, "package.json"))
  .find(existsSync);

function visit(name, from, optional = false) {
  // Skip declaration-only peers.
  if (name.startsWith("@types/")) return;
  const manifest = resolveManifest(name, from);
  if (!manifest) {
    if (optional) return;
    throw new Error(`Missing production dependency ${name} referenced by ${from}`);
  }
  const path = realpathSync(manifest);
  if (visited.has(path)) return;
  visited.add(path);
  const pkg = readManifest(path);
  const key = `${pkg.name}@${pkg.version}`;
  const directory = dirname(path);
  const files = readdirSync(directory).filter(file => /^(?:(?:third-party-)?licen[sc]e|copying|notice|copyright)(?:[._-]|$)/i.test(file)).sort();
  const texts = files.map(file => `${file}\n${readFileSync(join(directory, file), "utf8").trimEnd()}`);
  if (key === "react-remove-scroll-bar@2.3.8" && !texts.length) {
    // The npm tarball does not carry LICENSE. Preserve the upstream notice.
    texts.push(`Upstream LICENSE (https://github.com/theKashey/react-remove-scroll-bar/blob/8ca9ba5ea52de03308fe8ced94f7b159a44d28ff/LICENSE)\n${noticeInput("react-remove-scroll-bar-2.3.8-MIT.txt")}`);
  }
  if (!pkg.license || !texts.length) throw new Error(`Missing license metadata or text for ${key}`);
  packages.set(key, `${pkg.name} ${pkg.version} — ${pkg.license}\n\n${texts.join("\n\n")}`);

  for (const dependency of Object.keys(pkg.dependencies ?? {})) {
    visit(dependency, path, Object.hasOwn(pkg.optionalDependencies ?? {}, dependency));
  }
  for (const dependency of Object.keys(pkg.optionalDependencies ?? {})) visit(dependency, path, true);
  for (const dependency of Object.keys(pkg.peerDependencies ?? {})) {
    visit(dependency, path, pkg.peerDependenciesMeta?.[dependency]?.optional);
  }
}

for (const name of Object.keys(readManifest(desktopManifest).dependencies)) visit(name, desktopManifest);

// Tailwind ships CSS, and Vite and Rolldown emit runtime helpers in the JS.
// Include just the license for each tool's own redistributed code.
const viteManifest = resolveManifest("vite", desktopManifest);
const buildOutput = [
  [resolveManifest("tailwindcss", desktopManifest), "LICENSE"],
  [viteManifest, "LICENSE.md"],
  [resolveManifest("rolldown", realpathSync(viteManifest)), "LICENSE"],
].map(([manifest, file]) => {
  const { name, version, license } = readManifest(manifest);
  const text = readFileSync(join(dirname(manifest), file), "utf8").split("\n# Licenses of bundled dependencies")[0];
  return `${name} ${version} — ${license}\n\n${text.trimEnd()}`;
});

const rust = execFileSync("cargo", [
  "about", "generate", "--locked", "--fail", "--manifest-path", "apps/desktop/src-tauri/Cargo.toml",
  "scripts/rust-notices.hbs",
], { cwd: root, encoding: "utf8", maxBuffer: 8 * 1024 * 1024, stdio: ["ignore", "pipe", "inherit"] });

// These notices are omitted from the respective crates.io archives.
for (const crate of ["alloc-stdlib 0.3.0", "webview2-com-sys 0.39.1"]) {
  if (!rust.includes(`\n- ${crate} (`)) throw new Error(`Review the supplemental notice for ${crate} after this Cargo dependency change.`);
}
const supplemental = [
  `alloc-stdlib 0.3.0 — BSD-3-Clause\nhttps://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE\n\n${noticeInput("alloc-stdlib-0.3.0-BSD-3-Clause.txt")}`,
  `Microsoft Edge WebView2 SDK 1.0.3800.47 — Windows static loader\nhttps://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47\n\nLICENSE.txt\n${noticeInput("webview2-sdk-1.0.3800.47-LICENSE.txt")}\n\nNOTICE.txt\n${noticeInput("webview2-sdk-1.0.3800.47-NOTICE.txt")}`,
];

const npm = [...packages.keys()].sort().map(key => packages.get(key));
const androidInventory = readManifest(join(root, "licenses/android-dependencies.json"));
const android = [
  Object.entries(androidInventory.artifacts).map(([artifact, { license, source }]) =>
    `${artifact} — ${license}${source ? ` (${source})` : ""}`).join("\n"),
  ...Object.entries(androidInventory.licenses).map(([license, { source, files }]) =>
    `${license}\n${source}\n\n${files.map(noticeInput).join("\n\n")}`),
];
const separator = "\n\n-------------------------------------------------------------------------------\n";
const output = join(root, "licenses/THIRD-PARTY-NOTICES.txt");
const sections = [
  ["Supplemental Rust and native notices", supplemental],
  ["Frontend production dependencies", npm],
  ["Frontend code emitted by build tools", buildOutput],
  ["Android Gradle release runtime dependencies", android],
];
const text = sections.map(([title, entries]) => `${title}\n${"=".repeat(title.length)}${separator}${entries.join(separator)}`);
const notices = `Spinbert third-party notices\n\n${rust.trimEnd()}\n\n${text.join("\n\n")}\n`
  .replace(/\r\n/g, "\n").replace(/[\t ]+$/gm, "");
if (check) {
  if (readFileSync(output, "utf8") !== notices) throw new Error("Installer notices are stale. Run node scripts/generate-notices.mjs.");
} else {
  writeFileSync(output, notices);
}
