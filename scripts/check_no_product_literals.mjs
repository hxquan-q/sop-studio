#!/usr/bin/env node
// 程序里不得出现具体机型：样本产品只在本地夹具和数据里。扫描所有受管文件
// （已跟踪和未忽略的新文件），跳过锁文件、二进制和本脚本。
import { execFileSync } from "node:child_process";
import fs from "node:fs";

const PATTERN = /\b(1149|1251)\b|ZX-\d|205536BM|SGR\.R\.104/;
const SKIP = [/(^|\/)(pnpm-lock\.yaml|Cargo\.lock)$/, /^scripts\/check_no_product_literals\.mjs$/];

const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "-z"], {
  encoding: "utf8",
  maxBuffer: 64 * 1024 * 1024,
})
  .split("\0")
  .filter((f) => f && !SKIP.some((re) => re.test(f)) && fs.existsSync(f));

const hits = [];
for (const file of files) {
  const bytes = fs.readFileSync(file);
  if (bytes.includes(0)) continue;
  bytes
    .toString("utf8")
    .split(/\r?\n/)
    .forEach((line, i) => {
      const m = PATTERN.exec(line);
      if (m) hits.push(`${file}:${i + 1}: ${m[0]}`);
    });
}

if (hits.length > 0) {
  console.error(`发现 ${hits.length} 处机型字面量：\n${hits.join("\n")}`);
  process.exit(1);
}
console.log(`已扫描 ${files.length} 个文件，未发现机型字面量。`);
