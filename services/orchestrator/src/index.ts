export * from "./guardrails";
export * from "./pose_loop";
export * from "./pi_worker";
export * from "./server";

import { buildOrchestratorServer } from "./server";

export const ORCHESTRATOR_VERSION = "0.1.0";
/// The line the desktop shell parses for the port when it starts this as a sidecar.
export const ORCHESTRATOR_NAME = "sop-orchestrator";

async function runCliIfMain() {
  const args = process.argv.slice(2);
  if (!args.includes("--serve")) {
    return;
  }
  const portIdx = args.indexOf("--port");
  const port = portIdx >= 0 ? Number(args[portIdx + 1]) : 3000;
  const tokenIdx = args.indexOf("--auth-token");
  const authToken = tokenIdx >= 0 ? args[tokenIdx + 1] : undefined;
  if (!authToken) {
    // Refuse to serve unauthenticated rather than silently downgrading: any local
    // process could otherwise call signoff/export. The desktop shell always passes one.
    console.error("sop-orchestrator --serve requires --auth-token <token>");
    process.exit(1);
  }

  const argValue = (flag: string) => {
    const idx = args.indexOf(flag);
    return idx >= 0 ? args[idx + 1] : undefined;
  };
  const compilerDir = argValue("--compiler-dir");
  const solidcraftBin = argValue("--solidcraft-bin");
  const workDir = argValue("--work-dir");
  // The import pipeline needs all three; without them the server only accepts JSON jobs.
  const ingest = compilerDir && solidcraftBin && workDir ? { compilerDir, solidcraftBin, workDir } : undefined;

  const app = await buildOrchestratorServer({ authToken, ingest });
  const address = await app.listen({ host: "127.0.0.1", port });
  // The desktop shell passes `--port 0` and reads the port the OS picked from this line.
  console.log(`${ORCHESTRATOR_NAME} listening on ${address}`);
}

void runCliIfMain();
