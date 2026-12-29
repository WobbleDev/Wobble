# src/lib

Four layers, and a rule about which way imports may point:

- `shared/` — code more than one view needs. Imports nothing above it.
- `features/<view>/` — one view's own code. May use `shared/`, never another feature.
- `shell/` — the frame around every page. May use `shared/` and `features/`.
- `client/` — every call to the backend, over Tauri `invoke` into the Rust core (`crates/wobble-core`).

`components/ui/` holds Wobble's locally owned UI control primitives (originally adapted from
shadcn-svelte and Bits UI; keep upstream provenance notices intact and keep `#lib/components/ui/*`
import paths stable). ESLint checks them as normal project source, and `src/routes/styles/controls.css`
owns the interactive state variants they consume. `utils.ts` and `hooks/` sit here alongside them.

`domain-vocabulary.ts` stays at this root on purpose. It is the shared Worker vocabulary,
and the Rust core must agree with it, which `contract/vocabulary.json` checks for the Assessment values.

### Button sizing

Use `variant` for appearance and `size` for base geometry. Optional `tapTarget` adds the
touch minimum and a responsive minimum. At `md`, `regular` uses 9, `compact` uses 8 and
`control` uses `--control-h`. `wideCompact` waits until `lg` to use 8. Omit the prop for
custom sizing. Caller classes win. Links keep their native `target` attribute.

Use `regular` for `min-h-tap md:min-h-9`, `compact` for `min-h-tap md:min-h-8` and
`wideCompact` for `min-h-tap lg:min-h-8`. The minimum height and the explicit height
are independent. Keep width, alignment and breakpoint-specific heights with the caller.
Use `destructive` for a tinted action and `solidDestructive` for the filled treatment.
Both Button and AlertDialog.Action use the same variant definitions.

### Visual ownership

- Keep a repeated class string in the component if only that component uses it.
  Move it into a feature's style module when the same visual decision spans files.
  Keep the conditions, keyboard semantics and event handlers at the use site.
- `shared/ui/menu-styles.ts` owns the compact message inset and menu headings.
  Workers owns the scroll body and choice-row geometry. Saved Views has its own footer.
- `shared/ui/panel-styles.ts` supplies panel paint. SectionCard owns the grid and
  spacing. The Workers and Mapping workspaces each own their flex layout and clipping.
- `shared/ui/copy-label.svelte` renders copy feedback. Callers supply both translated
  labels and own the copied state, clipboard action and timeout.
- `shared/workers/assessment.ts` supplies the six CSS names for marks and Canvas.
  Overview keeps its bar colors. Mapping owns fallback colors and drawing materials.

### Control contracts

- Measure the Table scroll wrapper through `[data-table-viewport]`. The outer Workers scrollport can be narrower when a record is open.
- Overlay content sets `data-overlay-kind`. Overview leaves wheel input to every marked overlay. Theme snapshots pause for dialog, alert-dialog, sheet and password fields. Keep those policies separate.
- `NavigationRail` owns motion and focus transfer. `Sidebar.Root` accepts `railReveal` for desktop entry and has no shell imports.
- Configuration uses `SectionCard` with normal or compact spacing. Settings uses the same `sectionSurface` recipe with row spacing on its own section.
