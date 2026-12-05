# ADR-007: Stage 0 desktop transport and bindings

Status: **Accepted on 2026-10-06 and validated for Stage 0 on 2026-10-08**.

## Context

The Rust/Tauri/React stack is accepted. Desktop BLE, IPC type generation and JS tooling need concrete choices before scaffolding. The core must remain independent and frontend models must not duplicate Rust definitions.

## Selection

- Direct host-owned `btleplug` for desktop BLE; normalize transport events before they reach `training-core`.
- Tauri invoke commands for requests and Tauri Channels for live snapshots. Use Tauri's existing Tokio runtime and bounded host scheduling.
- Rust host DTOs with Serde and stable `ts-rs` generation. One frontend bindings module owns command mapping and subscription lifecycle; generated types remain inside the desktop app initially.
- Stable Rust, Node 24 LTS and installed pnpm 11.19.0; one core crate and one desktop frontend. React hooks/state and semantic CSS tokens are sufficient for Stage 0.

## Alternatives and consequences

`bluest` remains a BLE fallback; a native Swift adapter is justified only by a demonstrated missing behavior. No parallel BLE implementation or generic plugin framework now.

Tauri Specta generates typed calls/events, but its Tauri 2 integration is currently prerelease. `ts-rs` keeps initial dependencies simpler and stable; it only generates DTO declarations. Command-name/argument mapping and actual JSON serialization still require contract tests. It does not provide runtime validation. Do not confuse type generation with a working IPC bridge.

Host-only dependencies preserve the standalone core. Mobile transport/bindings remain a separate Stage 4 gate. Library support tables and version checks do not prove hardware compatibility, OS minimums or a tested dependency graph.

## Validation gate

The [technical selection](../stage-0-technical-selection.md) records versions, primary sources, setup findings and concrete checks in issues #3, #6, #8, #11 and #12. The [Stage 0 follow-up](../stage-0-follow-up.md#stage-0-completion--2026-10-08) records the passing build and IPC checks and the packaged macOS D100 acceptance.
