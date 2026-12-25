# features/configuration

The Configuration view: where a Worksite defines itself — its name, the Attributes it asks
about its Workers, the Agitations and Languages they can hold, and its own deletion.

`configuration-draft.ts` holds the unsaved draft and its rules, and
`configuration-draft-state.svelte.ts` owns that draft for the visit — which is why the
sidebar can warn about unsaved changes before you switch Worksite.
`stored-changes.ts` takes what another device saves into the open draft and keeps the person's
edits. Each Save also sends the list the page last read, and the core refuses it if that list
is out of date.

Configuration belongs to one Worksite. It owns that Worksite's Sync section (`#sync`) directly below the Worksite bar and above Attributes: enabling or turning off sync, inviting coworkers, reviewing join requests and authorized devices, and resolving lifecycle recovery states. Installation-wide controls (Theme, Density, backups, passphrase and this computer's Dropbox account) are Settings.

For a local-only Worksite, the Sync heading folds the setup choices so the Attribute list stays within reach. The Worksite bar, Navigation rail and `#sync` links open the choices directly. Active sync and recovery stay expanded. A missing status cannot establish that a Worksite is local only.

The Sync well is keyed by the Active Worksite so in-flight invitations, rename inputs and confirmation dialogs never leak across a switch. It uses the shared sync layer (`#lib/shared/sync/`) and runs its commands immediately, outside the Configuration draft save bar. The Worksite header pairs its Worker count with the committee goal. Sync has its own status and disclosure directly below. The danger zone switches to local-only deletion copy while sync is active.
