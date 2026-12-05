# Architecture decisions

Accepted decisions reflect explicit product constraints, not tested implementations. Proposed decisions require review at their issue gate; creating issues does not approve them. Superseding an accepted constraint requires owner approval with trade-offs.

| ADR | Status | Decision |
| --- | --- | --- |
| [001](001-independent-rust-core.md) | Accepted constraint | Independent Rust core; platform hardware access outside core |
| [002](002-client-stacks.md) | Accepted constraint | Tauri desktop and Tauri 2 mobile, with Next.js as an optional web candidate |
| [003](003-local-first.md) | Accepted constraint | Account-free local training, optional cloud and adapters |
| [004](004-monorepo-boundaries.md) | Accepted for Stage 0 | One core crate initially; extraction driven by use |
| [005](005-workout-and-formats.md) | Accepted for domain implementation | Internal workout model + explicit lossy interchange adapters |
| [006](006-brand-and-license.md) | Accepted | Brand isolation and MIT license |
| [007](007-stage-0-tooling.md) | Accepted and validated for Stage 0 | Desktop BLE, IPC, type generation and Stage 0 tooling |
| [009](009-legacy-trainer-control.md) | Deferred implementation | Choose one legacy BLE adapter after donor and documentation review |

Keep ADRs short: context, decision, consequences, status and validation gate. No ADR changes the implementation phase authorization.
