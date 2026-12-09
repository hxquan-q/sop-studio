// Only for the optional native screenshot regression. Forward to the pinned CLI;
// simulate a stopped disk write after an otherwise successful screenshot.
import { spawn } from "node:child_process";
import { existsSync, statSync, truncateSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const native = spawn(join(dir, "engine-real"), process.argv.slice(2), {
  stdio: ["pipe", "pipe", "inherit"],
});
const screenshots = new Map();
const client = createInterface({ input: process.stdin });
client
  .on("line", (line) => {
    const request = JSON.parse(line);
    if (request.params?.name === "screenshot") {
      screenshots.set(request.id, request.params.arguments.path);
    }
    native.stdin.write(line + "\n");
  })
  .on("close", () => native.stdin.end());

for await (const line of createInterface({ input: native.stdout })) {
  const reply = JSON.parse(line);
  const path = screenshots.get(reply.id);
  screenshots.delete(reply.id);
  if (path && reply.result && !reply.result.isError) {
    const hold = join(dir, "hold-screenshot-reply");
    if (existsSync(hold)) {
      writeFileSync(join(dir, "screenshot-reply-held"), "");
      const deadline = Date.now() + 10_000;
      while (existsSync(hold)) {
        if (Date.now() >= deadline) throw new Error("Native screenshot fixture was not released");
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
    }
    const truncate = join(dir, "truncate-once");
    const omit = join(dir, "omit-once");
    if (existsSync(truncate)) {
      const { size } = statSync(path);
      if (size < 128) throw new Error("Native screenshot is unexpectedly small");
      truncateSync(path, Math.floor(size / 2));
      unlinkSync(truncate);
    } else if (existsSync(omit)) {
      unlinkSync(path);
      unlinkSync(omit);
    }
  }
  process.stdout.write(line + "\n");
}
client.close();
