# AGENTS.md — Shiv Website (`site/`)

This subproject builds Shiv's static website and documentation portal using **Astro 7 (`output: "static"`)**, **Svelte 5**, and **`@ui-sdk/svelte`**.

## Design & UI-SDK Requirements

1. Read `../DESIGN.md` (Part II) for Brass Noir color tokens, 3-size body typography scale, hairline-ledger layout, and copy rules.
2. Before using or modifying any `@ui-sdk/svelte` component, read `node_modules/@ui-sdk/svelte/docs/llms.txt` and the target component page in `node_modules/@ui-sdk/svelte/docs/components/<name>.md`.
3. Import every `@ui-sdk/svelte` component from its subpath entry (e.g. `@ui-sdk/svelte/tabs`, `@ui-sdk/svelte/dialog`), never from the package root.
4. Keep `@import "@ui-sdk/core/layer.css";` as the first line of `src/styles/global.css`.
5. Maintain `npm run check` and `npm test` (including `createAgent()` snapshot/action checks) green on every change.
