# Synthetic headless pipeline run

These fixtures are synthetic and exist only to exercise the TUI pipeline. The local mock LLM
returns canned routing, material-assignment, and SOP-authoring responses; it does not call an
external model or require credentials.

From the repository root:

1. Start the mock with `node apps/sop-tui/e2e/mock_llm.mjs`.
2. Start the orchestrator with its ingest dependencies enabled:

   ```sh
   apps/desktop-tauri/src-tauri/binaries/sop-orchestrator-x86_64-pc-windows-msvc.exe \
     --serve --port 8787 --auth-token local-e2e-token \
     --solidcraft-bin C:/path/to/solidcraft-cli.exe \
     --work-dir "$HOME/sop-tui-e2e-work" \
     --compiler-dir services/sop-compiler
   ```

3. Register the local mock and route each agent task to it:

   ```sh
   curl -fsS -X POST http://127.0.0.1:8787/api/v1/channels \
     -H 'Authorization: Bearer local-e2e-token' -H 'Content-Type: application/json' \
     -d '{"id":"synthetic-e2e","name":"Synthetic E2E","protocol":"openai-completions","baseUrl":"http://127.0.0.1:8788/v1","models":[{"id":"synthetic-mock","name":"Synthetic mock","contextWindow":8192,"maxTokens":2048}]}'
   curl -fsS -X PUT http://127.0.0.1:8787/api/v1/models/routing \
     -H 'Authorization: Bearer local-e2e-token' -H 'Content-Type: application/json' \
     -d '{"default":{"provider":"synthetic-e2e","model":"synthetic-mock"},"taskRoutes":{"routing":{"provider":"synthetic-e2e","model":"synthetic-mock"},"material_assign":{"provider":"synthetic-e2e","model":"synthetic-mock"},"step_author":{"provider":"synthetic-e2e","model":"synthetic-mock"},"step_chat":{"provider":"synthetic-e2e","model":"synthetic-mock"}}}'
   ```

4. Run the headless acceptance script:

   ```sh
   cargo run --release --manifest-path apps/sop-tui/Cargo.toml -- \
     --url http://127.0.0.1:8787 --token local-e2e-token \
     --pe 张工 --qe 李工 --script apps/sop-tui/e2e/pipeline.script
   ```

The synthetic BOM is an `.xls` workbook with two parts; the routing fixture references one part
and lets the agent suggest the other. The STEP fixture is a small SolidCraft-generated model.
The script accepts the suggestion, confirms the job, signs its only operation, and downloads the
release workbook to `apps/sop-tui/e2e/last_run.xlsx`. Capture stdout and stderr at
`apps/sop-tui/e2e/last_run.log`; neither runtime output file should be committed.
