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
 * SIDECAR_ARCHIVE_DIR 指向按清单原文件名保存的离线目录。SOLIDCRAFT_CLI_ARCHIVE 可单独指定 CLI 压缩包。
 * 显式指定的归档缺失或摘要不符就报错，不回退到缓存或网络。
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
const VIEWER = path.join(ROOT, "scripts", "viewer-engine.json");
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

/** 显式指定的归档优先，否则复用校验过的缓存或重新下载。 */
async function fetchArchive({ name, archive: { url, sha256: expected } }) {
  const filename = path.basename(new URL(url).pathname);
  const dir = process.env.SIDECAR_ARCHIVE_DIR;
  const supplied = (name === "solidcraft-cli" && process.env.SOLIDCRAFT_CLI_ARCHIVE)
    || (dir && path.join(dir, filename));
  if (supplied) return path.resolve(supplied);

  fs.mkdirSync(CACHE, { recursive: true });
  const file = path.join(CACHE, filename);
  if (fs.existsSync(file) && (await sha256(file)) === expected) return file;

  console.log(`下载 ${url}`);
  const res = await fetch(url);
  if (!res.ok || !res.body) throw new Error(`下载失败：${url} 返回 ${res.status}`);
  const partial = `${file}.${crypto.randomUUID()}.part`;
  try {
    await pipeline(Readable.fromWeb(res.body), fs.createWriteStream(partial, { flags: "wx" }));
    await expectDigest(partial, expected, filename);
    fs.renameSync(partial, file);
  } finally {
    fs.rmSync(partial, { force: true });
  }
  return file;
}

function bsdtar() {
  const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  if (!fs.existsSync(tar)) throw new Error(`找不到 Windows 自带的 tar：${tar}`);
  return tar;
}

async function prepare(entry, scratch) {
  const source = await fetchArchive(entry);
  // 校验和解包读同一份私有快照，下载目录和共享缓存都可能被替换。
  const archive = path.join(scratch, path.basename(new URL(entry.archive.url).pathname));
  fs.copyFileSync(source, archive, fs.constants.COPYFILE_EXCL);
  await expectDigest(archive, entry.archive.sha256, path.basename(archive));
  execFileSync(bsdtar(), ["-xf", archive, "-C", scratch, entry.exe.path, ...entry.licenses], {
    stdio: "inherit",
  });
  const exe = path.join(scratch, entry.exe.path);
  await expectDigest(exe, entry.exe.sha256, `${entry.name} ${entry.version} 的可执行文件`);
  if (entry.name === "solidcraft-cli") {
    const version = execFileSync(exe, ["--version"], { encoding: "utf8", windowsHide: true, timeout: 10_000 });
    if (version.trim() !== `solidcraft-cli ${entry.version}`) {
      throw new Error(`SolidCraft CLI 版本与发行清单不一致，应为 ${entry.version}`);
    }
  }
}

function stage(entry, triple, scratch) {
  const dest = path.join(BINARIES, `${entry.name}-${triple}.exe`);
  fs.copyFileSync(path.join(scratch, entry.exe.path), dest);
  const licenseDir = path.join(BINARIES, "licenses", entry.name);
  fs.rmSync(licenseDir, { recursive: true, force: true });
  fs.mkdirSync(licenseDir, { recursive: true });
  for (const license of entry.licenses) {
    fs.copyFileSync(path.join(scratch, license), path.join(licenseDir, path.basename(license)));
  }
  return dest;
}

async function main() {
  const triple = hostTriple();
  const entries = JSON.parse(fs.readFileSync(MANIFEST, "utf8"))[triple];
  if (!entries) throw new Error(`sidecars.json 没有 ${triple} 的构件`);

  const pin = entries.find((e) => e.name === "solidcraft-cli");
  const viewer = JSON.parse(fs.readFileSync(VIEWER, "utf8"));
  if (!pin || viewer.name !== pin.name || viewer.version !== pin.version || viewer.sha256 !== pin.exe.sha256) {
    throw new Error("查看器与桌面应用的 SolidCraft CLI 版本或摘要不一致");
  }

  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "sidecars-"));
  try {
    // 所有引擎均已核对后才替换旧构件，防止第二个包失败时留下混合版本。
    for (const entry of entries) await prepare(entry, scratch);
    fs.mkdirSync(BINARIES, { recursive: true });
    for (const entry of entries) {
      const dest = stage(entry, triple, scratch);
      const mb = (fs.statSync(dest).size / 1024 / 1024).toFixed(1);
      console.log(`${entry.name} ${entry.version}: ${path.relative(ROOT, dest)}（${mb} MB）`);
    }
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

await main();
