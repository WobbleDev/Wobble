# features/workers

The Workers view: the Workers table, the record opened from a row, and the form that creates
and edits Workers. This is the only place Worker information changes — every other view reads.

- `data-table/` — the TanStack Table model, its columns and its row details.
- `record-panel/` — the record opened from a row, also used to create a Worker.
- `merge/` — merging two Workers into one.
- `contact-import/` — creating Workers from a CSV of Contacts.
- `worker-edits.ts` — saves an edit, with its refresh, message and Undo.
- `edit-model.svelte.ts` — shows the latest edit's status and holds open drafts.

Which edit path to use: saved changes to Assessment, Name, Email and Phone go through
`worker-edits.ts`. The other edits stay where they are, and are not moved without a reason of
their own.
