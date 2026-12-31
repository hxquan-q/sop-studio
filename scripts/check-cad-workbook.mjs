import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const bom = fileURLToPath(new URL("fixtures/legacy-production-bom.xls", import.meta.url));

function checkFixture(file, length, sha256, label) {
  const stat = statSync(file, { throwIfNoEntry: false });
  if (!stat?.isFile() || stat.size !== length
      || createHash("sha256").update(readFileSync(file)).digest("hex") !== sha256) {
    throw new Error(`${label}不符，验收只使用文档指定的公开或合成样本。`);
  }
}

function main(args) {
  if (args.length !== 2) {
    throw new Error("用法：node scripts/check-cad-workbook.mjs <solidcraft-cli> <cylinder_twice.step>");
  }
  const [exe, step] = args.map((file) => resolve(file));
  checkFixture(step, 4733, "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870", "公开 STEP 样本");
  checkFixture(bom, 8704, "54d7136b0af0afb120e0fb959c138986c2c1d96f85e05ae23d3eae4a7f720bb3", "合成 .xls 样本");
  const sidecars = JSON.parse(readFileSync(new URL("sidecars.json", import.meta.url), "utf8"));
  const pinned = Object.values(sidecars).flat().find((entry) => entry.name === "solidcraft-cli")?.version;
  const version = spawnSync(exe, ["--version"], { encoding: "utf8", timeout: 10_000 });
  if (!pinned || version.status !== 0 || version.stdout?.trim() !== `solidcraft-cli ${pinned}`) {
    throw new Error(`不能启动固定版本的 SolidCraft CLI（${pinned ?? "见 scripts/sidecars.json"}）。`);
  }
  const result = spawnSync("cargo", [
    "test", "--locked", "-p", "sop-server", "--bin", "sop-viewer",
    "--test", "agent_render", "--test", "native_source_recovery",
    "--", "--ignored", "--test-threads=1", "native_", "preview_current_cad_question_from_existing_viewer_without_writes",
  ], {
    cwd: root,
    env: { ...process.env, SOLIDCRAFT_EXE: exe, SOP_TEST_CYLINDER_TWICE: step },
    stdio: "inherit",
  });
  if (result.error || result.status === null) {
    throw new Error("不能运行 cargo test，请检查 Rust 工具链。");
  }
  return result.status;
}

try {
  process.exitCode = main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
