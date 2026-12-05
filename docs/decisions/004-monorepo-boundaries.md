# ADR-004: Start with one training crate

Status: **Accepted for Stage 0 implementation**. Date: 2026-10-06. The owner approved the reviewed plan and explicitly requested Stage 0 implementation, with separate commits per ticket.

## Context

The suggested crates/packages tree could split an unbuilt product into many release boundaries.

## Decision

One `training-core` crate with modules and one desktop host. Add modules when used. BLE/storage/bindings start as host modules. Extract storage/shared TS bindings when mobile creates a second consumer; extract other crates only for independently useful APIs/dependencies or measured costs.

## Consequences

Lower scaffolding burden and simpler changes. Boundaries need import/dependency checks and careful public API design. This does not require `no_std`, a separate repository, microservices or a UI package. The Stage 0 contract/tooling issues review this before scaffolding.
