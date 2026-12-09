import { createReadStream } from "node:fs";
import { readdir, stat } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

const contentTypes: Record<string, string> = {
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".svg": "image/svg+xml",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
};

function fixtures(): Plugin {
  const root = resolve(
    process.env.SOP_FIXTURE_DIR ?? fileURLToPath(new URL("./fixtures", import.meta.url)),
  );
  return {
    name: "sop-fixtures",
    configureServer(server) {
      server.middlewares.use("/fixtures", async (req, res) => {
        const notFound = () => {
          res.statusCode = 404;
          res.end();
        };
        if (req.method !== "GET" && req.method !== "HEAD") return notFound();
        const path = decodeURIComponent((req.url ?? "/").split("?")[0] ?? "/");
        try {
          if (path === "/pages/") {
            const names = (await readdir(resolve(root, "pages"))).filter((name) => name.endsWith(".json"));
            res.setHeader("Content-Type", contentTypes[".json"]!);
            res.end(JSON.stringify(names.sort()));
            return;
          }
          const file = resolve(root, `.${path}`);
          if (!file.startsWith(root + sep) || !(await stat(file)).isFile()) return notFound();
          res.setHeader("Content-Type", contentTypes[extname(file).toLowerCase()] ?? "application/octet-stream");
          createReadStream(file).pipe(res);
        } catch {
          notFound();
        }
      });
    },
  };
}

export default defineConfig({
  base: "./",
  plugins: [react(), tailwindcss(), fixtures()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  server: {
    host: "127.0.0.1",
    port: 5179,
    strictPort: true,
    proxy: { "/api": process.env.SOP_API ?? "http://127.0.0.1:5180" },
  },
  build: { outDir: "dist", emptyOutDir: true },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    // 整个工作台走完一条流程的测试，在全部文件并行时要 10–15 秒。
    testTimeout: 30_000,
  },
});
