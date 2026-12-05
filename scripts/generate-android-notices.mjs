import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const android = join(root, "apps/desktop/src-tauri/gen/android");
const readText = path => readFileSync(path, "utf8").trimEnd();
const noticeInput = file => join(root, "scripts/notice-inputs", file);
const inventory = join(root, "licenses/android-dependencies.json");
const catalog = {
  "Apache-2.0": {
    source: "https://www.apache.org/licenses/LICENSE-2.0.txt",
    files: ["android-Apache-2.0.txt"],
  },
  "BSD-3-Clause (libyuv)": {
    source: "https://chromium.googlesource.com/libyuv/libyuv/+/880aafb04485a7d0cc3cd2f5333dd6374921f316/LICENSE",
    files: ["android-libyuv-BSD-3-Clause.txt"],
  },
  "Android Software Development Kit License": {
    source: "https://developer.android.com/studio/terms.html (text from Android SDK platform 37.0 package.xml)",
    files: ["android-SDK-License.txt"],
  },
  "ML Kit Terms of Service": {
    source: "https://developers.google.com/ml-kit/terms and https://developers.google.com/terms",
    files: ["android-ML-Kit-Terms.txt", "android-Google-APIs-Terms.txt"],
  },
  "MIT (Tauri)": {
    source: "Tauri and Tauri plugin license files in the published Cargo packages",
    files: ["android-tauri-MIT.txt"],
  },
  "MIT (rustls-platform-verifier)": {
    source: "https://github.com/rustls/rustls-platform-verifier/blob/252e25161a91af476cbea620e29d277592d27ec7/LICENSE-MIT",
    files: ["android-rustls-MIT.txt"],
  },
};

const pomLicenses = new Map([
  ["https://www.apache.org/licenses/LICENSE-2.0.txt", "Apache-2.0"],
  ["https://chromium.googlesource.com/libyuv/libyuv/+/refs/heads/main/README.chromium", "BSD-3-Clause (libyuv)"],
  ["https://developer.android.com/studio/terms.html", "Android Software Development Kit License"],
  ["https://developers.google.com/ml-kit/terms", "ML Kit Terms of Service"],
]);

const metadata = JSON.parse(execFileSync("cargo", [
  "metadata", "--locked", "--format-version", "1", "--filter-platform", "aarch64-linux-android",
], { cwd: root, encoding: "utf8", maxBuffer: 8 * 1024 * 1024 }));
const host = metadata.packages.find(pkg => pkg.name === "training-desktop");
const direct = metadata.resolve.nodes.find(node => node.id === host.id).deps
  .filter(dep => dep.dep_kinds.some(({ kind }) => kind === null));
const projects = new Map();
for (const { pkg: id } of direct) {
  const pkg = metadata.packages.find(pkg => pkg.id === id);
  const crateDir = dirname(pkg.manifest_path);
  const isTauri = pkg.links === "Tauri";
  if (!isTauri && !pkg.links?.startsWith("tauri-plugin-")) continue;
  const dir = join(crateDir, isTauri ? "mobile/android" : "android");
  if (existsSync(join(dir, "build.gradle.kts"))) {
    projects.set(isTauri ? "tauri-android" : pkg.links, { pkg, dir, crateDir });
  }
}

const settingsPath = join(android, "tauri.settings.gradle");
const appScriptPath = join(android, "app/tauri.build.gradle.kts");
const created = [];
let report;
try {
  // On a fresh checkout, use the same linked projects as Tauri's build script.
  // Gradle only resolves metadata and artifacts, so these projects need no native build.
  if (!existsSync(settingsPath) && !existsSync(appScriptPath)) {
    const settings = [...projects].map(([name, { dir }]) =>
      `include ':${name}'\nproject(':${name}').projectDir = new File(${JSON.stringify(dir)})`).join("\n");
    const dependencies = [...projects.keys()].map(name => `  implementation(project(":${name}"))`).join("\n");
    writeFileSync(settingsPath, settings, { flag: "wx" });
    created.push(settingsPath);
    writeFileSync(appScriptPath,
      `val implementation = configurations.getByName("implementation")\ndependencies {\n  implementation("androidx.lifecycle:lifecycle-process:2.10.0")\n${dependencies}\n}\n`,
      { flag: "wx" });
    created.push(appScriptPath);
  }
  const output = execFileSync("./gradlew", [
    "--quiet", "--console=plain", "--no-configuration-cache",
    "--init-script", join(root, "scripts/android-notices.init.gradle"), ":app:androidNoticeReport",
  ], { cwd: android, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  report = JSON.parse(output.match(/^ANDROID_NOTICE_REPORT=(.+)$/m)?.[1] ?? "null");
  if (!report) throw new Error("Gradle did not produce the Android notice report");
} finally {
  for (const path of created) unlinkSync(path);
}

const artifacts = new Map();
const usedLicenses = new Set();
function addArtifact(coordinate, licenses, operator, source) {
  for (const license of licenses) usedLicenses.add(license);
  artifacts.set(coordinate, { license: licenses.join(operator), source });
}

for (const [coordinate, declared] of Object.entries(report.licenses)) {
  if (coordinate === "org.rustls:rustls-platform-verifier:0.2.0" && !declared.length) {
    addArtifact(coordinate, ["Apache-2.0", "MIT (rustls-platform-verifier)"], " OR ",
      "https://github.com/rustls/rustls-platform-verifier/tree/252e25161a91af476cbea620e29d277592d27ec7/android");
    continue;
  }
  const licenses = declared.map(({ url }) => pomLicenses.get(url.replace(/^http:/, "https:")));
  if (!licenses.length || licenses.includes(undefined)) {
    throw new Error(`Verify the license for ${coordinate}: ${JSON.stringify(declared)}`);
  }
  addArtifact(coordinate, [...new Set(licenses)], " AND ");
}

for (const name of report.projects) {
  const project = projects.get(name);
  if (!project) throw new Error(`No locked Cargo package for Android project ${name}`);
  const { pkg, crateDir } = project;
  const file = name === "tauri-android" ? "LICENSE-MIT" : "LICENSE_MIT";
  if (!["Apache-2.0 OR MIT", "MIT OR Apache-2.0"].includes(pkg.license) ||
      readText(join(crateDir, file)) !== readText(noticeInput("android-tauri-MIT.txt"))) {
    throw new Error(`Verify the license for ${pkg.name} ${pkg.version}`);
  }
  addArtifact(`crates.io:${pkg.name}:${pkg.version}`, ["Apache-2.0", "MIT (Tauri)"], " OR ",
    `https://docs.rs/crate/${pkg.name}/${pkg.version}/source/${file}`);
}

const licenses = Object.fromEntries([...usedLicenses].sort().map(id => [id, catalog[id]]));
for (const { files } of Object.values(licenses)) {
  for (const file of files) {
    if (!readText(noticeInput(file))) throw new Error(`Missing license text in ${file}`);
  }
}
writeFileSync(inventory, JSON.stringify({
  variants: report.variants,
  artifacts: Object.fromEntries([...artifacts.keys()].sort().map(id => [id, artifacts.get(id)])),
  licenses,
}, null, 2) + "\n");
console.log(`Wrote ${artifacts.size} artifacts from ${report.variants.length} Android release variants.`);
