# Rust TUI Agent-Led Pipeline

The `apps/sop-tui` workflow advances automatically through agent-owned parsing, material suggestions, and per-operation SOP generation. Human-owned gates are import, routing acceptance, operation review/signoff, and release.

## Stages

| Stage | Owner | Acceptance |
| --- | --- | --- |
| Import | Human | `/import <stp> <bom> <routing> <product_code> <bom_version>` |
| AgentParse | Agent | BOM, routing, and STEP ingest stages complete |
| AgentAssign | Agent | Material suggestions are generated |
| HumanConfirmRouting | Human | Accept/reject suggestions, then `/confirm <job_id>` |
| AgentGenerate | Agent | SOP drafts stream for each operation |
| HumanReview | Human | Review, `/revise`, `/adopt`, and `/approve` per operation |
| Release | Human | `/release [out.xlsx]` exports and downloads the workbook |

`/assign accept <n|all>` and `/assign reject <n>` use one-based suggestion indexes. `/whoami <pe> <qe>` sets the signers; `/approve --clear <reason>` records a quality-flag clearance reason. Release remains subject to server-side blockers.

## Headless acceptance

`sop-tui --url <orchestrator-url> --token <token> --pe <name> --qe <name> --script <file>` runs one command per line, skipping blank lines and lines beginning with `#`. After each command it dispatches agent actions and drains in-flight work, up to 600 seconds. Any logged `[Error]` yields exit code 1. The acceptance flow is import → accept or reject material suggestions → confirm → review/sign off operations → release and save the XLSX.
