#!/usr/bin/env node
/**
 * Fetches the exact clean-room SolidCraft baseline required by the Rust workspace.
 * The vendor tree is intentionally not committed; every dev machine and CI runner
 * materializes the same tag through this script.
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const VENDOR = path.join(ROOT, "vendor", "solidcraft");
const REPO = "https://github.com/tangency-labs/solidcraft.git";
const TAG = "v0.44.1";
const EXPECTED_COMMIT = "e151d5ea6866fb055e011379153fb1cae0566f22";

function git(args) {
  return execFileSync("git", args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }).trim();
}

if (!fs.existsSync(VENDOR)) {
  fs.mkdirSync(path.dirname(VENDOR), { recursive: true });
  execFileSync("git", ["clone", "--depth", "1", "--branch", TAG, REPO, VENDOR], { stdio: "inherit" });
}

if (!fs.existsSync(path.join(VENDOR, ".git"))) {
  throw new Error(`${path.relative(ROOT, VENDOR)} exists but is not a git checkout; move it away and rerun bootstrap`);
}

const head = git(["-C", VENDOR, "rev-parse", "HEAD"]);
if (head !== EXPECTED_COMMIT) {
  throw new Error(
    `SolidCraft pin mismatch: expected ${TAG} (${EXPECTED_COMMIT}), got ${head}. ` +
      "Move vendor/solidcraft away and rerun scripts/bootstrap_solidcraft.mjs.",
  );
}

console.log(`SolidCraft ${TAG} pinned at ${head}`);
