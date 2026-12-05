import { execFileSync } from "node:child_process";

// Stage 0 core is std-only. Any new dependency must explicitly update this guard.
const tree = execFileSync("cargo", ["tree", "-p", "training-core", "--edges", "normal,build,dev", "--target", "all", "--prefix", "none", "--locked"], { encoding: "utf8" }).trim().split("\n");
if (tree.length !== 1 || !tree[0].startsWith("training-core v")) {
  throw new Error(`Core dependency isolation changed; review before adding dependencies:\n${tree.join("\n")}`);
}
console.log("Core isolation verified: no native/BLE/UI or other dependencies on any target.");
