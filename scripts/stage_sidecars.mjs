#!/usr/bin/env node
/**
 * 把 `scripts/sidecars.json` 固定的引擎放进 `src-tauri/binaries/`，供 Tauri 的
 * `bundle.externalBin` 和 `bundle.resources` 打进安装包：
 *
 *   binaries/<name>-<triple>.exe       Tauri 按主机三元组取用，装好后与主程序同目录，名为 <name>.exe
 *   binaries/licenses/<name>/<文件>     随附的许可文件，装好后在 licenses/<name>/
 *
 * 每个构件先核对下载包的 SHA-256，解出后再核对 exe 的 SHA-256，任何一项不符就中止。
 * 下载包缓存在 SIDECAR_CACHE（默认仓库根的 .cache/sidecars），已有且摘要一致时不再下载。
 * 解包用 Windows 自带的 bsdtar（zip 和 tgz 都能解）；PATH 里的 GNU tar 解不了 zip，也会把盘符当主机名。
 */
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DESKTOP = path.join(ROOT, "apps", "desktop-tauri");
const BINARIES = path.join(DESKTOP, "src-tauri", "binaries");
const MANIFEST = path.join(ROOT, "scripts", "sidecars.json");
const CACHE = path.resolve(process.env.SIDECAR_CACHE ?? path.join(ROOT, ".cache", "sidecars"));

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = out.split(/\r?\n/).find((l) => l.startsWith("host: "));
  if (!line) throw new Error("rustc -vV 没有输出 host 三元组");
  return line.slice("host: ".length).trim();
}

async function sha256(file) {
  const hash = crypto.createHash("sha256");
  await pipeline(fs.createReadStream(file), hash);
  return hash.digest("hex");
}

async function expectDigest(file, expected, what) {
  const actual = await sha256(file);
  if (actual !== expected) {
    throw new Error(`${what} 的 SHA-256 不符：应为 ${expected}，实际 ${actual}（${file}）`);
  }
}

/** 取得经核对的下载包：缓存里摘要一致就直接用，否则重新下载到缓存。 */
async function fetchArchive({ url, sha256: expected }) {
  fs.mkdirSync(CACHE, { recursive: true });
  const file = path.join(CACHE, path.basename(new URL(url).pathname));
  if (fs.existsSync(file) && (await sha256(file)) === expected) return file;

  console.log(`下载 ${url}`);
  const res = await fetch(url);
  if (!res.ok || !res.body) throw new Error(`下载失败：${url} 返回 ${res.status}`);
  const partial = `${file}.part`;
  await pipeline(Readable.fromWeb(res.body), fs.createWriteStream(partial));
  await expectDigest(partial, expected, path.basename(file));
  fs.renameSync(partial, file);
  return file;
}

function bsdtar() {
  const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  if (!fs.existsSync(tar)) throw new Error(`找不到 Windows 自带的 tar：${tar}`);
  return tar;
}

async function stage(entry, triple) {
  const archive = await fetchArchive(entry.archive);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), `sidecar-${entry.name}-`));
  try {
    execFileSync(bsdtar(), ["-xf", archive, "-C", scratch, entry.exe.path, ...entry.licenses], {
      stdio: "inherit",
    });
    const exe = path.join(scratch, entry.exe.path);
    await expectDigest(exe, entry.exe.sha256, `${entry.name} ${entry.version} 的可执行文件`);

    const dest = path.join(BINARIES, `${entry.name}-${triple}.exe`);
    fs.copyFileSync(exe, dest);

    const licenseDir = path.join(BINARIES, "licenses", entry.name);
    fs.rmSync(licenseDir, { recursive: true, force: true });
    fs.mkdirSync(licenseDir, { recursive: true });
    for (const license of entry.licenses) {
      fs.copyFileSync(path.join(scratch, license), path.join(licenseDir, path.basename(license)));
    }
    return dest;
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

async function main() {
  const triple = hostTriple();
  const entries = JSON.parse(fs.readFileSync(MANIFEST, "utf8"))[triple];
  if (!entries) throw new Error(`sidecars.json 没有 ${triple} 的构件`);

  fs.mkdirSync(BINARIES, { recursive: true });
  for (const entry of entries) {
    const dest = await stage(entry, triple);
    const mb = (fs.statSync(dest).size / 1024 / 1024).toFixed(1);
    console.log(`${entry.name} ${entry.version}: ${path.relative(ROOT, dest)}（${mb} MB）`);
  }
}

await main();
