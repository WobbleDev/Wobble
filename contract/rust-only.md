# Rust-only expectations

These routes cannot be recorded through the Node handlers, so they are **not** in
`contract/fixtures/scenarios.json`. They are hand-authored here and are run by `cargo test`.
The Vitest route-table coverage check (`src/lib/contract/route-table.spec.ts`) treats the
endpoints listed here as covered.

## §6.14 DB refuses an unsupported schema → 500 `{message}`, no panic (C02)

Node cannot record this: the old Node runner lived at git tag `pre-tauri-node` and is gone, so
there is no Node request to replay. The Rust core's current schema version is 22 and it upgrades
versions 12 through 21 on open. In Rust, open a database with `schema_migrations.version` set to
an unsupported value (e.g. 3), then for each request below `handle()` returns 500 with a
non-empty `{message}` naming the schema version and never panics:

| Request             | Expected        |
| ------------------- | --------------- |
| `GET /api/settings` | 500 `{message}` |
| `GET /api/worksite` | 500 `{message}` |
| `GET /api/dataset`  | 500 `{message}` |
| `POST /api/workers` | 500 `{message}` |

These are the four steps the B02 Node scenario `database/non-v12-500` used to run; B04 moved the
expectation here.

## Diagnostics log: `GET /api/logs`

Node cannot record this: the diagnostics log is new with the Rust core. It is answered by
`App::handle` itself, before the boot state is consulted, so a locked or failed database can
still be diagnosed. `lines` is the newest lines of the rotating `wobble.log`, oldest first;
`available` is false when the app keeps no log.

A line is `<UTC timestamp> <INFO|WARN|ERROR> <event> [key=value ...]`. The only events are
`app_started` and `request` (a lifecycle route always, anything else when it answered 4xx or 5xx,
except the 423 a locked database gives every poll) and `auto_backup_failed`. A `request` line
carries the method, the route pattern (`/api/workers/:id`, or `unknown`), the status, the error
`code` and an id, and nothing else. Free text cannot be logged: see `crates/wobble-core/src/event_log.rs`,
and the `the_diagnostics_log_never_holds_names_emails_phone_numbers_notes_or_paths` test.

| Request                 | Expected                                        |
| ----------------------- | ----------------------------------------------- |
| `GET /api/logs`         | 200 `{available, lines}` with at most 200 lines |
| `GET /api/logs?lines=5` | 200 with the newest 5 lines                     |

## Automatic backup: `GET`/`PUT /api/auto-backup`, `POST /api/auto-backup/run`

Node cannot record these: the scheduled backup is new with the Rust core. The Rust handler tests
cover them end to end on an encrypted database file; the Settings e2e drives the controls.

The settings are stored in `app_settings` but are not in the typed registry, so `GET /api/settings`
never carries them. The page asks `POST /api/auto-backup/run` while the app is open and the core
decides whether a copy is due, so a restart or a second window never doubles up. Each copy is
`<database>.pre-auto-<yyyymmddThhmmss>.sqlite`, written like the manual export (verified and keyed),
and the newest three survive (`safety_copies::prune`). A copy that cannot be written is answered as
a 200 whose `autoBackup.failure` is `{at, code: "auto_backup_failed", message}`: fixed copy, no
path, no operating-system text. It is not retried on its own for an hour; `{force: true}` ignores
that, and the schedule.

| Request                                          | Expected                                                                                       |
| ------------------------------------------------ | ---------------------------------------------------------------------------------------------- |
| `GET /api/auto-backup`                           | 200 `{autoBackup}`; off, `daily`, no copy yet by default; `available: false` for `:memory:`    |
| `PUT /api/auto-backup` with `{enabled: true}`    | 200 `{autoBackup}` with `enabled: true`; nothing is written until a run                        |
| `PUT /api/auto-backup` with anything else        | 400 `{message}` for no key, an unknown key, a non-boolean `enabled` or a frequency not offered |
| `POST /api/auto-backup/run`                      | 200 `{autoBackup, ran}`; `ran` is true only when a copy was attempted                          |
| `POST /api/auto-backup/run` with `{force: true}` | 200; copies now, even when off or not due                                                      |

## `DELETE /api/settings` (ticket 01)

Node cannot record this: the route arrives with the v17 typed settings registry. It deletes
every `app_settings` row and returns the fresh defaults; Worksites, Workers and the Active
Worksite are untouched. The Rust handler tests cover it, and the settings e2e runs it end to end.

## §6.1 `POST /api/backup` (new, droppable) (F01 + D shim)

Node cannot record this: the route does not exist until F01, and the dev shim answers 501.

| Request                                          | Expected                                            |
| ------------------------------------------------ | --------------------------------------------------- |
| `POST /api/backup` with `{path}`                 | 200; copies the database to `path` (never moves it) |
| `POST /api/backup` with a missing/invalid `path` | 400 `{message}`                                     |
| `POST /api/backup` through `wobble-dev-shim`     | 501                                                 |

## Ticket 05 data controls: `GET /api/data-file`, `POST /api/restore`, `POST /api/erase`

Node cannot record these: they arrive with the Tauri data controls, and the dev shim serves them
from the Rust core. The Rust handler tests cover the validation failures, the safety copies and
the erase; the settings e2e drives Restore and Erase through the shim.

Every route-specific error carries a stable `code` beside `message` (ADR-0024). Settings
owns the copy for each code and keeps the core's message behind a Show details disclosure.
The shared malformed-body 400 (`"Request body must contain valid JSON."`) stays uncoded,
as it is on every route.

| Request                                       | Expected                                                                                                     |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `GET /api/data-file`                          | 200 `{path}` (absolute and canonical); 400 `{message, code: "data_file_no_path"}` for `:memory:`             |
| `POST /api/restore` with `{path}`             | 200 `{safetyCopyPath}`; the backup is swapped in, upgraded and the old data copied first                     |
| `POST /api/restore` with a bad file or path   | 400 `{message, code}`; 500 `{message, code: "restore_failed"}` with the safety copy path when the swap fails |
| `POST /api/erase` with `{confirm: "erase"}`   | 200 `{safetyCopyPath}`; every Worksite-scoped row is deleted, settings and schema kept                       |
| `POST /api/erase` with any other confirmation | 400 `{message, code: "erase_confirmation_required"}`                                                         |

The codes:

| Code                          | When                                                                           |
| ----------------------------- | ------------------------------------------------------------------------------ |
| `data_file_no_path`           | The open database is `:memory:`, so there is no file to show, restore or erase |
| `restore_path_required`       | The body has no non-blank string `path`                                        |
| `restore_unreadable`          | The chosen path cannot be read or canonicalized                                |
| `restore_not_a_file`          | The chosen path is a directory                                                 |
| `restore_current_file`        | The chosen file is the live database file                                      |
| `restore_not_sqlite`          | The chosen file cannot be opened as SQLite                                     |
| `restore_integrity`           | SQLite's integrity check does not return `ok`                                  |
| `restore_not_wobble`          | The file is SQLite but has no usable Wobble schema version                     |
| `restore_unsupported_schema`  | The backup's schema version is outside 12 through 22                           |
| `restore_failed`              | The safety copy could not be written, or the swap/upgrade failed               |
| `erase_confirmation_required` | `confirm` is not exactly `"erase"`                                             |
| `erase_failed`                | The safety copy could not be written, or the erase itself failed               |

## Saved views: `GET`/`POST /api/views`, `PUT`/`DELETE /api/views/[id]` (ticket 19)

Node cannot record these: they arrive with the v24 `saved_views` table. The Rust handler and
persistence tests cover them; the saved-views e2e drives them end to end.

A snapshot is `{version: 1, kind: "workers" | "mapping", workers | mapping}` and is read
strictly, on the way in and again on every read: an unsupported version, an unknown kind, an
unknown field (so no search, selection, Isolate, camera or manual position can be stored), a
mismatched body or a bad enum is refused (400 `invalid_view`) and nothing is written. Names are
trimmed, 1 to 80 characters and unique per Worksite regardless of case (409 `view_name_taken`).
Views live in a Worksite-scoped table that cascades with the Worksite; backup, restore and the
upgrade safety copy cover it as part of the database file, and restore refuses a database whose
stored views do not validate.

| Request                                   | Expected                                                                |
| ----------------------------------------- | ----------------------------------------------------------------------- |
| `GET /api/views`                          | 200 `{views}` by name; another Worksite's views never appear            |
| `POST /api/views` with `{name, snapshot}` | 201 `{view}`; 400 `invalid_view_name` or `invalid_view`; 409 name taken |
| `PUT /api/views/[id]` with `{snapshot}`   | 200 `{view}` (Update); 400 when the kind would change                   |
| `PUT /api/views/[id]` with `{name}`       | 200 `{view}` (Rename; the id is kept)                                   |
| `DELETE /api/views/[id]`                  | 200 `{viewId}`; 404 `view_not_found` when it is not in the Worksite     |

## Encrypted Worksite sync

The generated SyncCommand union names the actions on POST /api/sync. Link and unlink
are installation-wide. Enable, disable, invite, cancel, approve, decline, revoke, adopt,
localOnly and acknowledge operate on the selected Worksite. Join accepts the invitation
and explicit replacement consent. The required consent mode must match the decoded
invitation. Resubmit the same ticket to collect approval. ExportEvidence returns
signed Direct membership evidence in the ticket field. CheckEvidence accepts that
proof while active. Adopt requires the displayed branch and review token, which
expires when the Worksite document or membership changes. LocalOnly detaches
a paused copy under a new Worksite ID. Inspect decodes an invitation locally.
RenameDevice updates this computer’s display name. Configuration owns the
selected Worksite’s sync controls. Settings manages the Dropbox account.

SyncStatus includes named peers, reachability, safety numbers, and the open
invitation ticket until a request arrives. Treat these tickets as secrets and
keep status responses out of logs. Only a branch marked canAdopt can be confirmed.
Neither read returns Dropbox tokens or device private keys. The desktop emits
`wobble://sync-updated` with worksiteId and lifecycleState. Receipt and local write notifications use
`wobble://sync-delivery` for a status-only refresh. SyncStatus reports the confirmed
peer IDs, queue size, history gaps, setup state and optional Unix timestamps for
upload and group confirmation. The browser fixture requires
WOBBLE_SYNC_FIXTURE=1 and never opens a network transport.

The Rust-only reads `GET /api/sync/account` and `GET /api/sync/status` report
installation and Worksite state respectively. The frozen Node oracle predates these
routes. See `replay_sync_lifecycle_without_network` for local lifecycle coverage.
