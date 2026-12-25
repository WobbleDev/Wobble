# RFC Revision 4.0 — Two-Tier \$0 Worksite Collaboration (Dropbox API Always-Available Sync + Embedded Arti Tor Direct Sync)

- **Status:** Implemented (Spikes 0–4 Complete — Pending Live External Smoke Tests)
- **Target File:** `docs/rfc-worksite-sync-dropbox-arti.md`
- **Hard Budget Constraint:** \$0 recurring infrastructure cost (no paid relays, no VPS, no credit-card cloud buckets, no paid OAuth security audits)
- **Governance Model:** **No admins (equal peers)** — every authorized device in a Worksite holds equal authority to invite, approve, and revoke devices.
- **Scope:** `crates/wobble-core`, `crates/wobble-sync` (new), `src-tauri/`, `contract/`, `src/lib/client/`, `src/lib/shared/`, `src/lib/shell/`, `src/lib/features/settings/`, `messages/`
- **Guidance for Contributors & Agents:** Only **Section 1 (Hard Invariants)** and the locked Spike 0 findings in **Sections 3 and 8** are non-negotiable. Everything else is a suggested starting point—adjust wire formats or schema details if later spikes surface cleaner designs.

---

## Context & Product Goal

Wobble is a local-first desktop application for union organizing (supporting macOS for now) where each **Worksite** is the top-level container owning its workers, attribute definitions, relationships, `saved_views`, `committee_goal`, and shared agitations and languages lists. All application state lives locally in a passphrase-encrypted SQLCipher database (`~/Library/Application Support/com.wobble.desktop/workers.sqlite`).

Organizers need Wobble to act as an always-consistent source of truth across different networks (home Wi-Fi, mobile hotspots, coffee shops), while keeping setup hidden or foolproof for non-technical workers—at \$0 recurring cost.

### Two-Tier Per-Worksite Sync Arrangement

1. **Off (Local only):** Default for new Worksites. All data stays strictly on-device in `workers.sqlite`.
2. **Always-Available Sync (Recommended — Dropbox API):** Uses each organizer's free Dropbox account purely as a blind encrypted folder driven automatically over HTTPS via OAuth 2.0 PKCE, Shared Folders API, and `/files/list_folder/longpoll`. Organizers sign into Dropbox once in their browser; Wobble handles folder creation, sharing, mounting, syncing, pruning, and revocation invisibly—no Dropbox desktop app, no Finder windows, no folder picking, and \$0 unlimited scaling after Dropbox's free Production review.
3. **Direct Sync (Most Private — Embedded Arti Tor v3 Onion Services; Spike 0 Validated):** Pure-Rust Tor (`arti-client`, `tor-keymgr`, `tor-hsservice` pinned to `=0.49.0`) embedded inside `crates/wobble-sync`. Connects organizers across different networks at \$0, with zero cloud accounts, no Wobble-operated relays, full NAT/CGNAT traversal, and hidden IP addresses—requiring peers to overlap online (or mesh-bridge through a coworker) and accepting realistic background bootstrap/rendezvous latency (measured in Spike 0: 2.31 s warm bootstrap, 46.37 s cold HS descriptor publish, 11.08 s authorized connect→4 KiB echo, 582.4 ms median RTT).

---

## 1. Hard Invariants (Non-Negotiable)

Any implementation must uphold these boundaries:

1. **No Cloud Database, No Plaintext Off-Device, No Pre-Consent Traffic:** Raw `workers.sqlite` files and plaintext campaign records must never leave the device. Neither Dropbox nor the Tor network may ever see plaintext worker names, notes, assessments, Worksite titles, `committee_goal`, or decryption keys. No sync transport may transmit network packets before the `unlock` action succeeds or before explicit user consent. An organizer may explicitly link their installation-wide Dropbox account in Settings → Privacy after unlock (which exchanges OAuth PKCE tokens and reads Dropbox account identity only); no Worksite or Worker data is uploaded until a Worksite explicitly enables or joins Dropbox sync.
2. **Zero Stored Credentials Outside SQLCipher:** Wobble encrypts `workers.sqlite` with SQLCipher, requires the passphrase at every process launch, and stores no recovery key or remembered credential. All sync secrets (`Ed25519`/`X25519` device keys, Worksite epoch keys, Dropbox OAuth refresh tokens, and Arti v3 `.onion` service/client-auth keys) must live strictly inside `workers.sqlite`—never in plaintext config files, never in Arti's on-disk `ArtiNativeKeystore`, and never in an unlocked OS keychain. In-memory secret material must be wrapped in `zeroize::Zeroizing` and scrubbed explicitly before `AppHandle::exit(0)`.
3. **Single SQLCipher Connection & Post-Unlock Startup:** `crates/wobble-sync` must never open a second SQLCipher connection to `workers.sqlite` (preserving `replacement.rs`'s closed-connection guarantee during backup/restore/passphrase changes). All database reads and writes pass through `crates/wobble-core`'s single request boundary. Sync engines may only start after the `unlock` action succeeds.
4. **Per-Worksite Cryptographic Isolation (With Honest Dropbox Account Disclosure):** Multiple Worksites coexist in one `workers.sqlite` file. Each Worksite owns an independent CRDT document, encryption key hierarchy, Dropbox shared folder, and Arti v3 `.onion` identity so campaign contents and keys are never shared across Worksites. _Metadata disclosure:_ Because `sync_dropbox_account` stores one app-wide Dropbox `dbid` per Mac, Dropbox can observe that the same Dropbox account participates in multiple Dropbox-synced Worksites on that machine.
5. **Equal Peers ("No Admins"):** Every authorized device in a Worksite has equal authority to invite, approve, and revoke peers. Neither the crypto layer nor the UI introduces an Admin/Member role split (which also matches Dropbox's flat `"acl_update_policy": {".tag": "editors"}` model honestly).
6. **Local-Only Data Never Syncs & Trigger Safety:**
   - `worker_drafts` (ADR-0023: one row per `(Worksite, worker | 'new')`, deleted with its worker or Worksite) must never leave the device and must never be silently overwritten by incoming remote deltas. Projection writes to `workers` must use targeted `UPDATE` / `INSERT` statements—never `INSERT OR REPLACE`, which trips `worker_drafts_cascade_worker` and destroys unsaved local drafts.
   - `app_settings` (typed key/value registry holding Theme, Density, Remember window preference, etc.) remain strictly local to each installation.
7. **Passphrase Independence:** Each organizer keeps their own local SQLCipher passphrase. Sync exchanges encrypted Worksite deltas—never local database passphrases.
8. **Deterministic Post-Merge Canonicalization (Zero Read-Time 500s):** Every remote CRDT merge must pass through a deterministic canonicalization pass in `crates/wobble-core` before committing to SQLite so every Rust read-time validator (`assembly.rs`, `serialization.rs`, `attribute.rs`, `store_validation.rs`) is guaranteed to succeed. A concurrent CRDT merge must never 500-brick `loadDataset`, passphrase rotation, or restore.
9. **Hardened Revocation, Compression Caps & Non-Grindable Conflict Resolution:**
   - Every `KeyRotationEnvelope` carries `epoch_id = BLAKE3(KeyRotationEnvelope)` and `prev_epoch_id` strictly as content-addressed parent pointers (never as tie-breakers), signs all per-recipient sealed boxes, and encrypts `member_registry` and `revocation_cutoff_frontier` under `epoch_key[n + 1]`.
   - Enforce streaming zstd `max_decompressed_bytes` caps (2 MiB per delta / 64 MiB per snapshot) and pre-download file-size limits to block zip-bombs and OOM crashes.
   - Benign concurrent rotations (no branch revokes another branch's signer) are merged by one elected device; mutual or cross-branch revocation, or one signer with two branches, halts into `lifecycle_state = 'peer_conflict_halted'` and requires out-of-band confirmation (§4.3).
10. **Safe Lifecycle Integration (`Export backup`, `Restore…`, `Change passphrase`, `deleteWorksite`, `Erase all data`, `QuitGate`, Diagnostics Log):**
    - **Freelist-safe export stripping:** `Export backup`, `.pre-auto-*`, and `.pre-erase-*` copies carry no keys, credentials or transport state (§6), with `PRAGMA secure_delete = ON` + `VACUUM` on the staging copy.
    - **Passphrase rotation preserves sync state:** `OpenDatabase::rotate` (`.pre-rotation-*.sqlite` recovery copies) must retain all sync tables so rollback restores live sync cleanly.
    - **Crash-safe `Restore…`:** As defense-in-depth, sync sanitization on `Restore…` executes inside `replacement::prepare()` on the `stage` file before `dst_hash` is computed, deletes `arti-state/`, and places restored synced Worksites into an explicit `disconnected_after_restore` (local-only) state.
    - **Safe local `deleteWorksite`:** Deleting a Worksite locally must quiesce its sync engine, never delete or unshare the Dropbox folder for coworkers, and delete `arti-state/` if it was the last Direct Sync Worksite.
    - **Deadlock-free `QuitGate` & `Erase all data`:** Acquire the `SyncCoordinator` quiesce barrier before locking `Mutex<App>`. Place the idempotent (`AtomicBool`-guarded) 2–3 s bounded flush + secret scrub inside `TauriHost::exit()` (off the UI thread) so `QuitGate`'s 5 s hung-page timeout cannot bypass it, and mark `exit_app` as `#[tauri::command(async)]`. `Erase all data` quiesces sync, deletes `arti-state/`, writes the stripped pre-erase recovery copy, and wipes all Worksite and `sync_*` tables.
    - **Diagnostics Log Hygiene:** Wobble's diagnostics log (`Open log folder` / `Copy recent logs`) must emit only PII-safe `EventLog` `Field` entries and never log passphrases, key material, Dropbox tokens, `.onion` keys, invite bootstrap secrets, or plaintext worker records.
11. **Crate, Contract, Layering & i18n Boundaries:**
    - Keep `crates/wobble-core` pure, synchronous, and deterministic so `crates/wobble-dev-shim`, Playwright E2E tests, and `contract/` replay tests stay fast and network-free.
    - Isolate all async networking (`reqwest` on `rustls`, `arti-client` pinned to `=0.49.0`) in `crates/wobble-sync` wired into `src-tauri/`, passing `deny.toml` (`cargo deny check advisories bans sources`) without breaking `Cargo.toml`'s `rusqlite = "0.43"` SQLCipher build.
    - Define all sync commands/events in `contract/` (generated client types in `src/lib/client/generated/`), obey the frontend layering rule (`src/lib/shared/` imports nothing above it, features never import each other, `src/lib/shell/` may use both), and route all user-facing copy through Paraglide (`messages/` and `src/lib/i18n/`).

---

## 2. Architecture, Runtime Concurrency & Lifecycle

```text
src-tauri/                  # Wires wobble-core + wobble-sync + QuitGate/TauriHost::exit + Tauri IPC
crates/
├── wobble-core/            # Pure synchronous Rust: SQLCipher, schema v31, explicit CRDT mutations,
│                           # canonicalization pass, envelope seal/open, projection
├── wobble-sync/            # Async Tokio runtime: SyncTransport trait, DropboxApiTransport,
│                           # ArtiTransport (isolated =0.49.0 adapter), coordinator, bounded queues
└── wobble-dev-shim/        # Unchanged HTTP shim over wobble-core for browser dev & Playwright E2E
```

### Explicit Domain Mutations (No Generic SQL Diffs)

Every write handler (the `save` actions in `actions.rs`) must emit explicit semantic domain mutations into the Worksite's CRDT document inside the same SQLite transaction that updates local tables and writes the encrypted envelope to `sync_outbox`.

### Concurrency, Quiescing & Exit Path

- **Host Quiesce List:** Every destructive or lifecycle operation—`Restore…`, `Change passphrase`, `deleteWorksite`, `Erase all data`, and `QuitGate` / `TauriHost::exit()`—acquires the async `SyncCoordinator` quiesce barrier first, and only then locks `Mutex<App>`.
- **Unified `TauriHost::exit()` Flush & Scrub:** Put the idempotent (`AtomicBool`-guarded) 2–3 s bounded outbox flush + in-memory secret scrub inside `TauriHost::exit()` running off the UI thread, and mark `exit_app` as `#[tauri::command(async)]`. Both normal quit and `QuitGate`'s 5 s hung-page fallback execute the exact same cleanup without freezing macOS UI or deadlocking `Mutex<App>`.
- **Subscribe-Before-Fetch & Verify-Before-Commit:** Start live listeners (`longpoll` or Arti inbound handler) before catch-up fetch. Never record `EnvelopeId` in `sync_envelopes_seen` until pre-download size checks, AEAD decryption, streaming zstd decompression within caps, `Ed25519` author verification, canonicalization, and atomic SQLite commit succeed. Bound all in-memory dedup and out-of-order parent queues.

---

## 3. Two-Tier \$0 Cross-Network Transport Layer (`crates/wobble-sync`)

Both transports use the shared `SyncTransport` trait (`publish`, `fetch_unseen`, `subscribe`, `fetch_rotations_since`, `delete_pruned_deltas`) carrying identical immutable, content-addressed `.wbld` envelopes.

After successful unlock, the coordinator starts one task per active, configured Worksite. The shell obtains the public app key from `WOBBLE_DROPBOX_CLIENT_ID` at build time. Without that key or a linked account it starts no Dropbox worker. `Host::with_db` borrows the one unlocked connection synchronously. Quiescing cancels and drains listeners before the shell takes its request lock. Quit allows 2.2 seconds for shutdown and flush, then drops the open database and credential within a 2.7-second overall budget.

### 3.1 Tier 1 (Primary Daily): `DropboxApiTransport` — Always-Available Sync (\$0)

Uses each organizer's free Dropbox Basic account as a blind encrypted shared folder driven 100% over HTTPS (`reqwest` + `rustls`). Organizers never install the Dropbox desktop app or touch Finder.

- **Hardened OAuth 2.0 PKCE Loopback (Locked from Spike 0 — Fixed Port Pool):**
  - Dropbox rejects wildcard (`127.0.0.1:*`) and dynamic ephemeral (`127.0.0.1:0`) redirect URIs with HTTP 400 `Invalid redirect_uri`. Pre-register a fixed loopback port pool in the Dropbox App Console: **`http://127.0.0.1:53682/callback` through `http://127.0.0.1:53691/callback`**, and bind strictly to the first free port on `127.0.0.1` (never `0.0.0.0`, never a custom macOS URL scheme).
  - Enforce PKCE S256, verify a 256-bit CSRF state token in constant time, reject unexpected paths/states, shut down the loopback listener immediately after one valid callback (or 5-minute timeout), and validate in Rust that the URL handed to macOS `open` strictly starts with `https://www.dropbox.com/oauth2/authorize?` (preserving `tauri.conf.json`'s strict IPC-only CSP).
  - Request `token_access_type=offline`; store the non-expiring refresh token and `account_id` (`dbid:...`) encrypted inside `workers.sqlite`. Third-party API apps do not count against Dropbox Basic's 3-device limit.
- **Namespace-Addressed Folders (`Dropbox-API-Path-Root` — Locked from Spike 0):**
  - Address every shared Worksite folder by namespace ID via **`Dropbox-API-Path-Root: {".tag": "namespace_id", "namespace_id": "<shared_folder_id>"}`** on all file operations (list, upload, download, delete, longpoll).
  - This eliminates path breakage when `/2/sharing/mount_folder` mounts at a joiner's Dropbox root, works identically across Personal Basic and Business/Team Spaces, and remains unbroken even if a user moves or renames the folder in Dropbox web.
- **Scope & Early Production Review (\$0 Forever):** Because Dropbox prohibits read/write sharing inside sandboxed App Folders (and rejects `Dropbox-API-Path-Root` on App Folder apps), Wobble requests **Full Dropbox** scope (explained clearly in-app before opening the browser). Development mode supports up to 500 linked accounts (2-week review window triggers at 50). Apply for Dropbox Production Status during Spike 2 / pre-beta (supplying privacy policy + screencast + Full Dropbox justification) so an active organizing drive never hits `400 user limit reached`.
- **Automated Folder Lifecycle & Flat Equal-Peer ACLs:**
  - **Enable Sync:** Calls `/2/sharing/share_folder` with **`"acl_update_policy": {".tag": "editors"}`** (locked from Spike 0, matching Wobble's equal-peer model so any peer can add or revoke members) to create `/Wobble Sync/<worksite_tag[0]>` and uploads the initial encrypted snapshot.
  - **Invite & Auto-Mount:** Inviting peer adds the coworker via `/2/sharing/add_folder_member` (`quiet: true`, defaulting to Dropbox email with opaque `dbid:...` as an explicit privacy fallback). Joining coworker's Wobble calls `/2/sharing/list_mountable_folders` + `/2/sharing/mount_folder` automatically. If `list_mountable_folders` is empty, surface an explicit signed-in email mismatch hint.
  - **Cancel/Decline/Expiry Cleanup:** Because an unapproved invitee temporarily holds read/write folder access once `add_folder_member` runs, Wobble must auto-call `/2/sharing/remove_folder_member` whenever a pending invite is cancelled, declined, or expires.
  - **Live & Offline Sync:** Debounce saves (1–2 s), upload immutable `<envelope_id>.wbld` files via `/2/files/upload`, pull unseen files via `/2/files/list_folder/continue`, and watch live via `/2/files/list_folder/longpoll`. Allow 150 seconds per watch for a 30-second poll plus up to 90 seconds of jitter. Honor the returned `backoff` before polling again. Retry ordinary failures from the saved cursor with exponential backoff and jitter capped at 60 seconds.
- **Owner-Safe 4-Step Revocation Folder Rotation:**
  Because Dropbox never allows an editor to call `remove_folder_member` on the original folder owner, revocation executes in this order so revoking any peer—including the original creator—never deadlocks:
  1. Create a fresh shared folder `/Wobble Sync/<worksite_tag[n+1]>` (`"acl_update_policy": {".tag": "editors"}`), add all remaining active peers (`quiet: true`), and wait for confirmation.
  2. Upload both the full epoch `n + 1` snapshot and the signed `KeyRotationEnvelope` into the new epoch `n + 1` folder and verify both uploads succeed.
  3. Attempt `/2/sharing/remove_folder_member` (`leave_a_copy: false`) for the revoked peer on old folder `n` (polling `check_remove_member_job_status` if async). Treat `member_error/not_a_member` as success here and in invite cleanup. Accept `folder_owner` or `no_permission` only after `list_folder_members` confirms the revoked account owns the old folder.
  4. Write the signed `KeyRotationEnvelope` into old folder `n` as well so online/returning peers watching folder `n` can discover the new folder. Drain readable deltas through the last page before switching and queue a full snapshot on the new folder. A merged rotation removes the union of revoked accounts from both branches before publishing the merge.
- **2 GB Basic Quota Garbage Collection & Integrity Guards:**
  - Check each file's size in Dropbox `list_folder` metadata before downloading (reject files exceeding the encrypted cap for deltas/snapshots).
  - Flush local edits before signing an acknowledgement. Once all active peers cover `F_ack`, every device compacts its own copy, and the longest-standing active device alone publishes the replacement snapshot, which names the files it replaces, then deletes compacted deltas, superseded snapshots and obsolete acknowledgements via `/2/files/delete_batch`. While that device is away the files stay; no other device steps in. A deleted change or snapshot that none named was not cleaned up: each device that had read it publishes a snapshot.
  - Joiner, rotation, repair and GC snapshots retain all history since `last_compacted_frontier` so concurrent offline edits can merge. A device that applies, after someone joined, a change sent before the join publishes a snapshot, because the joiner cannot open that change.
  - Handle `email_unverified` with a one-click retry prompt, `too_many_write_operations` / `429` with exponential backoff + jitter honoring `Retry-After`, and cursor `reset` by re-uploading a fresh full snapshot from local state.
- **SSRF Defense:** Hardcode and allowlist only official Dropbox API domains (`api.dropboxapi.com`, `content.dropboxapi.com`, `notify.dropboxapi.com`) over HTTPS.
- **Privacy Caveat (Shown Before Enabling & Before Joining):** Dropbox cannot read any campaign records or Worksite titles, but Dropbox knows which Dropbox accounts share each folder (including if one account joins multiple Worksites), upload timestamps, and connecting IP addresses.

### 3.2 Tier 2 (Most Private): `ArtiTransport` — Direct Sync via Embedded Tor (\$0; Spike 0 Validated)

Uses the Tor Project's pure-Rust `arti-client`, `tor-keymgr`, and `tor-hsservice` embedded directly in `crates/wobble-sync`—zero cloud accounts, no Wobble-operated relays, zero port forwarding, \$0 forever.

- **Exact Version Pinning & Adapter Isolation (Locked from Spike 0):**
  - Pin **`arti-client = "=0.49.0"`**, **`tor-keymgr = "=0.49.0"`**, and **`tor-hsservice = "=0.49.0"`** behind an isolated adapter module in `crates/wobble-sync` to contain the three `__is_experimental` features required (`ephemeral-keystore`, `restricted-discovery`, `experimental-api`) and their experimental `TorClient` methods (`launch_onion_service_with_hsid`, `insert_service_discovery_key`, `get_service_discovery_key`, `remove_service_discovery_key`).
  - Document and apply the approved `deny.toml` ignore entry for **`RUSTSEC-2023-0071`** (`rsa 0.9.10`, pinned `^0.9` by `tor-llcrypto`, `tor-key-forge`, and `ssh-key-fork-arti`): Tor uses `rsa 0.9` strictly for legacy Tor RSA-1024 directory/relay verification—zero RSA decryption of Wobble or Tor v3 secrets ever occurs.
- **In-Memory Ephemeral Keystore (Zero Plaintext Keys on Disk — Spike 0 Validated):**
  - Configure `ArtiKeystoreKind::Ephemeral` (`ArtiEphemeralKeystore`)—never Arti's default `ArtiNativeKeystore`.
  - Inject persisted `Ed25519` onion keys (`HsIdKeypair`) via `TorClient::launch_onion_service_with_hsid` and persisted `X25519` client discovery keys (`HsClientDescEncSecretKey`) via `TorClient::insert_service_discovery_key` strictly from memory (`workers.sqlite`), keeping stable `.onion` addresses across restarts with zero key files or secret bytes written to `arti-state/`.
- **Opaque `HsNickname` & Clean Reactor Drop (Locked from Spike 0):**
  - Because Arti creates `arti-state/state/hss/<HsNickname>/` and `state/hss/<HsNickname>.lock` on disk, store a freshly generated **opaque random slug** in `sync_worksite_state.arti_hs_nickname` inside `workers.sqlite`—**never** the Worksite title or raw `worksite_id`.
  - Require clean reactor/runtime drop before restarting an `HsNickname` so `state/hss/<nick>.lock` releases without `StateDirectoryInaccessible(AlreadyLocked)`.
- **Tor v3 Client Authorization & `reconfigure()` IPT Caveat (Locked from Spike 0):**
  - Publish each Worksite's v3 `.onion` descriptor encrypted with `RestrictedDiscoveryConfig` (`StaticKeyProvider`) listing active peers' `X25519` public keys.
  - **Revocation behavior (`reconfigure()` IPT caveat):** On peer revocation, call `RunningOnionService::reconfigure()` immediately to republish the descriptor without the revoked peer (blocking fresh descriptor lookups within seconds; verified in Spike 0 at 7.33 s), **rotate the `.onion` address on epoch advance** to sever any cached introduction points (`reconfigure()` does not rotate already-established introduction points), and enforce Wobble's epoch AEAD + `Ed25519` author verification as the hard access boundary.
  - Returning peers learn rotated addresses from signed changes over remaining authorized connections. A partition with no reachable peer requires out-of-band contact.
- **One bounded rendezvous protocol** in `arti/protocol.rs` handles both live updates and catch-up. A coordinator owns one lazy Tor client across Worksites and quiesce cycles. Each active Worksite runs its own service. Quiescing drops streams and services and waits for nickname locks. Removing the last Direct enrollment, restoring or erasing purges the cache.
  - Read frame lengths before allocation and cap each message by kind. Peers prove their identity over fresh challenges, exchange missing rotations and check membership again. Each direction exchanges a Loro version vector, sends only missing operations or a snapshot when history is unavailable, and checks the resulting vector before confirming delivery. Outbox entries retain offline recipients. Connected streams repeat the exchange at short intervals.
  - A ticket authorizes temporary discovery. The issuing device stores the authenticated request and a durable encrypted approval until receipt. `sync_join_attempts` holds the request nonce, requested replacement target and private Direct keys inside SQLCipher across restarts. The joiner presents the same ticket to check approval.
- **Non-Blocking Startup UX & Realistic Latency Copy:**
  - Unlocking `workers.sqlite` drops the organizer straight into their local Worksite immediately so offline access is never stalled.
  - Arti starts asynchronously for active Direct groups after unlock or creation. Explicit Direct join also requires Tor. A cold descriptor publication can take tens of seconds.
- **Tor Guard-State Persistence & Full Cleanup:**
  - Persist Arti's non-secret guard/consensus cache (~11.2 MB `cache/dir.sqlite3` + `cache/dir_blobs/` + `state/state/` + `state/hss/<opaque_slug>/`) under `~/Library/Application Support/com.wobble.desktop/arti-state/` only after Direct Sync is enabled on at least one Worksite. Disclose upfront that `arti-state/`'s presence on disk indicates Direct Sync is enabled on that Mac.
  - Delete `arti-state/` immediately on `Erase all data`, `Restore…`, disabling Direct Sync on the last Direct-Sync Worksite, and `deleteWorksite` when it removes the last Direct-Sync Worksite.
- **Strict Validation:** Parse peer addresses strictly as valid 56-character v3 `.onion` hostnames—never accept clearnet hostnames or IP literals.

### 3.3 Per-Device Consent on Mode Transitions

Switching a Worksite between Direct Sync and Always-Available Sync never silently starts a new transport on coworkers' devices; every device must explicitly review the privacy note and opt in locally before sending Dropbox or Tor traffic.

---

## 4. Cryptography, Wire Envelopes & Equal-Peer Revocation (`crates/wobble-core`)

### 4.1 Per-Epoch `worksite_tag`

```text
worksite_tag[n] = BLAKE3::derive_key("Wobble worksite tag v2", epoch_key[n])[0..16]
```

### 4.2 Outer Envelope Types (With `epoch_id`, Whole-Envelope Signatures & Decompression Caps)

1. **`DataEnvelope` (`Delta | Snapshot | Ack`):**
   - **Header (AEAD AAD-bound):** `magic` (`b"WBLD"`), `format_version`, `kind`, `worksite_tag[n]`, `epoch`, `epoch_id`, `nonce` (24-byte random `XChaCha20-Poly1305` nonce).
   - **Ciphertext:** `XChaCha20-Poly1305`-encrypted, fixed-bucket-padded (`1 KiB / 4 KiB / 16 KiB`, then powers of two), one zstd frame with capped window and output (2 MiB `Delta`, 64 MiB `Snapshot`, 64 KiB `Ack`). Sealing refuses anything larger, so bulk changes are split into several deltas. `SignedInner`:
     ```rust
     struct SignedInner {
         body: InnerBody,     // worksite_id, author_device_id, sync_schema_version, parents, crdt_bytes
         signature: [u8; 64], // Ed25519 over (DOMAIN_SEP || worksite_id || epoch || epoch_id || kind || postcard(body))
     }
     ```
   - **Content ID:** `EnvelopeId = BLAKE3(serialized_envelope)`.
   - **Causal parents:** `parents` holds the Loro operation ids (`peer`, `counter`) the delta directly follows.
   - **Canonical decoding:** `postcard` ignores trailing bytes and accepts overlong varints, so every untrusted value must re-encode to exactly the bytes received.
   - **Snapshots** are for joining and catch-up only; delta ingestion refuses them. **Acks** carry the sender's version vector for `F_ack`.
2. **`KeyRotationEnvelope` (`KeyRotation`):**
   - **Content-Addressed Chaining:** `epoch_id = BLAKE3(serialized_key_rotation_envelope)` and `prev_epoch_id` uniquely chain concurrent branches (`5 → 6A/6B → 7`). `epoch_id` is strictly a parent ID and is NEVER used as a tie-breaker.
   - **Wire Confidentiality:** Wrapped under `epoch_key[n]` on Arti streams; stored inside both the new epoch `n + 1` Dropbox folder and old epoch `n` folder.
   - **Encrypted Membership Payload:** Updated `member_registry` (active devices' `Ed25519`/`X25519` keys, Dropbox `dbid`s, new `dropbox_shared_folder_id`, rotated `.onion` addresses, and Tor Client Auth public keys) and `revocation_cutoff_frontier` are encrypted under `epoch_key[n + 1]`—never plaintext.
   - **AAD-Bound Sealed Boxes:** Each recipient's box (`X25519` ephemeral-static DH + `XChaCha20-Poly1305`) binds `(worksite_id, new_epoch, prev_epoch_ids, recipient_device_id, recipient_x25519_pk)` as AAD. The wrapping key is derived from a purpose tag, the shared secret and both public keys; low-order points are refused.
   - **Whole-Envelope Signature:** Signed by an active peer of the epoch it follows, over the whole payload including every sealed box.
   - **Lineage and registry rules:** A rotation advances exactly one epoch from the current head (or is a second branch from the head's parent); epochs fit in `i64`; the head never moves backwards. Revocations are permanent, nobody is dropped silently, keys never change, and sealed-box recipients equal the new active members.

### 4.3 Concurrent Rotations & Mutual Revocation ("No Admins")

- A verified, uncontested rotation removing this device returns `SelfRevoked`, clears pending work, and sets `LifecycleState::Revoked`. Local editing continues without capture. `PeerConflictHalted` keeps accepting and capturing local edits while sending, receiving and enrolling are paused, until the user adopts a verified branch or keeps a local-only copy.
- Advancing the epoch re-signs and re-encrypts queued data under the new key in the same transaction. Peers discard stale acks and sign a fresh ack after advancing.
- **Benign Concurrent Rotations:** One device mints the merge: the smallest `device_id` that was a member before the fork and that no branch revokes, so it holds a key in every branch. The merge (`n + 2`) names every branch; everyone else waits for it. A branch that arrives after the merge halts the Worksite if it conflicts, revokes or enrolls someone new, and is otherwise ignored. All branches are scanned before any merge.
- **Mutual or Cross-Branch Peer Revocation:** If Peer A revokes Peer B while Peer B concurrently revokes Peer A (or either branch revokes the other's signer), halt automatic epoch progression immediately into `lifecycle_state = 'peer_conflict_halted'`, pause outgoing sync for that Worksite, and require review. Direct organizers can exchange signed removal evidence through a trusted channel. Loss of contact alone proves nothing. Continue editing locally while paused. Check the listed devices and pending changes before resuming with the verified local membership. To keep edits private, choose a separate local copy. Starting a new group from that copy shares its contents with anyone subsequently admitted.

### 4.4 Multi-Epoch Offline Recovery (`5 → 6 → 7 → 8`) & Reconnect Tickets

All active peers persist the signed `KeyRotationEnvelope` chain in `sync_key_rotations`.

- **On Dropbox:** Offline peers walk `KeyRotationEnvelope` pointers from old folder `n` or discover epoch `n + 1` directly via `/2/sharing/list_mountable_folders`.
- **On Arti (`needs_relink` Reconnect Ticket):** A Reconnect Ticket is strictly an untrusted transport hint (`peer_onion_addr` + optional temporary Client Auth bootstrap). The returning device authenticates the entire catch-up by cryptographically verifying the signed `KeyRotationEnvelope` chain `n → … → current` against the peer public keys it already trusted in epoch `n`.

### 4.5 Invite Authentication, MAC Binding & Failure Modes

1. Any active peer clicks **Invite Coworker** → Wobble generates a single-use `wobble-invite://...` ticket containing `worksite_tag[current]`, the inviter's `Ed25519` public key, transport bootstrap info (Dropbox `shared_folder_id` or inviter's v3 `.onion` address), and a random 256-bit `bootstrap_secret` (never `epoch_key`).
2. **TTL Separation:** Invite TTL (24–72 hours async Dropbox; 15–30 minutes live Arti) governs joiner submission only—not how long the inviting peer has to approve a submitted join request.
3. **MAC-Bound `JoinRequest`:** Joiner submits fresh keys and a 256-bit `joiner_nonce` with a BLAKE3 keyed MAC under `bootstrap_secret`. Unusable keys or ids, and ids already active or revoked, are refused.
4. **Mid-Flight Revocation Detection:** If a pending Dropbox invitee observes a `KeyRotationEnvelope` in folder `n` before receiving approval, abort immediately and prompt for a fresh invite.
5. Any active peer can issue an invite. Only the issuing installation can approve against its local `sync_pending_invites` row. The request MAC covers the optional Arti client public key and Dropbox account ID. The ticket contains a submission deadline. Dropbox uses its server modification time for submission and allows later approval.
6. Approval burns the invite, queues a membership-adding `KeyRotationEnvelope` and stores the encoded `JoinApproval` in one transaction. Retry those exact bytes in the original namespace until upload succeeds. No peer is revoked. The Dropbox namespace stays the same. All active devices, including the joiner, receive sealed boxes for the fresh key. The signed approval binds the original invite tag and the starting epoch tag separately. `JoinApproval.encrypted_snapshot` is a signed `DataEnvelopeKind::Snapshot` under that starting key. A verified approval can also replace a disconnected restore atomically.

---

## 5. CRDT Model, Canonicalization & Schema v31 (`crates/wobble-core`)

A per-Worksite **Loro (`1.20`)** CRDT document serves as the synced source of truth, projected atomically into Wobble's relational tables so Overview, the Workers table, Mapping, and `saved_views` continue operating unchanged.

### 5.1 Loro Shallow Snapshot Compaction Rule

- Snapshots bootstrap joiners, recover missing history and repair remote deletions. Receiving a snapshot must preserve local edits. Remote delta GC waits for full local coverage at `F_ack`, successful local compaction and confirmed snapshot upload.
- Local history compaction on active peers (and Dropbox folder delta GC) is gated to `F_ack`: every other active device has sent a signed ack covering it, and the author of a change counts as having it. Acks only rise, are clamped to what this device holds, and never move compaction behind `last_compacted_frontier`. A delta older than the compacted history fails with `sync_needs_snapshot`.
- **Loro peer id:** `BLAKE3("wobble-loro-peer-v1" || device_id || worksite_id || enrollment_id)`. `enrollment_id` is random per enable, re-enable or join, so a device that rejoins never reuses operation numbers.
- **Field-level writes:** an edit emits only the fields it changed and never writes `deleted` or `merged_into`.
- **Out-of-order delivery:** a delta from a later epoch, or missing a causal parent, is held in `sync_pending_envelopes` (bounded; refused when full), is not marked seen, and is retried after each apply. A delta a rotation overtook is accepted if this device holds that epoch's key, the author was a member then and falls within any later revocation cutoff.
- **Isolation:** a delta cannot write ids another Worksite owns (they are skipped; joining such a Worksite is refused); blank, untrimmed and `new` ids are reserved; `worker_drafts_cascade_worker` deletes only within the deleted worker's Worksite.

### 5.2 Schema v31 and experimental groups

A verified pre-upgrade backup precedes the v31 upgrade. Retire v29 and both experimental v30 sync
layouts locally while keeping Worksite records, saved views and drafts. Affected
Worksites require a fresh group or a local-only choice. No old group is contacted.
Restore supports versions 12 through 31.

- **`sync_delivery`** stores upload and group confirmation times privately.
  Direct and Dropbox use signed acknowledgments after application. Each current
  peer must cover the current document version before the UI can say “Synced”.
  A solo device waits. Membership changes clear receipts and restart Dropbox
  scanning so earlier files can be read with the new keys.

- **`sync_device_identity`** _(device-private; stripped on export, wiped on restore)_: Installation-specific `Ed25519` + `X25519` keypair, immutable `device_id` and sanitized `device_name`.
- **`sync_dropbox_account`** _(device-private; stripped on export, wiped on restore)_: App-wide Dropbox `account_id` (`dbid:...`), `email`, encrypted OAuth PKCE refresh token, and short-lived access token metadata.
- **`sync_worksite_state`:** Per-Worksite `sync_mode`, `lifecycle_state` (`active | disconnected_after_restore | needs_relink | peer_conflict_halted | revoked`), `crdt_doc_blob`, `current_epoch`, `current_epoch_id`, `epoch_keys_blob`, `member_registry_blob`, `dropbox_shared_folder_id`, `dropbox_cursor`, `arti_hs_nickname`, `arti_onion_secret_key`, `arti_client_auth_secret_key`, `peer_ack_frontiers_blob`, `last_compacted_frontier`, `enrollment_id`, `last_synced_at`.
- **`sync_key_rotations`:** `(worksite_id, epoch, epoch_id, prev_epoch_id, previous_folder, envelope_bytes)` persisting the signed `KeyRotationEnvelope` chain.
- **`sync_envelopes_seen`:** `(worksite_id, envelope_id, received_at, delta_for_gc, auxiliary_for_gc, latest_ack_author)` recorded in the capture or verified apply transaction.
- **`sync_outbox`** _(device-private; stripped on export, wiped on restore)_: `(envelope_id, worksite_id, envelope_bytes, pending_transports, retry_count, next_retry_at)`.
- **`sync_pending_invites`:** `(worksite_id, invite_id, bootstrap_secret, delegation, created_at, dropbox_target, invite_folder, submitted, request_bytes, ticket_text)`; `ticket_text` is cleared once a join request arrives.
- **`sync_peer_activity`** _(device-private; stripped on export, wiped on restore)_: `(worksite_id, device_id, last_seen_at)`.
- **`sync_pending_approvals`** _(device-private)_: `(worksite_id, invite_id, invite_folder, dropbox_target, direct_request_hash, direct_auth_public, approval_bytes, created_at)`.
- **`sync_pending_envelopes`:** `(worksite_id, envelope_id, epoch, envelope_bytes)`.
- The migration also replaces `worker_drafts_cascade_worker` with the Worksite-scoped form.

### 5.3 Mandatory Post-Merge Canonicalization Pass (Before SQLite Commit)

Before committing projected CRDT state into `workers.sqlite`, `crates/wobble-core` runs a deterministic canonicalization pass enforcing every SQL constraint and Rust read-time validator (`assembly.rs`, `serialization.rs`, `attribute.rs`, `store_validation.rs`):

1. **Worksite Metadata:** Sync Worksite title and `committee_goal` (LWW registers).
2. **Attribute Ordering & Names:** Re-number `worker_attributes` positions strictly `0..N`. Normalize attribute names via `.trim().to_lowercase()` and deterministically disambiguate colliding names (`"Shift (2)"`) by stable `AttrId`.
3. **Nested Attribute Values & Cross-Attribute IDs:** Enforce at most one parent per value inside the same Attribute, breaking concurrent cycles deterministically (`LoroTree` / `ValueId`). Resolve duplicate cross-attribute answer IDs deterministically and disambiguate colliding case/trim-insensitive sibling answer labels under the same parent.
4. **Abbreviations:** Model `abbreviation` + `abbreviationOrigin` (`"generated" | "edited"`), enforcing the 10-grapheme rule and auto-regenerating on remote label renames only when `abbreviationOrigin == "generated"`.
5. **Shared `agitations` & `languages` Lists:** Never alias colliding case-insensitive IDs. Preserve stable IDs and deterministically disambiguate colliding labels (`"Scheduling (2)"`) so `saved_views` filters and `worker_drafts` stay valid.
6. **Reversible `worker_merge`, Cycles & Relationship Self-Loops:** Keep `merged_into` clearable so the Undo of a merge resurrects absorbed workers cleanly. Break concurrent merge cycles (`A ← B` and `B ← A`) deterministically, and prune any `worker_relationships` self-loops (`CHECK (worker_a_id <> worker_b_id)`).
7. **Worker Values, Assessment & Notes:** Guard `workers.assessment` (fallback `"Unassessed"`), backfill defaults for newly added Attributes, remap `mergedInto` tombstones, strip deleted answer IDs, normalize every value through `select_mode::resolve_ids` + `shape_value`, and project Notes (capturing `editedAt`) in deterministic `(timestamp, id)` order dropping empty-text or invalid-timestamp entries.
8. **`saved_views` Validation:** Validate every projected `saved_views` entry strictly against canonicalized IDs, pruning stale filter references cleanly.
9. **Full `worker_drafts` Reconciliation:** Write `workers` strictly with targeted `UPDATE`/`INSERT` (never `INSERT OR REPLACE`). Reconcile local `worker_drafts` non-destructively against Attribute deletion, Answer deletion/merge, Single↔Multi kind/mode flips, and deleted agitations/languages/relationships; delete a draft only if its worker or Worksite was deleted.

---

## 6. Backup, Restore, Passphrase Rotation, Delete & Erase State Machines

- **Export backup, `.pre-auto-*`, and `.pre-erase-*`:** After `sqlcipher_export` writes `stage`, empty `sync_device_identity`, `sync_dropbox_account`, `sync_outbox`, `sync_key_rotations`, `sync_envelopes_seen`, `sync_pending_invites`, `sync_pending_approvals`, `sync_join_attempts`, `sync_pending_envelopes`, `sync_delivery` and `sync_peer_activity`, and clear every `sync_worksite_state` column except `worksite_id` and `sync_mode` (including `epoch_keys_blob`, `member_registry_blob` and `crdt_doc_blob`); synced Worksites become `disconnected_after_restore`. Run with `secure_delete` and `VACUUM`, and assert the copy is clean before it is kept. Sync is re-seeded from SQLite if enabled again.
- **Passphrase Rotation (`.pre-rotation-*.sqlite`)** keeps all sync tables so an interrupted rotation rolls back with live sync intact.
- **Crash-Safe `Restore…`:** Execute sync sanitization inside `replacement::prepare()` on `stage` before `dst_hash` is computed, delete `arti-state/`, and mark formerly synced Worksites `lifecycle_state = 'disconnected_after_restore'`. Offer three explicit UI options: _Keep local only_, _Re-connect via a new coworker invite_ (atomically replacing local `worksites.id`), or _Start a new synced Worksite from this backup_ (mints a new `worksites.id`).
- **Local `deleteWorksite`:** Quiesce that Worksite's sync engine before locking `Mutex<App>`, delete only local SQLite rows (never deleting or unsharing the Dropbox folder for coworkers), and delete `arti-state/` if no Direct Sync Worksites remain.
- **`Erase all data`:** Quiesce sync, delete `arti-state/`, write the stripped pre-erase copy, turn `secure_delete` on, delete every Worksite and `sync_*` row in one transaction, then `VACUUM` and truncate the write-ahead log. Older safety copies are then stripped in place and kept. A copy the current passphrase cannot open (made before a passphrase change, or damaged) is deleted. The new undo copy is never deleted.

---

## 7. User Workflow, Privacy UX & Frontend Architecture

Configuration owns all per-Worksite Sync controls in its `#sync` section below the Worksite bar: Local only, Always-Available Sync via Dropbox and Direct Sync via Tor mode cards with explicit privacy consent, Invite coworker, Invitations & requests, Authorized devices, and all lifecycle recovery states. Settings → Privacy owns only the installation-wide Dropbox account link/unlink and lists the Worksites that depend on it. The Navigation rail, mobile header, Worksite switcher and top alert banner surface ambient sync status and route to Configuration → Sync.

The `syncAccount` and `syncStatus` actions expose capabilities and the local status, including device names, sync timestamps, peer activity and reachability, revoked peers, deterministic six-digit Join and Conflict Branch Safety Numbers, open invite tickets and conflict branch signer/revokee names. `sync` accepts the generated SyncCommand union, including local ticket `Inspect` and `RenameDevice`. The desktop drains workers before mutations, uses the existing unlocked App, and reconciles workers on completion; `Inspect` is answered locally without quiescing workers. The shim simulates enrollment and conflict fixtures only under WOBBLE_SYNC_FIXTURE=1.

Schema v31 adds device names, Dropbox account email, `last_synced_at`, persisted open invite tickets and the device-local `sync_peer_activity` table; Wire Format v2 binds `joiner_device_name` into the JoinRequest MAC and preserves encrypted peer and revoked-peer names. A restored copy can stay local, be replaced with an approved snapshot, find a new synced Worksite, or reconnect via invite. Reauthorization resumes Dropbox. Conflicting revocations compare branches by Safety Number and human-readable signer/revokee names, keeping edits local until the verified membership and pending changes are reviewed or the copy is detached. Removed devices can edit offline. The erase receipt lists any older copies still containing private state.

`wobble://sync-updated` carries only worksiteId and lifecycleState. A 100 ms debounce coalesces events for the active Worksite. The shell primes the dataset and invalidates the layout without navigating or closing the record panel. The client discards stale reads after a switch. English and Latin American Spanish use Paraglide catalogs.

---

## 8. Spike 0 Results (PASSED / VALIDATED) & Phased Plan

### Spike 0 Measured Outcomes (Executed on `spike/sync-arti-dropbox-gate`)

| Gate                                                | Status                 | Measured Result                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| --------------------------------------------------- | ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Gate 1:** Arti + `rusqlite 0.43` SQLCipher link   | **PASS**               | `rusqlite 0.42.0` (`tor-dirmgr 0.49.0`) + `rusqlite 0.43.0` (`wobble-core`) unified cleanly onto a single `libsqlite3-sys v0.40.0` with working SQLCipher and working `dir.sqlite3`.                                                                                                                                                                                                                                                                          |
| **Gate 2:** `cargo deny` (`deny.toml`)              | **APPROVED EXCEPTION** | `bans ok`, `sources ok` (`unknown-git = "deny"` preserved). `reqwest 0.13.5` and `loro 1.20.0` add 0 advisories. Arti pulls `RUSTSEC-2023-0071` (`rsa 0.9.10`, pinned `^0.9` by `tor-llcrypto`, `tor-key-forge`, `ssh-key-fork-arti`); approved for explicit `deny.toml` ignore when `crates/wobble-sync` is introduced because Tor uses `rsa 0.9` solely for legacy RSA-1024 relay/directory verification (zero RSA decryption of Wobble or Tor v3 secrets). |
| **Gate 3:** In-Memory Keystore + Tor v3 Client Auth | **PASS**               | `ArtiKeystoreKind::Ephemeral` + `launch_onion_service_with_hsid` + `insert_service_discovery_key` produced identical `.onion` addresses across restarts with **zero** key files or secret bytes written to `arti-state/`. Runtime `reconfigure()` blocked fresh revoked clients in 7.33 s (pair with `.onion` rotation on epoch advance to sever cached IPTs).                                                                                                |
| **Gate 4.1:** macOS arm64 release size delta        | **PASS**               | Net delta (`arti + reqwest + loro` over `wobble-core`): **+15.6 MB stripped** (~14 MB → ~30 MB `.app` binary), **+6.49 MB compressed** (`gzip -9` DMG proxy).                                                                                                                                                                                                                                                                                                 |
| **Gate 4.2:** Live Tor network timings              | **PASS**               | Cold bootstrap **6.94–7.54 s**, warm bootstrap **2.31 s**, cold HS descriptor publish **46.37 s**, authorized startup→4 KiB echo **11.08 s** (`4.14 s` post-bootstrap), steady-state 4 KiB RTT **582.4 ms median** (`551.5–646.9 ms`), unauthorized & post-revocation rejection **7.15–7.33 s**.                                                                                                                                                              |
| **Gate 4.3:** Dropbox PKCE & `namespace_id`         | **PASS (Locked)**      | Fixed pre-registered loopback port pool (`http://127.0.0.1:53682/callback`..`53691`) required; `Dropbox-API-Path-Root: {".tag": "namespace_id", "namespace_id": "<shared_folder_id>"}` and `"acl_update_policy": {".tag": "editors"}` confirmed.                                                                                                                                                                                                              |

### Locked Engineering Constraints from Spike 0

1. Pin `arti-client`, `tor-keymgr`, and `tor-hsservice` to **`=0.49.0`** behind an isolated adapter module in `crates/wobble-sync` to contain `__is_experimental` (`ephemeral-keystore`, `restricted-discovery`, `experimental-api`), and record the approved `deny.toml` ignore rationale for `RUSTSEC-2023-0071`.
2. Store an **opaque random slug** in `sync_worksite_state.arti_hs_nickname` (never Worksite title or raw `worksite_id`) because Arti writes `arti-state/state/hss/<HsNickname>/` on disk, and require clean reactor drop before restarting an `HsNickname` so `state/hss/<nick>.lock` releases.
3. On revocation in Direct Sync, call `reconfigure()` immediately to block fresh descriptor lookups, rotate the `.onion` address on epoch advance to sever cached introduction points, and enforce Wobble's epoch AEAD + `Ed25519` verification as the hard access boundary.
4. Lock Dropbox OAuth PKCE to a fixed pre-registered loopback port pool (`http://127.0.0.1:53682/callback`..`53691`, binding the first free port on `127.0.0.1`), `Dropbox-API-Path-Root: {".tag": "namespace_id", "namespace_id": "<shared_folder_id>"}`, and `"acl_update_policy": {".tag": "editors"}` on `/2/sharing/share_folder`.

### Phased Implementation Plan

- **Spike 1 + 1.5 (`wobble-core` — done):** CRDT capture, canonicalization, v29 lifecycle, equal-peer envelopes and the hardening above.
- **Spike 2 (locally validated)** covers the core APIs, mock Dropbox end-to-end flow, owner revocation and offline recovery, post-unlock startup, lifecycle barriers and bounded quit. Production Status submission and live service validation remain pre-beta work.
- **Spike 2.5 (locally validated)** covers durable approvals, offline merges, paginated rotation recovery, simultaneous revocations, malformed file isolation, bounded retries, quota cleanup and first-session startup and shutdown.
- **Spike 3 (implemented)** provides the pinned Arti adapter, restricted onion services and per-peer reconciliation described in §3.2.
- **Spike 4 (implemented)** provides the typed contract, desktop dispatch, localized Settings, recovery, live refresh and offline browser tests described in §7.

## 9. Revision 4.0 hardening and remaining limits

- **H2 and H3** use explicit traversal stacks and split paths at depth 64. Absorbed Workers stay deleted with their survivor. Concurrent merge cycles fold scalar fields, Notes, Agitations and Languages into a deterministic survivor.
- **H4** records the revoker’s Loro version vector and preserves cutoffs per removed author across concurrent rotations. Overtaken updates beyond the cutoff are rejected.
- **M1** derives distinct BLAKE3 keys and binds authenticated data to its purpose. Rotation and approval wrapping include both public keys and separate domain tags.
- **M4** carries locale into canonical short forms and caps expanded initials at ten graphemes.
- **M6** stages beside the live database and cleans SQLite sidecars. Only stripped and verified data moves to the export destination.
- **F7** allocates a clean folder for simultaneous revocations so the creator of a discarded branch cannot retain access to the new group.

**Protocol gaps**

- **Offline merger:** a fork waits until the elected device is online.
- **Mid-fork join:** a device that joins during a fork cannot follow that fork's merge and needs a new invite.
- **Branch a device did not adopt:** its deltas are refused, so edits made on it before the merge do not reach that device.
- **Held deltas whose parents never arrive** stay in the bounded buffer.

**Product and verification**

- **Erase failure message:** if compaction fails after the erase has committed, the app still says the data "could not be erased".
- **`.pre-restore-*` and `.pre-rotation-*` copies hold keys** until `Erase all data`.
- **Freelist test (H8)** scans a plaintext SQLite file as a proxy: the bundled SQLCipher has no `sqlite_dbpage`.

## Pre-Beta External Checklist

1. Build with the public Dropbox app key in `WOBBLE_DROPBOX_CLIENT_ID`. Use two test accounts to verify browser consent, sharing, approval, offline catch-up, creator removal and relinking.
2. Run `CARGO_BUILD_JOBS=1 cargo test -p wobble-sync --test direct arti_live_tor_roundtrip -- --ignored --exact --test-threads=1` on a network where Tor is permitted.
3. Review Dropbox Production Status, scopes, redirect registration and account limits.
4. On macOS run `CI=true CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 npm run tauri -- build --ci` and inspect the app and DMG.
