# ADR-001: Independent Rust training core

Status: **Accepted constraint from the project brief**. Date: 2026-10-06.

## Context

Desktop/mobile should reuse vendor-neutral parsing and training behavior; a useful standalone library is a long-term goal.

## Decision

Use Rust for domain/protocol/workout/metrics/training logic. OS discovery, connection, permissions, timing runtime and transport I/O live in platform adapters outside core. Core consumes explicit bytes/events/time and returns domain results/effects. No React/Tauri/React Native/SQL/cloud/brand dependency.

## Consequences

Pure tests and native reuse are feasible. Integration still needs scheduling, bindings and lifecycle engineering; Rust is not a bypass for OS background limits. Minimal reducer interfaces are designed before the Stage 0 implementation; do not create a universal transport framework.
