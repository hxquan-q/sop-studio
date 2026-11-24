#!/usr/bin/env node
/**
 * Stages the three binaries `tauri.conf.json` names in `bundle.externalBin`:
 *
 *   binaries/solidcraft-cli-<triple>[.exe]     copied from the installed SolidCraft CLI
 *   binaries/sop-orchestrator-<triple>[.exe]   services/orchestrator bundled into a single executable
 *   binaries/sop-cli-<triple>[.exe]            services/sop-compiler's `sop_cli` frozen with PyInstaller (`uv` required)
 *
 * Tauri resolves the platform suffix itself, so the destination names must carry `rustc -vV`'s host
 * triple. `cargo check` fails the build script without them, and the bundle step copies them next to
 * the app where `app.shell().sidecar("sop-orchestrator")` expects them.
 *
 * The orchestrator is ESM, and its dependency tree uses `import.meta.url` at module load, so it is
 * bundled to CommonJS with `import.meta.url` rewritten to a banner-provided shim, then embedded in a
 * copy of the running `node` binary with Node's SEA (`--experimental-sea-config` + postject).
 * A plain ESM blob does not work: SEA's embedder runs a CommonJS entry point.
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import * as esbuild from "esbuild";

const require = createRequire(import.meta.url);
const { inject } = require("postject/dist/api.js");

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SRC_TAURI = path.join(ROOT, "apps", "desktop-tauri", "src-tauri");
const BINARIES = path.join(SRC_TAURI, "binaries");

const SEA_FUSE = "NODE_SEA_FUSE_fce680ab2cc467b6e072b8b5df1996b2";

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = out.split(/\r?\n/).find((l) => l.startsWith("host: "));
  if (!line) throw new Error("rustc -vV printed no host triple");
  return line.slice("host: ".length).trim();
}

function exeSuffix(triple) {
  return triple.includes("windows") ? ".exe" : "";
}

/** Locates the installed SolidCraft CLI without depending on the shell's PATH layout. */
function findSolidCraftCli() {
  const fromEnv = process.env.SOLIDCRAFT_CLI_BIN;
  if (fromEnv && fs.existsSync(fromEnv)) return fromEnv;
  try {
    const out = execFileSync(process.platform === "win32" ? "where" : "which", ["solidcraft-cli"], {
      encoding: "utf8",
    });
    const first = out.split(/\r?\n/).map((l) => l.trim()).find(Boolean);
    if (first && fs.existsSync(first)) return first;
  } catch {
    // `where` exits non-zero when the CLI is not installed; the error below explains what to do.
  }
  throw new Error(
    "solidcraft-cli not found. Install SolidCraft, or set SOLIDCRAFT_CLI_BIN to the solidcraft-cli executable.",
  );
}

async function stageSolidCraftCli(triple) {
  const source = findSolidCraftCli();
  const dest = path.join(BINARIES, `solidcraft-cli-${triple}${exeSuffix(triple)}`);
  fs.copyFileSync(source, dest);
  return { dest, bytes: fs.statSync(dest).size, source };
}

async function stageOrchestrator(triple) {
  const dest = path.join(BINARIES, `sop-orchestrator-${triple}${exeSuffix(triple)}`);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "sop-orchestrator-sea-"));
  try {
    // The SDK derives its VERSION from the package.json next to `__dirname`, which inside a SEA
    // bundle is the app's own; inject the version of the SDK this bundle actually contains.
    // Walk node_modules like Node's own resolver so pnpm symlinks, hoisting and a deployed
    // workspace all work; the package's exports map rejects the "/package.json" subpath.
    let piSdkRoot;
    for (
      let dir = path.join(ROOT, "services", "orchestrator");
      ;
      dir = path.dirname(dir)
    ) {
      const candidate = path.join(
        dir,
        "node_modules",
        "@earendil-works",
        "pi-coding-agent",
      );
      if (fs.existsSync(path.join(candidate, "package.json"))) {
        piSdkRoot = candidate;
        break;
      }
      if (path.dirname(dir) === dir) {
        throw new Error("@earendil-works/pi-coding-agent is not installed under services/orchestrator");
      }
    }
    const piSdkVersion = JSON.parse(
      fs.readFileSync(path.join(piSdkRoot, "package.json"), "utf8"),
    ).version;

    const bundlePath = path.join(scratch, "orchestrator.cjs");
    await esbuild.build({
      entryPoints: [path.join(ROOT, "services", "orchestrator", "src", "index.ts")],
      outfile: bundlePath,
      bundle: true,
      platform: "node",
      format: "cjs",
      target: "node22",
      // The dependency tree reads `import.meta.url` at load; SEA runs the entry as CommonJS, which
      // has no `import.meta`, so it is replaced by a value derived from `__filename`.
      define: {
        "import.meta.url": "__IMPORT_META_URL__",
        __PI_SDK_VERSION__: JSON.stringify(piSdkVersion),
      },
      banner: { js: 'const __IMPORT_META_URL__ = require("node:url").pathToFileURL(__filename).href;' },
      logLevel: "warning",
    });

    const blobPath = path.join(scratch, "orchestrator.blob");
    const seaConfigPath = path.join(scratch, "sea-config.json");
    fs.writeFileSync(
      seaConfigPath,
      JSON.stringify(
        {
          main: bundlePath,
          output: blobPath,
          disableExperimentalSEAWarning: true,
        },
        null,
        2,
      ),
    );
    execFileSync(process.execPath, ["--experimental-sea-config", seaConfigPath], { stdio: "inherit" });

    // The blob is only valid for the exact Node build that produced it, so ship that same binary.
    fs.copyFileSync(process.execPath, dest);
    await inject(dest, "NODE_SEA_BLOB", fs.readFileSync(blobPath), { sentinelFuse: SEA_FUSE });
    return { dest, bytes: fs.statSync(dest).size };
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

/** The desktop app is offline, so the Python compiler ships frozen instead of being resolved by uv at runtime. */
function stageSopCli(triple) {
  const compilerDir = path.join(ROOT, "services", "sop-compiler");
  const dest = path.join(BINARIES, `sop-cli-${triple}${exeSuffix(triple)}`);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "sop-cli-pyinstaller-"));
  try {
    execFileSync(
      "uv",
      [
        "run",
        "--project",
        compilerDir,
        "--group",
        "bundle",
        "pyinstaller",
        "--onefile",
        "--noconfirm",
        "--name",
        "sop-cli",
        "--paths",
        path.join(compilerDir, "src"),
        "--distpath",
        path.join(scratch, "dist"),
        "--workpath",
        path.join(scratch, "build"),
        "--specpath",
        scratch,
        path.join(compilerDir, "sop_cli_entry.py"),
      ],
      { stdio: "inherit" },
    );
    fs.copyFileSync(path.join(scratch, "dist", `sop-cli${exeSuffix(triple)}`), dest);
    return { dest, bytes: fs.statSync(dest).size };
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

async function main() {
  const triple = hostTriple();
  fs.mkdirSync(BINARIES, { recursive: true });

  const cli = await stageSolidCraftCli(triple);
  const orchestrator = await stageOrchestrator(triple);
  const sopCli = stageSopCli(triple);

  for (const [label, { dest, bytes }] of [
    ["solidcraft-cli", cli],
    ["sop-orchestrator", orchestrator],
    ["sop-cli", sopCli],
  ]) {
    console.log(`${label}: ${path.relative(ROOT, dest)} (${(bytes / 1024 / 1024).toFixed(1)} MB)`);
  }
}

await main();
