# Maintaining Wobble

A guide for changing Wobble without being a programmer. It says what each part of the project is
for, and which files to open for the changes people ask for most.

If a word here is unfamiliar, the project glossary kept locally defines its vocabulary
exactly. It is short, and it will save you guessing.

## What Wobble is

Wobble tracks the people a team works with — who they are, how the team categorises them, and who
they know. Everything a team tracks lives inside one **Worksite**.

## The five views

Each view is two folders: the page under `src/routes/`, and its code under `src/lib/features/`.
The page folder is small. Almost everything you want is in the feature folder.

| View              | What it is for                                                                                        | Page                        | Code                              |
| ----------------- | ----------------------------------------------------------------------------------------------------- | --------------------------- | --------------------------------- |
| **Overview**      | The big picture: support at a glance, Committee coverage, top Agitations, and the Assessment Bullseye | `src/routes/overview/`      | `src/lib/features/overview/`      |
| **Workers**       | The roster table and the record you open from a row. The only place Worker information changes        | `src/routes/workers/`       | `src/lib/features/workers/`       |
| **Mapping**       | The Relationship map between Workers                                                                  | `src/routes/mapping/`       | `src/lib/features/mapping/`       |
| **Configuration** | What one Worksite is: its name, Attributes, Agitations and Languages, and deleting it                 | `src/routes/configuration/` | `src/lib/features/configuration/` |
| **Settings**      | Installation-wide preferences and data controls                                                       | `src/routes/settings/`      | `src/lib/features/settings/`      |

## How the code is arranged

`src/lib` has four parts, and one rule about which way they may point:

| Part               | What it holds                                | May use                   |
| ------------------ | -------------------------------------------- | ------------------------- |
| `shared/`          | Code more than one view needs                | nothing above it          |
| `features/<view>/` | One view's own code                          | `shared/`                 |
| `shell/`           | The frame around every page: sidebar, header | `shared/` and `features/` |
| `client/`          | Every call to the backend                    | `shared/`                 |

If you are unsure where something belongs, put it in the view that uses it. If two views use it,
it belongs in `shared/`.

Two things not to touch:

- `src/lib/components/ui/` is a vendored copy of a component library, kept exactly as its authors
  ship it. It is not ours.
- `contract/fixtures/responses.json` and `contract/vocabulary.json` hold the shared contract
  between Rust and TypeScript. `contract/fixtures/responses.json` is generated and verified by
  `crates/wobble-core/tests/core/contract_responses.rs` and decoded by
  `src/lib/contract/scenario-decode.spec.ts`, so update it together with the Rust code it describes.

The backend is the Rust crate `crates/wobble-core`; `crates/wobble-dev-shim` serves it over HTTP
for browser runs and the Playwright suites, and `src-tauri/` is the desktop shell. Large Rust
source files in `crates/wobble-core/src/` keep unit tests in sibling `*_tests.rs` / `tests.rs`
files, and integration tests live in three Cargo binaries: `tests/core.rs`, `tests/sync.rs`, and
`tests/storage.rs`.

## Recipes

Each recipe is: what you want → the files to open → what to change.

### 1. Add a field to a Worker

A Worker field has to be added everywhere that carries it. The steps below add a free-text field,
like Phone. Searching for `phone` shows the places in each file. Several of them are lists that
nothing checks for you: miss one and the app still builds, but the value is lost on a save, a merge
or a sync.

Saving it, in the Rust core:

1. **Request type:** `crates/wobble-core/src/service.rs`. Add the field to `WorkerUpdate`, marked
   `#[serde(default)]` so that unsaved drafts from before the field existed still open. Add it to the
   statement in `update_worker`.
2. **Validation:** `crates/wobble-core/src/serialization.rs`. Add it to `WorkerTextField`, which
   covers both the whole-record save and the single-field save. A format rule goes in
   `crates/wobble-core/src/worker_request.rs`.
3. **Database column and migration:** `crates/wobble-core/src/schema.rs`. Add the column after the
   last one in `CREATE TABLE workers`, with `DEFAULT ''`. Add a step to `MIGRATIONS` that adds it to
   older databases, raise `CURRENT_SCHEMA_VERSION` and add the old version to
   `UPGRADABLE_SCHEMA_VERSIONS` and to the versions named in the message in `refuse_unsupported`.
   Add the column to the insert statement in `crates/wobble-core/src/persistence/worker.rs`, and
   update [Data storage](../README.md#data-storage).
   - A test compares the table's SQL text in upgraded and new databases, so write the new line the
     way SQLite writes an added column: `, nickname TEXT NOT NULL DEFAULT '');` on its own line after
     `notes`, with no comma ending the `notes` line.
   - Some tests in `crates/wobble-core/src/schema_tests.rs` make an "old" database by relabelling a
     new one, and then fail with "duplicate column name". Drop the column in those tests; the
     migration is not wrong.
4. **Dataset assembly:** `crates/wobble-core/src/assembly.rs`. Add it to `Worker` and read it in
   `to_worker`. Columns are read by position, so `relationships` and everything after it moves up by
   one.
5. **Merging two Workers:** `crates/wobble-core/src/worker_merge.rs`, everywhere `phone` appears,
   and the field labels in `src/lib/features/workers/merge/merge-dialog.svelte`.

Showing and editing it, in TypeScript:

6. **Generated types:** run `npm run gen:types`. It rewrites
   `src/lib/client/generated/Worker.ts` and `src/lib/client/generated/WorkerUpdate.ts`; do not edit
   them by hand.
7. **Client decoding:** `src/lib/client/dataset-api.ts` passes each Worker through as sent, so a
   text field needs nothing there. `createWorker` in `src/lib/client/worker-writes-api.ts` has to
   send an empty value.
8. **Vocabulary:** `src/lib/domain-vocabulary.ts`. Add it to `workerTextFields`. `npm run check`
   then lists other places that build a Worker, such as
   `src/lib/features/workers/worker-update.ts`.
9. **Table column**, only if the table should show it:
   `src/lib/features/workers/data-table/columns/columns.ts`. Add the column's id to
   `workersColumnIds` in `src/lib/features/saved-views/saved-view-references.ts` and to
   `BUILTIN_WORKER_COLUMNS` in `crates/wobble-core/src/sync/canonicalize.rs`, or saved views drop it.
10. **Record panel:** `src/lib/features/workers/record-panel/record-panel-contact.svelte` is where
    Email and Phone are edited. Also extend `fieldKind` in
    `src/lib/features/workers/record-panel/record-panel-field.svelte` and `textFieldLabel` in
    `src/lib/features/workers/worker-edits.ts`. Its words go in `messages/en.json`
    and `messages/es-419.json`.

Getting it to other devices:

11. **Sync document:** `crates/wobble-core/src/sync/crdt.rs`. Add it to `RawWorker`, to the two
    places that read it back, to `seed_into` and to `upsert_worker`. An edit of an existing
    Worker uses `TABLES` in `crates/wobble-core/src/edits/record.rs` and `tell_worker` in
    `crates/wobble-core/src/edits/feed.rs`: add it to both.
12. **Capture:** `crates/wobble-core/src/sync/capture/hooks.rs`, in `worker_to_update`.
13. **Projection:** `crates/wobble-core/src/sync/canonicalize.rs`, which writes synced Workers back
    to the database. Add it to `CanonicalWorker`, `canonicalize`, `project_to_sqlite` and
    `project_workers_incremental`.
    In `canonicalize`, include the block that fills a surviving Worker's empty fields from the
    absorbed one (look for `w.phone.is_empty()`). The compiler does not flag it, and without it the
    value is lost when two devices merge the same pair in opposite directions.
14. **Two-device test:** `crates/wobble-core/tests/sync/edits.rs`. Add the field to the
    `update_worker` case, and add a row of its own for the single-field edit.

A whole-record save must contain every text field, so many existing Rust tests answer 400 until
their Worker bodies include the new one.

Then run `cargo test -p wobble-core --test core contract_responses::regenerate_responses_fixture -- --ignored`
to rewrite `contract/fixtures/responses.json`, and run `npm run verify`.
`contract/vocabulary.json` changes only for a field with a fixed set of choices.
A new route is needed only if the existing Worker routes cannot carry the field. CSV import does not
pick the field up by itself; see `src/lib/features/workers/contact-import/`.

### 2. Change an Assessment colour

The six Assessment colours are the `--assess-*` tokens, set in two files:

- `src/routes/styles/design-system.css` — the light and dark themes.
- `src/routes/styles/assessment-palette.css` — the colour-blind palette.

The `--assessment-*` tokens point at those, so they follow automatically, and so does the drawing
code in `src/lib/shared/workers/assessment.ts`. Change a token's value, never its name.

### 3. Add a default Attribute or Agitation

Open `src/lib/features/configuration/`. `attribute-draft.ts` and `attribute-validation.ts` hold
the rules for a new Attribute, and the editors beside them are the forms.

### 4. Add a view

A view is a folder under `src/routes/` for the page, and a folder under `src/lib/features/` for
its code. Add it to the sidebar's list in `src/lib/shell/navigation-rail.svelte`. A new view may use
`shared/`, never another view's folder.

### 5. Run the app and the tests

- `npx tauri dev` — start the desktop app.
- `npm test` — the fast TypeScript tests.
- `npm run test:rust` — format, clippy, and the Rust tests (including `contract_responses.rs` across the `core`, `sync`, and `storage` binaries).
- `npm run check` — the type check.
- `npm run lint` — formatting and style.
- `npm run test:e2e` — the four Playwright suites (`ui`, `regular`, `mapping`, `isolated`). All
  four build the SPA and drive the Rust core through the dev shim. `ui` gives each test its own
  in-memory database; the other three share a database file.

Always run `npm run verify` before calling a change done. It includes `lint`, `check` and `test`.

The fast loop while you work (timings from a 4-core machine; a warm laptop is similar):

- `npm run test:changed` (a few seconds) — only the unit specs affected by uncommitted changes.
  Add `-- --changed origin/main` style arguments to include committed work, or run one file with
  `npx vitest run path/to/file.spec.ts`.
- `npm run verify` — lint, check and the full unit run, plus Rust and the browser tests the
  changed paths call for (`npm run verify -- --dry-run` prints the plan first): the Playwright areas
  they belong to; `@smoke` for shared code; `@smoke` and the layout specs for the stylesheets
  (`src/routes/layout.css` and `src/routes/styles/`); and all of `ui` when its fixtures, scenarios, the dev
  shim or the client change, or for a `src/` file no area owns. Changes are counted from where the branch leaves
  `origin/main`, committed or not; without a common commit it stops and says how to fetch one.
- `npm run verify -- --leave-to-ci` — for a change that goes into a pull request, above all from a
  cloud machine: `lint`, `check` and the unit run here, and the Rust and browser tests it names are
  left to CI's required `rust` and `browser` jobs, which pick them by the same rules. The change is
  not done until the pull request's `verify` check is green. Without a pull request, or for Mac
  proof, leave the option out.
- `npm run test:e2e:smoke` — the `@smoke` subset of the browser tests.
- Git hooks: `pre-commit` formats and lints the staged files and runs the unit specs that import
  them (seconds); `pre-push` runs the leak checks, the whole-repo lint, `check` and the full unit
  run. It leaves the last three out when the newest `npm run verify` of exactly the pushed files
  passed them, with the same Node and installed packages; the leak checks, the commit email check
  and the guard scripts always run. The hook does not see a run that wrote its record elsewhere with
  `--out`. To run everything, delete `test-results/verify/`. Run `npm run test:e2e` (or leave it to the nightly run) for the full browser set.
- A fresh clone runs **no hooks** until `npm ci` or `npm install` has pointed git at `.githooks`.
- Commit identity: this repository is public, so author and committer emails must be GitHub noreply
  addresses. Set it in the clone (`git config user.email`, with the address from
  https://github.com/settings/emails). `pre-commit`, `pre-merge-commit`, `pre-push` and the CI
  `identity` job run `scripts/check-commit-identity.sh`. CI only sees commits that are already
  pushed, and so already public.
- CI: lint, types plus unit, and Rust run as parallel jobs behind one required `verify` check.
  The browser tests run in up to three Linux jobs (half of `regular`; the other half with
  `mapping` and `isolated`; `ui`), reported by one `browser` job that `verify` needs. They run only the affected
  areas unless the change touches dependencies, build or test config, the Rust core or shared
  test helpers. To run one job's share here:
  `node scripts/verify.mjs --e2e-only --part 1` (add `--full` for the whole merge set). The
  nightly run is on macOS and covers everything, including WebKit, so a Mac-only failure can show
  up a day after the merge.
- Fresh Linux machine: `scripts/linux-setup.sh` installs the system packages, `npm ci`, gitleaks
  and the Rust packages, and builds ahead for as long as its time budget allows. CI's Rust job
  takes the package list from it (`linux-setup.sh packages`). A cloud machine image runs the whole
  script once, from the folder above the clone, with
  `if [ -f Wobble/scripts/linux-setup.sh ]; then bash Wobble/scripts/linux-setup.sh || true; fi`.
  It turns debug information off for builds on that machine (`~/.cargo/config.toml`).
- Release smoke test: `.github/workflows/release-smoke.yml` builds the release app on macOS
  (`npx tauri build --bundles app`) and runs `scripts/smoke-release-app.sh`, which launches it and
  checks it stays up before quitting it. It is not a required check. Publishing, tagging, signing
  and notarization are not set up (issue 37 keeps that part for later).
- Denylist check: `.github/workflows/denylist.yml` runs `scripts/check-denylist-hashes.mjs` on every
  PR and push to main. It scans tracked files, their paths and the PR's commit metadata against
  hashes of the private denylist, which live only in the `DENYLIST_HASHES` Actions secret (never in
  the repo). Output is counts, paths and line numbers, never matched text. With no secret, and on
  fork and Dependabot PRs (they get no secrets), it passes with a notice. Keep the `pull_request`
  trigger; `pull_request_target` would hand the secret to fork code. Matching is on whole tokens,
  case, accents and punctuation ignored, so it is looser on spelling but not a substring search
  like the local pre-push check. To create or refresh the secret, on your own machine:
  `node scripts/make-denylist-hashes.mjs <denylist file> | gh secret set DENYLIST_HASHES --repo WobbleDev/Wobble`

### 6. Back up or restore the database

See **Data storage** and **Encrypted exports, restore and recovery** in [README.md](../README.md). That file is the
source; do not copy it here, because two copies drift.

### 7. Delete a Worksite

`src/lib/features/configuration/worksite-danger-zone.svelte` is the control, and
`src/lib/client/configuration-api.ts` sends the deletion. Deleting is a hard cascade — read
the local decision record on Worksite deletion before touching it.

### 8. Switch the Active Worksite

Three files: `src/lib/shell/navigation-rail.svelte` (the control),
`src/lib/client/worksite-api.ts` (the request), and `crates/wobble-core/src/persistence/worksite.rs`
(what the core does with it).

### 9. Add an action

1. Write `fn name(ctx: &Ctx, input: Input) -> Answer<Output>` in `crates/wobble-core/src/handlers/`.
2. Input and output derive `serde` and `ts-rs`; the input also has `deny_unknown_fields`.
3. Add one line to `actions` in `crates/wobble-core/src/actions.rs`: `read`, `save` for an edit to the
   Worksite, or `change` or `replace` (its comment says when). This decides what Sync does. The
   actions that must run while the app is locked, or that swap the database file, have kinds of
   their own there: `boot_read`, `unlock` and `swap`.
4. Run `npm run gen:types`, then call `core.name(input)` from `#lib/client/generated/core.ts`.

### 10. Save an edit

An edit to a Worksite is a `save` action, or `edits::save` around an older route. That opens the
one transaction, records every row the edit changes, tells Sync from the record and keeps it for
Undo. So the edit itself opens no transaction and never calls Sync. In debug and test builds,
changing a recorded table any other way fails with the table's name; `Exempt` in
`crates/wobble-core/src/edits/record.rs` lists what may.

A new kind of edit, one that writes to a table not recorded yet, must:

1. Add the table, with every column, to `TABLES` in the same file.
2. Add its branch in `crates/wobble-core/src/edits/feed.rs`: `tell_sync`, `tell` and
   `belongs_to_worker`. Until then a save that changes the table fails when Sync is on.

## Where to look when you are stuck

- The local project glossary — what the project's words mean.
- The local decision records — why things are the way they are. **Never edit these**; they are a record of
  decisions already made.
- `README.md` — running it, the database, and backups.
- `AGENTS.md` — the rules this codebase is built to.
- Each folder under `src/lib` has a short `README.md` of its own.
