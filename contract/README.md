# Contract

Shared contract files between `crates/wobble-core` and the TypeScript frontend.

| File                         | What it is                                                                                      |
| ---------------------------- | ----------------------------------------------------------------------------------------------- |
| `vocabulary.json`            | Shared golden enums and defaults checked by both Rust and TypeScript.                           |
| `fixtures/workplace-v28.sql` | A synthetic database as a v28 build wrote it, loaded by the upgrade tests. Never regenerate it. |
