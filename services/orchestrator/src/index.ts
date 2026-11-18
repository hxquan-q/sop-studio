export * from "./guardrails";
export * from "./pose_loop";
export * from "./pi_worker";
export * from "./server";

import { buildOrchestratorServer } from "./server";

export const ORCHESTRATOR_VERSION = "0.1.0";

async function runCliIfMain() {
  const args = process.argv.slice(2);
  if (!args.includes("--serve")) {
    return;
  }
  const portIdx = args.indexOf("--port");
  const port = portIdx >= 0 ? Number(args[portIdx + 1]) : 3000;
  const tokenIdx = args.indexOf("--auth-token");
  const authToken = tokenIdx >= 0 ? args[tokenIdx + 1] : undefined;

  const app = await buildOrchestratorServer({ authToken });
  await app.listen({ host: "127.0.0.1", port });
}

void runCliIfMain();
