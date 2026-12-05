# Training core

One Rust library, `training-core`, independent of the desktop shell.

Start with `domain`, `protocols`, and a minimal device/session reducer. Add workout, metrics, formats, and training modules when their milestones need them. Avoid empty speculative modules.

No Tauri, UI, OS BLE, SQLite connection, cloud client, vendor API, or product branding dependencies. Parsers accept bytes; stateful logic receives explicit events and time; effects describe work for adapters to perform. See [architecture](../../docs/architecture.md) and [repository strategy](../../docs/repository-structure.md).

From the repository root, `cargo test -p training-core --locked` builds/tests the core without compiling or initializing Tauri/Bluetooth. FTMS decoding and bounded record assembly are implemented in `ftms`; test fixtures come from the pinned protocol document. No placeholder domain functions.
