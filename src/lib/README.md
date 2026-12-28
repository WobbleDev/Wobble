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
