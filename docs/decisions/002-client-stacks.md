# ADR-002: Client ecosystems

Status: **Accepted constraint from the project brief**. Date: 2026-10-06.

**2026-11-23 update.** The owner superseded the mobile decision below and selected Tauri 2 for iOS and Android, reusing the React frontend, Rust core, and Tauri commands with phone-friendly layouts. Stage 4 remains outside the authorized implementation scope.

## Context

React/TypeScript knowledge sharing matters, while training screens must fit each device.

## Decision

Desktop first: React + TypeScript + Vite + Tauri. Mobile later: React Native + native Rust bindings, Swift/Kotlin as needed. Optional web: Next.js candidate after explicit scope. Do not use Next.js as the desktop shell or replace mobile with Tauri without approval.

## Consequences

Share domain contracts and appropriate state/client logic, not every UI component. Two native shells mean binding and release maintenance. Stage 4 validates an RN bridge under current architecture and physical-device lifecycle behavior before feature parity claims.
