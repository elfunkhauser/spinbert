# ADR-003: Local-first and optional integrations

Status: **Accepted constraint from the project brief**. Date: 2026-10-06.

## Context

Training must remain useful without vendor subscriptions, hosted services or accounts.

## Decision

Connect/train/build workouts/save/analyze/export locally. SQLite is the preferred storage candidate, subject to library/durability review. Vendor integrations, backup and multi-device sync are optional adapters/services. Vendor schemas never become core types. No Python runtime on client devices; ML/LLM are late optional layers.

## Consequences

Basic use is offline. Optional confidential OAuth/webhook integrations may require a minimal relay; this does not make a cloud account a training prerequisite. Sync/encryption/conflict behavior remains a separate design gate, not an implicit benefit of SQLite.
