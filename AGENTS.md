# Working instructions

Instructions for coding agents and contributors working in this repository.

## Project

Spinbert is a local-first indoor cycling app for smart trainers: live trainer telemetry and control over Bluetooth FTMS, structured workouts, offline recording, ride analysis and FIT export. No account is needed for basic training.

| Path | Purpose |
| --- | --- |
| `crates/training-core/` | Independent Rust training logic and protocol decoding |
| `apps/desktop/` | React + TypeScript + Vite UI, generated IPC bindings and the Tauri 2 native host (`src-tauri/`) |
| `services/strava/` | Optional Strava integration service and offline contract tests |
| `site/` | Vercel config that forwards Strava OAuth callbacks and webhooks to the Strava service |
| `scripts/` | Repository checks, release and hardware diagnostics |
| `docs/` | Architecture, protocols, acceptance records and decisions |

Start with the [repository structure and code map](docs/repository-structure.md), the [architecture](docs/architecture.md) and the [glossary](GLOSSARY.md).

## Working rules

- Be candid about code quality. Keep changes narrow; do not overengineer.
- Reuse existing functions and repository patterns. Avoid duplicate logic, unnecessary helper functions, renaming, moving and unrelated refactoring.
- Ask concise clarifying questions when an answer affects the work; continue independent work while waiting.
- Preserve unrelated local work.
- Keep one ticket per change and one commit per ticket. Reproduce bugs with a failing test first where practical.
- Never commit credentials, `.env` files, signing keys, personal training records or device identifiers.
- Keep physical-device acceptance open until real hardware evidence exists. Build or simulator success is not hardware success.

## Planning

The maintainer tracks work privately. Ticket IDs such as TIW-123 appear in commits and docs. Report public bugs and devices through [GitHub issues](https://github.com/elfunkhauser/spinbert/issues). See the [roadmap](docs/roadmap.md) for stages and scope.

## Architectural constraints

- Rust `training-core` is independent of Tauri, React, OS Bluetooth APIs, cloud providers and brand names.
- Platform adapters handle Bluetooth discovery, connection, subscriptions, writes, permissions and lifecycle. Pure core logic consumes bytes/events and emits domain values/effects.
- Desktop and mobile use React + TypeScript + Vite + Tauri 2 with the same Rust core and Tauri commands. Do not substitute stacks without explaining the trade-off and obtaining approval.
- No cloud account for basic training. Vendor schemas and FIT/ZWO wire models stay in adapters.
- Begin with one core crate and modules. Extract crates/packages only for documented needs.
- Do not add Python infrastructure, AI, services or scaffolds speculatively.
- Technical/domain names are brand-independent. Branding belongs in product/distribution configuration.
- Follow the [implementation and review patterns](docs/architecture.md#implementation-and-review-patterns): one authoritative implementation of each domain rule, clear state ownership, reusable frontend hooks/helpers and focused files.

## Checks

From the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
node scripts/check-core-isolation.mjs
npm --prefix apps/desktop test
node --test services/strava/*.test.mjs
```

Regenerate IPC bindings with `cargo test -p training-desktop --locked generate_bindings`. Debug builds accept `--simulate` for a synthetic trainer; see the [desktop guide](apps/desktop/README.md).
