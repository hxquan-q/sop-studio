export * from "./guardrails";
export * from "./pose_loop";
export * from "./pi_worker";
export * from "./server";

import path from "node:path";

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
  const solidcraftBin = argValue("--solidcraft-bin");
  const workDir = argValue("--work-dir");
  // Development runs the compiler from source through uv (`--compiler-dir services/sop-compiler`);
  // the desktop app passes its bundled `sop-cli` executable and template resource instead.
  const compilerDir = argValue("--compiler-dir");
  const sopCliBin = argValue("--sop-cli");
  const sopTemplate = argValue("--sop-template");
  const compiler = sopCliBin
    ? sopTemplate && { sopCli: [sopCliBin] as [string], templatePath: sopTemplate }
    : compilerDir && {
        sopCli: ["uv", "run", "--project", compilerDir, "python", "-m", "sop_cli"] as [string, ...string[]],
        templatePath: path.join(compilerDir, "templates", "sop_station.xlsx"),
      };
  // The import pipeline needs a compiler, solidcraft and a work dir; without them the server only accepts JSON jobs.
  const ingest = compiler && solidcraftBin && workDir ? { ...compiler, solidcraftBin, workDir } : undefined;

  const app = await buildOrchestratorServer({ authToken, ingest, dataDir: workDir });
  const address = await app.listen({ host: "127.0.0.1", port });
  // The desktop shell passes `--port 0` and reads the port the OS picked from this line.
  console.log(`${ORCHESTRATOR_NAME} listening on ${address}`);
}

void runCliIfMain();
