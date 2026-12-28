# Wobble

A **worksite** is the top-level container, in the way a workspace works in Notion or Airtable. Every worker, attribute definition, and relationship belongs to one worksite. The project's vocabulary and recorded decisions are kept in local documentation.

## Views

The sidebar's **Views** are Overview, the Workers table, and Mapping. Configuration has a dedicated position in the sidebar footer.

### Mapping

The Mapping view draws a worksite's relationships as a network: one node per worker, sized by how many relationships they hold and coloured by assessment. The options panel beside it decides what that network shows.

- **Group by** partitions the workers into one region per value of a Single-Select attribute. It defaults to None, so a fresh map draws every worker ungrouped and grouping begins when such an attribute is chosen.
- **Sub-group by** adds an optional second partition nested inside the first, so every group's region holds one smaller region per value of a second Single-Select attribute. It defaults to None, so the flat map is what a team sees until they ask for more. Workers who left a question unanswered keep their place on the map, labelled after the question they left unanswered and drawn without an outline.
- **Filters** take workers off the map by assessment or by any attribute value. Filters and grouping are independent: clearing one leaves the other.

The toolbar offers **Grouped**, which arranges workers by the chosen grouping, and **Free**, which places them by their relationships. Once a worker is selected, **Isolate** focuses either layout on that worker and its first two degrees of neighbours: the worker and first degree stay solid, the second degree fades, and workers beyond it disappear. The chosen grouping stays in place.

Everything the options panel controls lives in the URL, so a shared link reopens the same map.

## Prerequisites

Wobble supports macOS for now. Install Node.js 22 (the version in `.nvmrc`), a Rust
toolchain, and the Xcode Command Line Tools (`xcode-select --install`). See the
[Tauri macOS prerequisites](https://v2.tauri.app/start/prerequisites/) for the
desktop build requirements.

## Commands

```sh
npx tauri dev     # run the desktop app (starts npm run dev for the frontend)
npm run dev       # frontend only, in a browser; no backend (see below)
npm run check     # svelte-check and TypeScript diagnostics
npm run lint      # prettier --check, eslint, and the knip dead-export guard
npm run format    # prettier --write
npm test          # vitest, single run
npm run test:rust # cargo fmt --check, clippy, and cargo test (the Rust core and the contract replay)
npm run test:mapping # focused Mapping unit + browser contract; build once, fresh DB, no retries
npm run test:e2e  # Playwright; builds the SPA and drives it through the dev shim
npm run build     # build the static SPA into build/
npx tauri build   # build the desktop app
npm run verify    # the final check: lint, check, test, plus Rust and browser tests as changes from origin/main call for (--dry-run, --base <ref>)
npm run preview:scenario -- <name> # open a prepared screen from e2e/scenarios/ (incl. settings-preferences; supports --density, --language, --theme, --reduced-motion, --text-size, --increase-contrast, --viewport, --check)
npm run check:app -- <check> # run a check from scripts/app-checks/ in the real app window
```

Run `npm ci` after cloning. It invokes `prepare`, which runs the Paraglide i18n
compile and SvelteKit sync steps, then configures `core.hooksPath` for the local Git
hooks. The generated `src/lib/paraglide` files are local build output and are not
committed.

The backend is the Rust core in `crates/wobble-core`, behind one request boundary. `npm run dev`
alone has no backend, so use `npx tauri dev` for day-to-day work. To use the UI in a browser
against the real core, build the SPA and start the dev shim:
`npm run build && WOBBLE_STATIC_DIR=build cargo run -p wobble-dev-shim`, then open
http://127.0.0.1:4173. To open just one prepared screen, use `npm run preview:scenario -- <name>`;
some scenarios start the Rust server themselves.

For unattended macOS packaging on this machine, use:

```sh
CI=true CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 npm run tauri -- build --ci
```

The `CI=true` environment flag makes Tauri skip Finder's cosmetic DMG positioning,
which can time out in an unattended session. The app and DMG still build; the disk
image uses the standard layout. This is the bundler's
[supported CI path](https://github.com/tauri-apps/tauri/blob/dev/crates/tauri-bundler/src/bundle/macos/dmg/mod.rs).

If `npm run dev` serves a blank page with a hydration error (`Cannot read properties of undefined (reading 'call')`), the Vite optimized-deps cache has gone stale. Clear it with `rm -rf node_modules/.vite` and restart, or start once with `vite dev --force`.

## Where do I find X

Changing a Worker's Assessment? Start with `npm run context -- workers.assessment`, which lists the files, screens, rules and tests.

Taking over unfinished work? Start with `npm run handoff`, which shows where the branch and its last checks stand.

| I want to change or find...                            | Look in                                                                                                          |
| ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------- |
| A page's route and its layout                          | `src/routes/<view>/` (global styles: `src/routes/layout.css` imports the per-area files in `src/routes/styles/`) |
| One view's code (Overview, Workers, Mapping, ...)      | `src/lib/features/<view>/` (each has a README; the biggest have subfolders)                                      |
| The Workers table (columns, filters, bulk actions)     | `src/lib/features/workers/data-table/`                                                                           |
| The Relationship map (layout, routing, labels, canvas) | `src/lib/features/mapping/` subfolders                                                                           |
| Overview card paging                                   | `src/lib/features/overview/paging/`                                                                              |
| Code two or more views use                             | `src/lib/shared/` (`text/`, `workers/`, `app/`, `ui/`)                                                           |
| The sidebar, header and boot sequence                  | `src/lib/shell/`                                                                                                 |
| Every call to the backend                              | `src/lib/client/` (generated types in `client/generated/`)                                                       |
| Test builders and fixtures used by unit specs          | `src/lib/testing/`                                                                                               |
| Translated text                                        | `messages/` (see its README) and `src/lib/i18n/`                                                                 |
| The backend (database, actions, migrations)            | `crates/wobble-core/src/` (`crates/wobble-dev-shim` serves it over HTTP)                                         |
| The desktop shell                                      | `src-tauri/`                                                                                                     |
| The contract between the app and the core              | `contract/` (see its README)                                                                                     |
| Browser end-to-end tests                               | `e2e/`                                                                                                           |
| Repo checks and helper scripts                         | `scripts/`                                                                                                       |
| How to add a field, a column, a setting                | `docs/MAINTAINING.md` (step-by-step recipes)                                                                     |

Layering rule: `shared/` imports nothing above it, a feature never imports another feature,
and `shell/` may use both. See `src/lib/README.md`. Keep a folder's README current when you move
or rename files in it.

### Local handoffs and temporary reports

Run `npm run scratch:clean -- --init` once per checkout to create the local, Git-ignored
folders. Put unread Markdown handoffs in `.scratch/inbox/`. Move one to `.scratch/active/`
when acknowledged, then to `.scratch/archive/` when the work is complete. Use
`.scratch/preserved/` for anything that should stay indefinitely. Moving documents is
manual. This inbox does not deliver messages to another checkout or cloud session.

`npm run scratch:clean` previews expiry without changing files. To remove expired files,
run `npm run scratch:clean -- --apply`. The nightly script does this automatically in
the main checkout. Only ordinary, visible
`.md` files directly in `archive/` expire after 14 days. In `overnight/`, only valid
`YYYY-MM-DD.md` reports expire after 30 days. Recent changes extend retention. Links,
subfolders, `flakes.md`, root `HANDOFF.md` and all other scratch locations are left alone.

## Data storage

The desktop app stores its data in
`~/Library/Application Support/com.wobble.desktop/workers.sqlite`. The dev shim (browser runs and
the Playwright suites) uses `.data/workers.sqlite` relative to the working directory; set
`WOBBLE_DB_PATH` to point it at a different file.

The app keeps its Worksites in the same database. Each Worksite owns its workers, attribute
definitions, and shared agitation and language lists. Attribute definitions and their dropdown
values live in `worker_attributes` and are saved from the Configuration page as one atomic set;
every Attribute records its value directly on the Worker in `worker_attribute_values`, so a Worker
holds one value or none in a Single-Select Attribute and several distinct values or none in a
Multi-Select one, and the values stay editable when an Attribute is renamed, reordered, or removed.
Values may nest beneath a parent value inside the same Attribute; each value has at most one parent,
and readings treat a selected parent as including its descendants. Agitations live in `agitations`
with per-worker assignments in `worker_agitations`, so one agitation is shared by every worker that
has it. Languages live in `languages` with per-worker assignments in `worker_languages`, so one
language is shared by every worker that has it. Notes are private to a worker and stored as JSON on
the worker row. A Worker draft (ADR-0023) lives in `worker_drafts`, one row per (Worksite, worker |
the `new` sentinel), deleted with its worker or Worksite.

Fresh databases use schema version 31 and start without a Worksite. Worksites and their default
Attributes are created explicitly, rather than as a side effect of opening the database. A new
Worksite seeds its Department and Role attributes as Single-Select and its Shifts attribute as
Multi-Select (Departamento and Puesto as Single-Select and Turnos as Multi-Select for the Spanish
template).
Attribute values are stored by stable id (ADR 0030), and each one has an abbreviation that is either
generated or edited (ADR 0046). App settings are typed key/value rows. The Worksite sync tables start
empty, with sync off.
The core opens version 31 and upgrades versions 28, 29 and 30 in place after the verified backup.
It refuses any other version and names the version it found. The upgrades from versions 12 through
27 are no longer in the app: open such a database with the build at commit `d7eaada` first, which
upgrades it to version 28.

### Unlocking and legacy conversion

Persistent databases use SQLCipher. Create a passphrase on first run and enter it at every
process launch. Wobble stores no recovery key or remembered credential. A forgotten passphrase
means losing access to the database and every backup protected by it. Accepted passphrase
characters, including leading and trailing spaces, are significant.

An existing supported plaintext database opens the conversion screen before application data
loads. Confirm a new passphrase to convert it. Wobble verifies encrypted live and recovery copies,
retains the original plaintext file through replacement and verified reopening, then removes the
displaced original. Earlier exports and filesystem remnants may still contain plaintext. Conversion
does not erase those copies. The receipt identifies the encrypted database and recovery file.

The desktop build keeps its database in
`~/Library/Application Support/com.wobble.desktop/workers.sqlite` on macOS. Settings shows the
actual path for the running installation. `WOBBLE_DB_PATH` selects a separate database for
local development and tests; never point a rehearsal at the installed beta's own database.
Window geometry is restored after unlock only when the decrypted Remember window preference
allows it. Remembering the window does not remember the passphrase.

### Experimental Worksite sync

Open **Configuration → Sync** for the current Worksite. Manage the Dropbox account
in **Settings → Privacy**. The schema v31 upgrade retires experimental v29 and v30 groups. Your local records and drafts stay on this device. Choose
a local copy or start a fresh group and invite teammates again. Check for
unshared changes on each device before replacing a copy.

Open the sync status in the header for pending changes and delivery times.
“Synced” requires confirmation from every other current device. Uploading to
Dropbox alone does not confirm delivery. A device without teammates waits.

If removals conflict, sharing pauses. You can keep editing locally. With Direct
Sync, exchange signed group proofs privately if you lost contact after a removal.
Review the group ID, devices and pending changes together. Resume only if you
want to share all pending changes with that group. To preserve edits separately,
choose **Keep a separate local copy**. A new group started from that copy
will include those edits.

### Encrypted exports, restore and recovery

**Settings → Backups → Export backup** writes an encrypted copy to the chosen path using the
installation's current passphrase. It leaves the live database in place. Save that passphrase:
changing it later does not change earlier exports or recovery copies.

**Restore…** asks for the selected backup's passphrase. For an existing plaintext backup, choose
the explicit legacy option instead. Supported source schema versions are 28 through 31. Wobble
verifies the source and its records, creates an encrypted pre-restore recovery copy beside the live
database, migrates an encrypted staging copy, replaces the live file and verifies reopening before
reporting success. The restored installation keeps its **current installation passphrase**; the
source backup's passphrase is used only to read that backup. The selected source file is never
changed, so a legacy plaintext source remains plaintext.

**Change passphrase** requires the current passphrase and confirmation of the new one. Its recovery
copy remains protected by the old passphrase until the new database successfully opens. If the
operation cannot finish, Wobble restores the old database and credential or keeps startup in
recovery. Earlier backups retain their original passphrases.

**Erase all data** requires the exact typed `erase` confirmation and first creates an encrypted
pre-erase recovery copy using the current passphrase. It deletes every Worksite and its scoped
records, retaining application settings and schema. It does not remove separate exports or earlier
recovery files. The receipt gives the actual recovery path, with Copy and native reveal actions.

Conversion, restore and passphrase changes use same-volume staging and a secret-free operation
marker. Startup settles interrupted operations before loading data. If recovery cannot establish a
consistent state, keep the database and its recovery artifacts together; do not delete the marker
or sidecars to force it open. For an interrupted passphrase change, try the previous passphrase.

Before a supported schema upgrade, Wobble verifies an encrypted pre-upgrade copy beside the
database. Upgrade and routine recovery copies use the passphrase current when created. Receipts
and filenames identify those files; there is no persistent backup-history registry. Keep the copies
until you are sure they are no longer needed, and remove them yourself afterward.

Stock `sqlite3` cannot read these encrypted files. Use Wobble's Export and Restore actions rather
than copying a running database or its WAL/SHM sidecars. Removing migration rows is not a rollback.
Older plaintext-only Wobble builds cannot open the encrypted database or its encrypted backups;
retain a separate pre-conversion legacy backup if you need to rehearse with an older build.

## Data volume

The bullseye is designed around a roughly fifty-worker worksite. The Workers table is virtualized, so it scrolls past that envelope rather than failing at it. The single-machine, single-file design bounds practical growth. No measured ceiling is claimed. The scale is meant to grow: a worksite should eventually hold thousands of workers, and this prototype is built for the small roster first. What strains first at that scale is the data path — the whole roster is loaded on every page — and the two visualizations, which draw every worker.

## Bundled Short form list sources

The generated Short forms draw on word shortenings and acronyms built from
O*NET 31.0 (CC BY 4.0), Wiktionary via kaikki.org (the derived file is
CC BY-SA 4.0) and Wikidata (CC0) by `scripts/abbreviation-lists/`, which also
writes the repo-root `NOTICE` with the full credits and license links. This is
not legal advice; get a legal check before any commercial distribution.

## Status

This is a prototype being grown into the real app. The Node server was removed; the last
commit that has it is tagged `pre-tauri-node`.
