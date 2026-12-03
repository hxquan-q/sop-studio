// 把 TSX 样稿打包成 node 脚本并执行。依赖从 apps/web 解析，先在仓库根目录 pnpm install。
// 用法：node docs/design/agent-chat/src/run.mjs docs/design/agent-chat/src/build.tsx
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import fs from "node:fs";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const web = path.resolve(here, "../../../../apps/web");
const fromWeb = createRequire(path.join(web, "package.json"));
const fromVite = createRequire(fromWeb.resolve("vite"));
const { build } = await import(pathToFileURL(fromVite.resolve("esbuild")).href);

const entry = path.resolve(process.argv[2]);
const out = entry.replace(/\.tsx$/, ".out.mjs");
await build({
  entryPoints: [entry], outfile: out, bundle: true, platform: "node", format: "esm",
  jsx: "automatic", nodePaths: [path.join(web, "node_modules")],
  loader: { ".css": "empty" }, logLevel: "warning",
  banner: { js: "import { createRequire as __cr } from 'module'; const require = __cr(import.meta.url);" },
});
try {
  await import(pathToFileURL(out).href);
} finally {
  fs.rmSync(out, { force: true });
}
