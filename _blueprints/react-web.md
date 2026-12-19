# Blueprint: react-web (React web target: staff console and user web app) — revision 2 (draft)

Stack blueprint. The generated config under `stack/react-web/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

Target folder (to be generated after the owner approves this draft): `.code-generation-config/stack/react-web/`
Model to follow: `.code-generation-config/stack/rust-backend/` (read-only source model) and, for a client-side presentation target, `stack/_blueprints/kotlin-app.md` (the sibling whose section structure this blueprint mirrors).
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every change this blueprint needs from `_cross_target`, `rust-backend` or `rust-sdk` is listed once, in §9.4, as a change request and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. This blueprint writes no ledger row. It applies four decided rows: **L-149** (the client architecture, the amendment of L-07, the token in memory; §14.1), **L-150** (heavy graphics: `graphics-core` plus one thin renderer per platform calling the GPU API directly, never wgpu; §11), **L-152** (staff sign-in through OpenID Connect; §10.3) and **L-153** (a fetch-streamed SSE route for the user web app; §10.4). It applies **L-151**, confirmed by the owner on 9th-Nov-2026 (the performance-budget numbers and reference devices, §13). S-17 adds the extension's package needs and S-18 makes `apps/desktop` the third app. The owner's defaults for the remaining questions are adopted and each carries `[confirm]` with its ledger row id ( §15); a value that waits on a sibling's change request names the request.

Revision state: revision 2 (27th-Oct-2026) applies the owner's answers of that day: L-149, L-152 and L-153 decided, the remaining questions answered with defaults, confirmed by the owner on 9th-Nov-2026 (§17). Revision 1 was drafted the same day from the owner decisions (one `web/` target, three apps in one pnpm workspace, staff console first; React, Vite, TypeScript strict, pnpm; a thin client over generated types plus small lazy WASM modules; the graphics and animation addition). Nothing here is generated yet; `web/` is not in `repo.toml [tree]`, so a `web/` folder still fails `just check-boundaries` until onboarding step 3 (§9.2).

How to read this blueprint:

- Paths written `apps/...` or `packages/...` are relative to `web/`. Paths written `design-rules/...`, `folder-structures/...`, `comment-structures/...` are relative to the future `stack/react-web/` config folder. Other repo paths (`contracts/`, `backend/`, `sdk/`) are relative to the repo root.
- Section numbers §1–§9 follow the siblings (`kotlin-app.md` §1–§9). §10–§13 are this target's additions (client architecture, graphics and animation, testing and recipes, budgets); §14–§17 are the siblings' decisions, open questions, out-of-scope and revision notes.
- Example data is synthetic and uses the neutral library-lending sample domain of `stack/examples/library/` (S-1): overdue loans, approval sign-offs, fines, money in minor units.

Tokens used throughout (never hard-code the name; `just rename-check` fails a literal):

| Token | Source | Use in this target |
|---|---|---|
| `{project}` | `config/project.toml [project].name` | the pnpm package scope `@{project}/ui`, `@{project}/api-client` (a derived-identifier position, change request X8); the wasm crate's output name; never in prose |
| `{Project}` | PascalCase of `{project}` (`project-identity.toml [tokens]`) | code identifiers only: `{Project}ThemeProvider`, `{Project}Icon` |
| `{PROJECT}` | `[project].env_prefix` | Vite build-time variables `VITE_{PROJECT}_API_BASE_URL`, CI variables |
| `{display_name}` | `[project].display_name` | user-facing text only: expanded into the `app.name` message of each app's message catalog (one per UI locale); every other string that names the product takes it as an ICU argument `{appName}` |
| `{base_url_production}`, `{base_url_staging}` | `config/project.toml` (L-03; the values are product data) | the build-time API base URL and the CSP `connect-src` of each deployed build; never a literal in source |
| `{app}` | app folder name | `staff-console`, `web`, `desktop` |
| `{feature}`, `{entity}` | slice names, lower kebab-case | `overdue-queue`, `takeover`, `loan-chat` / `loan`, `message`, `renewal` |
| `{Name}` | PascalCase primary export of a file | `OverdueLoanRow`, `useOverdueLoans` (hooks keep the `use` prefix) |

---

## 1. Role and scope

**What this target governs.** All TypeScript, TSX, CSS, HTML and web-tooling code under `web/`: one pnpm workspace with three apps and the packages they share. It governs how that code is laid out, which libraries each package may name, how server state and UI state flow, how the apps speak to the backend, how strings, colours, sizes and motion are sourced, how the shared Rust logic is run in the browser through WASM, how the apps are tested, gated and served (security headers, budgets).

1. **The staff console** (`apps/staff-console`, built first). The browser client of the backend's staff tree `/api/v1/staff/**` (`_cross_target` D37, L-153; L-149 for this target; rust-backend A2 item 16, D9, D12): the overdue-loan queue, takeover of one task (a `LoanStatus::Overdue` / owner change the backend's `task` module owns), the task's conversation with staff messages (`MessageAuthorDto::Staff`), and the live stream over SSE read with `fetch` + `ReadableStream` and `Authorization: Bearer`, with no cookie and no ticket query parameter. Its DTOs are backend DTOs, never `contracts/` types (`_cross_target` §9.2.2 carve-out); it may show model metadata to staff.
2. **The user web app** (`apps/web`, second). A browser client of the client wire contract (`/api/v1` outside the staff tree). It is the second client of that contract under L-149 (decided), which amends L-07: rust-sdk stays the one client on every device target. Its feature scope is the subset of `_cross_target` §1.1 a browser can carry (the app's data: `product/features/feature-scope.toml`), built after the staff console. A checkout hand-off is opened, never fetched; on a desktop browser it is shown as the checkout URL plus a QR code of the app's payment-rail URI for the phone to scan. The features whose intake is on the device stay on the device: a browser reads no notification, call or screen.
3. **The desktop UI** (`apps/desktop`, third, S-18). The Tauri shell's web content, owned by this target and consumed by `desktop/` as a built `dist` artefact. It is a third app, not a third target: its manifest, routes, features, entities and shared helpers follow this blueprint's app rules. It may import `@{project}/*` packages, `@tauri-apps/api` and its own `transport/`, never `FetchTransport`, `wasm-redactor` (the core redacts) or `audio` (the desktop has no microphone capture in v1). It has no SSE and no WebSocket.

**Where the code lives.** One new top-level folder `web/` (registry id `react-web`, roots `["web/"]`, §9.2). Inside it, the pnpm workspace root (`web/package.json`, `web/pnpm-workspace.yaml`, `web/pnpm-lock.yaml`); the repo root still holds no `package.json` or `pnpm-workspace.yaml` (`_cross_target` §2.1: those fail at the root, and stay failing).

**What this target's code must never contain:**

- A source import, path dependency, `tsconfig` path, Vite alias or `file:`/`link:` dependency that reaches outside `web/`. The apps consume `contracts/` only as the committed generated types of `packages/generated-types` (§10.2), the backend's staff DTOs only as the committed generated types the backend's xtask writes there (change request B1), and rust-sdk only as the built `packages/wasm-redactor/pkg/` output (§10.6). Never a hand-copied DTO, enum or error code (P13; `contracts-workspace.toml [shared_vs_modules_q0]`: never copied into a workspace).
- A WebSocket client, an `EventSource`, a cookie (`document.cookie`, `credentials: "include"`), a token in a URL, or a token in `localStorage`, `sessionStorage`, IndexedDB or the Cache API (D9, D37; §10.3); the only browser-stored values are the one-time PKCE `code_verifier`, `state` and `nonce` of amended L-152, deleted on the callback. The bearer token lives in memory only.
- Any ads, push (Push API subscription, web-push service), third-party analytics, session-replay, crash-reporting or payment-provider SDK (`cross-workspace-owners.toml [banned.any_client]`, D15, D30, D34). Checkout URLs are opened in a new browsing context after their origin is checked against `expected_origin`; they are never fetched.
- A provider or model name, prompt text, token count or routing hint in the user web app or in any shared package (`model-opacity.toml`); the staff console's carve-out covers only the generated staff types and the staff console's own code (§9.3).
- Business rules of the agent: what a task step does, whether a payment may proceed, PII classes. The backend decides; the user web app runs rust-sdk's own `Redactor` through WASM (§10.6) instead of re-implementing it in TypeScript.
- Inline user-visible text, inline colours, sizes, durations, z-indices or breakpoints (P3): text comes from the i18n catalogs, visual values from the design tokens (§10.8).
- WASM for DOM work: UI motion is CSS or the Web Animations API (§11).

---

## 2. Project layout

### 2.1 The `web/` tree

```
web/                                       # pnpm workspace root (registry id react-web, roots ["web/"])
├── package.json                           # private; scripts only (lint, test, fmt, build, check-budgets); packageManager pins pnpm; engines pins Node LTS
├── pnpm-workspace.yaml                    # packages: apps/*, packages/*, extensions/*, tooling/*
├── pnpm-lock.yaml                         # committed; audited by the CI audit job (§12.3)
├── .npmrc                                 # strict-peer-dependencies, engine-strict, no hoisting outside the workspace
├── tsconfig.base.json                     # strict settings of D2, extended by every package; no "paths" leaving web/
├── eslint.config.js                       # re-exports @{project}/eslint-config (flat config)
├── .prettierrc.json, .prettierignore      # printWidth 100 (the _rendering.toml line length)
├── apps/
│   ├── staff-console/                     # app 1 (first): the staff takeover console (§1)
│   │   ├── index.html                     # the one HTML page; no inline script or style (CSP, §9.5)
│   │   ├── vite.config.ts                 # build, chunking, the security headers of preview (§9.5), worker format "es"
│   │   ├── security-headers.ts            # the app's header set: one source read by vite preview, the Playwright header test and the deploy step
│   │   ├── src/                           # layers of §3: app/, routes/, features/, entities/, shared/
│   │   ├── messages/{locales}.json  # the app's ICU catalogs (§10.7)
│   │   └── e2e/                           # Playwright specs against the preview build
│   ├── web/                               # app 2: the user web app (L-149), built after the staff console
│   │   └── (the same shape as staff-console)
│   └── desktop/                           # app 3: the Tauri UI (S-18), consumed by desktop/ as a built dist
│       └── (the same shape as staff-console, plus src/ipc/ and src/transport/tauri.ts)
├── extensions/
│   └── browser-extension/                 # the Manifest V3 extension (S-17): imports packages/* as source and the built wasm-redactor only, never apps/*; its own package and the manifest build
├── packages/
│   ├── ui/                                # the design system: tokens, Tailwind preset, Radix-based primitives, motion tokens; Storybook stories beside components
│   ├── api-client/                        # the one HTTP client: envelope, error union, headers, idempotency, retries, SSE reader, in-memory session
│   ├── i18n/                              # locale negotiation, the IntlProvider wrapper, formatters (money in minor units, timestamps), the error-code message map
│   ├── generated-types/                   # GENERATED, committed, drift-checked: src/contracts/** (contracts/xtask) and src/staff/** (backend/xtask)
│   ├── wasm-redactor/                     # TS wrapper + Web Worker around the built wasm package of shared-wasm-bindings (§10.6); pkg/ is git-ignored
│   ├── audio/                             # browser-native audio capture (the app's data: `product/features/feature-scope.toml`): WebCodecs Opus encoding + the Ogg page writer (§10.9); user web app only
│   ├── charts/                            # SVG / Canvas 2D chart components (§11.2); added with the first chart, not before (P12)
│   └── wasm-graphics/                     # OPTIONAL (§11.4, L-150): the web renderer's TS side: Worker, OffscreenCanvas transfer, capability check, degrade path; pkg/ holds the built WebGPU renderer; created on first adoption
├── tooling/
│   ├── eslint-config/                     # @{project}/eslint-config: the flat config, layer and package boundaries, L-148 rules, no-inline-literal rules
│   ├── tsconfig/                          # shared tsconfig fragments (dom, worker, node)
│   └── budgets/                           # check-budgets: reads each build's Vite manifest and the wasm sizes against §13
```

`web/` holds no Rust source. The redactor's crate lives in `sdk/` and the WebGPU renderer's crate beside `graphics-core` (§2.4); the built output is copied into `packages/wasm-redactor/pkg/` by a recipe, like `jniLibs/` is filled by `just build-sdk-android`.

### 2.2 Inside an app (`apps/{app}/src/`)

```
src/
├── main.tsx                 # composition root entry: creates the root, mounts <App/>; wiring only (P9)
├── app/                     # composition root: providers (QueryClient, Router, IntlProvider, {Project}ThemeProvider), the router instance, the session gate, error boundary, env reading
├── routes/                  # TanStack Router file routes: one file per URL; loaders prefetch queries; a route composes features and entities, holds no logic of its own
├── features/{feature}/      # one user capability: its components, hooks (mutations), local state, validation; public API through index.ts
├── entities/{entity}/       # one backend resource: query keys, query hooks, edge parsers, the parsed model (`model/{Name}.ts`), presentational components of that resource; public API through index.ts
└── shared/                  # app-local helpers with no domain meaning (route constants, the app's message ids, small hooks); never a second design system
```

### 2.3 Packages and their justification

| Package | Role | May import | Justification (P12: no package without two consumers or an owner role) |
|---|---|---|---|
| `@{project}/ui` | design system: tokens (CSS custom properties), the Tailwind preset, Radix-wrapped primitives (`Button`, `Dialog`, `Tabs`, `Toast`, `Table`, `Badge`), layout, motion tokens and the `useReducedMotion` hook | `@{project}/i18n` (only for direction and the `t` of built-in labels) | all three apps; sole owner of Radix and of Tailwind's preset (§5.2) |
| `@{project}/api-client` | the one HTTP client and SSE reader; the `ApiTransport` port with `FetchTransport` (the default) and `TauriTransport` (from `apps/desktop`); the `TokenStore` port (`load`, `save`, `clear`) on `Session`; the `ApiError` union; idempotency and correlation ids; retry policy; DOM-free so it runs in a service worker | `@{project}/generated-types` | all three apps; the single place headers, envelope and status mapping are spelled (P6) |
| `@{project}/i18n` | locale negotiation over `market.toml [market] locales`, provider, formatters, `errorMessageId(code)`; the `_locales` message-id map, its parity helper and the framework-free `errors` subpath | `@{project}/generated-types` (the `ErrorCode` union) | all three apps and the extension's `errors` subpath; one market-profile money formatter |
| `@{project}/generated-types` | generated TypeScript only | nothing | the projection of `contracts/` and of the staff DTOs (§10.2) |
| `@{project}/wasm-redactor` | lazy worker around the redactor; the one entry point `new RedactorClient({ expectedApiVersion })` — the package imports its worker as a Vite `?worker&url` entry and resolves it against the host's own origin, so the web app and the extension pass only the committed `EXPECTED_WASM_API_VERSION` and no `wasmUrl`, `workerUrl` or `workerFactory` (the optional `workerUrl` exists only for a test stub) | nothing in `web/` but its own `pkg/` | the user web app and the extension; the staff console and the desktop app do not load it |
| `@{project}/audio` | Opus capture and the Ogg writer | `@{project}/generated-types` (for `MAX_AUDIO_CHUNK_BYTES` and `UploadAudioRequest`) | the user web app only; a package because it owns WebCodecs and a Worklet (§5.2) |
| `@{project}/charts` | SVG / Canvas 2D charts | `@{project}/ui` (tokens) | created with the first user web chart |
| `@{project}/wasm-graphics` | optional heavy rendering (the web renderer of L-150) and the heavy compute of `graphics-core` behind a visual (§11.4) | nothing in `web/` but its own `pkg/` | created on first adoption, under the §11.4 rule |

Packages never import an app; an app imports a package only through its `package.json` `exports` entry (`src/index.ts`), never a deep path. `apps/desktop` is the only app that imports `@tauri-apps/api`.

### 2.4 Homes of the two WASM crates

- **Redactor: `sdk/crates/shared/wasm/bindings/`, package `shared-wasm-bindings`** (rust-sdk owns it; change request S1). It is to WASM what `shared-cabi-bindings` is to the C ABI: the one sdk crate that names `wasm-bindgen` and the one home of every `#[wasm_bindgen]` export. Its dependencies are `policy-domain` (which holds `Redactor`, `rust-sdk.md` §2 `policy` row) and the domain crates `policy-domain` already names (`shared-kernel`, `shared-api-domain`, `shared-common-domain`, `shared-step-domain`, `shared-screen-domain`, `shared-actions-domain`; each std + `thiserror` today), plus `wasm-bindgen`. It names no owner crate: no `shared-sqlite` (SQLCipher), `shared-async` (tokio), `shared-http` / `shared-websocket` (reqwest, rustls), `shared-secrets`, `shared-native`, `uniffi`. `sdk/xtask check` asserts that closure over `cargo tree -p shared-wasm-bindings --target wasm32-unknown-unknown -e normal`, so a domain crate that later gains an owner dependency fails the check before it fails the browser. It is not a dependency of the root package `{project}-core`, so the `.so`, the `.a` and their size gates are unchanged.
- **Graphics (L-150): the `graphics` target's Cargo workspace, with the web renderer `webgpu-cdylib`** (L-154 decided the target and its crates; the root `graphics/` holds `crates/graphics/domain/` (package `graphics-domain`: scene model, layout, animation timelines, geometry; no GPU API, no owner crates), `crates/graphics/application/` (package `graphics-application`: session orchestration, the scene codec, heavy compute described as plain data), `crates/webgpu/infrastructure/` (package `webgpu-infrastructure`: the thin web renderer, WebGPU through `web-sys`), `crates/webgpu/presentation/` (package `webgpu-presentation`: the `wasm-bindgen` exports) and the root `webgpu-cdylib/` (package `webgpu-cdylib`: the composition root), Q14). Not in `sdk/`: nothing of it belongs to the device core's lock file, audit, `xtask check` or `.so` budget. Not in `web/`: the renderer needs a path dependency on `graphics-application`, and a path dependency across workspaces is forbidden (`_cross_target` §2.2), so the renderer lives beside its core and `web/` consumes only the built `pkg/`, as it does the redactor. Created only when a feature meets the §11.4 adoption rule; until then none of it exists, and `web/` stays TypeScript-only (`languages = ["typescript"]`). The Android renderer (Vulkan through `ash`) is L-150's and kotlin-app's, not this blueprint's.

### 2.5 Generated and built outputs

| Output | Generator (recipe) | Committed | Drift / gate |
|---|---|---|---|
| `packages/generated-types/src/contracts/**.ts` (wire DTOs, enums, constants, `ErrorCode` union from the registry) | `contracts/xtask export-ts-types` (`just export-ts-types`) | yes | `just check-drift` |
| `packages/generated-types/src/staff/**.ts` (staff DTOs, `StaffEvent`) | `backend/xtask export-staff-ts-types` (`just export-staff-ts-types`; change request B1) | yes | `just check-drift` |
| `packages/wasm-redactor/pkg/` (`.wasm`, the wasm-bindgen JS glue and `.d.ts`) | `sdk/xtask build-wasm` (`just build-wasm-redactor`) | no (git-ignored, CI-built, like `jniLibs/`) | the size gate of §13 |
| `packages/wasm-graphics/pkg/` | `graphics/` build of `webgpu-cdylib` (`just build-graphics-web`, deferred, L-150) | no | the size gate of §13 |
| `apps/{app}/dist/` (staff-console, web, desktop) | `vite build`; the desktop app sets `base: "./"` and registers no service worker | no | `check-budgets`; `web/apps/desktop/dist/` is consumed by `desktop/` as the built `dist` (S-16's named exception) |

`.gitignore` gains `web/packages/wasm-redactor/pkg/`, `web/packages/wasm-graphics/pkg/`, `web/**/dist/`, `web/**/node_modules/` (change request X4).

---

## 3. Layer model

### 3.1 Layers (inside an app)

The layers are a reduced Feature-Sliced layout: `app` → `routes` → `features` → `entities` → `shared`, then packages. Chosen over a single `components/ hooks/ api/` split because the latter lets any file import any other and gives no rule to check; chosen over the full Feature-Sliced set (`pages`, `widgets`, `processes`) because the router's file routes already are the pages, and a widget layer has no consumer at this size (P12).

| Layer | Holds | Must never hold |
|---|---|---|
| `app` | composition root (P9): providers, router instance, `QueryClient` defaults, the session gate, the root error boundary, the reading of `import.meta.env` | a screen, a query, a business rule |
| `routes` | one file per URL: route options (path, typed search params, `loader` that calls `queryClient.ensureQueryData`), the page component composing features and entities, pending and error components | a fetch, a mutation, a parser, state beyond the URL |
| `features` | one user action or capability: the takeover button and its mutation, the staff message composer, the approval decision panel, the voice recorder; its local state, validation and confirmation dialogs | a query of a resource it does not change; an import of another feature |
| `entities` | one backend resource: `{entity}QueryKeys`, `use{Entity}` / `use{Entity}List` query hooks, the parsed model in `model/{Name}.ts` (e.g. `OverdueLoan.ts`), edge parsers (P10: id syntax, safe-integer checks, enum `Unknown` handling), presentational components (`LoanStatusBadge`, `MoneyText`) | a mutation; an import of a feature or another entity's internals |
| `shared` | app-local route-path constants, the app's message-id constants, small hooks with no resource meaning | anything with a resource or feature name in it |

### 3.2 Dependency directions (the `layer-dependencies.toml` table)

| From \ To | app | routes | features | entities | shared | packages |
|---|---|---|---|---|---|---|
| `app` | yes | yes (the generated route tree only) | no | no | yes | yes |
| `routes` | no | no (TanStack nesting is by file, not import) | yes, through `features/{feature}/index.ts` | yes, through `entities/{entity}/index.ts` | yes | yes |
| `features` | no | no | **no** (two features meet in a route) | yes, through `index.ts` | yes | yes |
| `entities` | no | no | no | **no** (a resource that embeds another takes its id and lets the route compose) | yes | yes |
| `shared` | no | no | no | no | yes | yes |

Enforced by `@{project}/eslint-config` (`eslint-plugin-boundaries` element types per layer and `import/no-cycle`), run by `just lint`. A cross-slice import that bypasses `index.ts` fails `no-restricted-imports` (§4.5).

### 3.3 Package graph

`apps/*` → `ui`, `api-client`, `i18n`, `generated-types`, (`wasm-redactor`, `audio`: user web app only), (`charts` for the user web app and `wasm-graphics` for non-desktop apps by adoption). `ui` → `i18n`. `api-client` → `generated-types`. `i18n` → `generated-types`. `charts` → `ui`. `audio` → `generated-types`. `generated-types`, `wasm-redactor`, `wasm-graphics` → nothing in `web/`. No cycle; `tooling/*` are dev dependencies only. The graph is checked from `package.json` `dependencies` by `scripts/check_boundaries.sh` (change request X10) and from imports by ESLint.

### 3.4 Composition root and the feature-versus-entity rule

`main.tsx` and `app/` are the composition root: they construct the `QueryClient`, the router, the `ApiClient` (base URL from `import.meta.env.VITE_{PROJECT}_API_BASE_URL`, filled at build time from `{base_url_production}` / `{base_url_staging}`), and the session, and they pass them down through providers. No other file reads `import.meta.env`. The question "feature or entity?" is answered by mutation: code that changes server state is a feature; code that reads and renders one resource is an entity. This is the web form of `_cross_target` §3.4's Q0 (shared versus module), cited by `design-rules/_cross_cutting/feature-vs-entity.toml` through `[cross_cutting] must_read`.

---

## 4. Category inventory

### 4.1 Categories per layer

| Layer | Category folder | File pattern (primary export) | Example (synthetic) |
|---|---|---|---|
| app | `app/providers/` | `{Name}Provider.tsx` | `QueryProvider`, `SessionProvider` |
| app | `app/router/` | `router.ts`, `routeTree.gen.ts` (generated by the router plugin, exempt from comments) | — |
| app | `app/errors/` | `{Name}Boundary.tsx` | `RootErrorBoundary` |
| routes | `routes/` | TanStack file-route names: `__root.tsx`, `index.tsx`, `loans.overdue.tsx`, `loans.$loanId.tsx` | `loans.$loanId.tsx` (takeover page) |
| features | `features/{feature}/components/` | `{Name}.tsx` | `TakeoverButton`, `StaffMessageComposer` |
| features | `features/{feature}/hooks/` | `use{Name}.ts` | `useTakeOverTask` (a `useMutation`) |
| features | `features/{feature}/validation/` | `validate{Name}.ts` | `validateStaffMessage` (length ≤ the generated limit) |
| features | `features/{feature}/constants/` | `{name}Constants.ts` | `composerConstants` |
| entities | `entities/{entity}/queries/` | `{entity}QueryKeys.ts`, `use{Entity}.ts`, `use{Entity}List.ts` | `loanQueryKeys`, `useOverdueLoans` |
| entities | `entities/{entity}/parsers/` | `parse{Name}.ts` | `parseTaskResponse` (P10) |
| entities | `entities/{entity}/components/` | `{Name}.tsx` | `LoanStatusBadge`, `OverdueLoanRow` |
| shared | `shared/constants/`, `shared/hooks/` | `{name}Constants.ts`, `use{Name}.ts` | `routePaths`, `useDocumentTitle` |
| tests | beside the file | `{File}.test.ts(x)`; stories `{Name}.stories.tsx` | `TakeoverButton.test.tsx` |
| e2e | `apps/{app}/e2e/` | `{flow}.spec.ts` | `takeover.spec.ts` |

### 4.2 Package categories

| Package | Categories |
|---|---|
| `ui` | `tokens/` (`colors.css`, `spacing.css`, `typography.css`, `motion.css`, `tokens.ts` re-exporting their names), `tailwind/` (the preset), `primitives/{Name}/` (`{Name}.tsx`, `{Name}.stories.tsx`, `{Name}.test.tsx`), `motion/` (`useReducedMotion.ts`, `transitionTokens.ts`) |
| `api-client` | `client/` (`ApiClient.ts`), `errors/` (`ApiError.ts`, `toApiError.ts`), `headers/` (`buildHeaders.ts`), `ids/` (`newIdempotencyKey.ts`, `newCorrelationId.ts`), `session/` (`Session.ts`), `sse/` (`readEventStream.ts`, `SseEvent.ts`), `retry/` (`retryPolicy.ts`), `testing/` (MSW handlers typed by the generated types; exported from `@{project}/api-client/testing` only) |
| `i18n` | `locale/` (`negotiateLocale.ts`, `supportedLocales.ts`), `format/` (`formatMoney.ts`, `formatTimestamp.ts`), `errors/` (`errorMessageId.ts`), `provider/` (`I18nProvider.tsx`) |
| `wasm-redactor`, `wasm-graphics` | `worker/` (`{name}.worker.ts`), `client/` (`{Name}Client.ts`), `protocol/` (`{Name}Request.ts`, `{Name}Response.ts`), `pkg/` (built, ignored) |

### 4.3 File and declaration naming

File name = primary export name: `OverdueLoanRow.tsx`, `useOverdueLoans.ts`, `formatMoney.ts`, `loanQueryKeys.ts`. Component and type files PascalCase; hooks `use` + PascalCase; functions and constant objects camelCase; folders kebab-case. TanStack route files follow the router's naming (exempt from the file-equals-export rule; their export is `Route`). No TypeScript `enum` (use the generated string-literal unions and `as const` objects); no default export except where a tool requires one (`vite.config.ts`, `playwright.config.ts`, Storybook's CSF `meta`). Wire field names keep their snake_case spelling in TypeScript (the generated types follow serde); no camelCase mapping layer exists (P13: one representation per shared value; a mapping layer would be a second spelling to drift). The naming-translation row for `typescript` therefore reads "JSON spelling for wire fields, camelCase for local identifiers" (change request X3).

### 4.4 Primitive wrapping (P4) in TypeScript

Ids are branded strings at the edge: `type TaskId = string & { readonly __brand: "TaskId" }`, minted only by the entity parser that validated the syntax. Branded id types are declared once in `packages/generated-types/src/contracts/brands.ts` by the generator (one per kernel id of `_cross_target` §9.2.8), never hand-declared in an app. Money stays `{ minor_units: number, currency: string }` as generated, where `currency` is the ISO-4217 code from `market.toml [market] currency_iso_code` validated as three uppercase letters (never a literal union); it is rendered only through `formatMoney`, never divided inline.

### 4.5 The module-file rule (L-148) for TypeScript

The rule the brief cites as L-148 (a module file only declares and re-exports; one primary export per file) reads, for TypeScript:

- An `index.ts` is a **barrel only**: it contains `export { Name } from "./path/Name"` and `export type { Name } from "./path/Name"` lines and nothing else. No `export *` (it hides the public surface and defeats the boundary lint), no declaration, no side effect, no default export. ESLint enforces it with a dedicated rule in `@{project}/eslint-config` (an `index.ts` whose AST holds anything but `ExportNamedDeclaration` with a `source` fails).
- Barrels exist at exactly three levels: a package's `src/index.ts` (its `exports` entry), a feature's `features/{feature}/index.ts`, an entity's `entities/{entity}/index.ts`. A category folder has no barrel; deep imports across slices fail `no-restricted-imports`.
- One primary export per file. The only secondary exports allowed are the props type of a component (`OverdueLoanRowProps`) and the variants type of a primitive. A second component, hook or function in the same file is private (not exported) or moves to its own file.

### 4.6 rust-backend categories deliberately not used

`domain/`, `application/`, `infrastructure/` layers, repositories, use cases, aggregates, commands and their errors: the backend decides; the thin client reads, renders and relays (as kotlin-app D4). A `services/` or `repositories/` folder in an app fails the layer lint. Builder, strategy and factory patterns are not used; a React hook is the unit of reuse.

---

## 5. Dependency firewall

### 5.1 Principle

P2 in the web idiom: every third-party library has one owner package; everything else uses the owner's API. The apps name directly only React, React DOM and the two TanStack libraries (the framework itself, as kotlin-app names Compose); every other runtime library is named by exactly one package. Versions are exact pins (no `^`, no `~`) in the owning `package.json`, pinned at generation time and recorded in `stack/react-web/design-rules/_cross_cutting/external-dependencies.toml` (the L-107 approach).

### 5.2 Library shortlist (purpose, owner, who may import)

| Library | Purpose | Owner | Who may import |
|---|---|---|---|
| `react`, `react-dom` | UI | apps, `ui`, `charts` | every package with components |
| `@tanstack/react-router` + its Vite plugin | typed file routes, typed search params, loaders | apps (`app/`, `routes/`) | apps only |
| `@tanstack/react-query` | server cache, mutations, retries off by default (the api-client retries) | apps | `app/`, `entities/*/queries`, `features/*/hooks` |
| `tailwindcss` (+ its Vite plugin) | utility CSS over design tokens | `ui` (preset) | apps consume the preset; no app config of its own |
| `@radix-ui/react-*` | accessible primitives | `ui` | `ui` only |
| `react-intl` (FormatJS) + `@formatjs/cli` (dev) | ICU messages, extraction, precompile | `i18n` | `i18n`; apps use `useIntl`/`FormattedMessage` re-exported by `i18n` |
| `wasm-bindgen` output | the redactor glue | `wasm-redactor` | `wasm-redactor` only |
| `vitest`, `@testing-library/react`, `@testing-library/user-event`, `jsdom` | unit and component tests | `tooling` (dev) | test files |
| `msw` | typed HTTP mocks | `api-client/testing` (dev) | test files and Storybook |
| `@playwright/test`, `@axe-core/playwright` | e2e, accessibility, header checks | apps (dev) | `e2e/` |
| `storybook` (+ the React-Vite framework, the a11y addon) | design-system catalogue and interaction tests | `ui` (dev) | `*.stories.tsx` |
| `eslint`, `typescript-eslint`, `eslint-plugin-boundaries`, `eslint-plugin-import-x`, `eslint-plugin-jsx-a11y`, `eslint-plugin-react-hooks`, `prettier` | lint and format | `tooling/eslint-config` (dev) | config only |
| `web-sys` WebGPU bindings (Rust, in `webgpu-infrastructure` only; not in `web/`) | WebGPU called directly (L-150) | the `graphics` target | that crate only (deferred, §11.4); `wgpu` is banned everywhere (L-150) |

Nothing else at launch: no form library, no global store (Redux, Zustand), no date library (`Intl` and `Temporal` when every supported browser ships it), no CSS-in-JS, no HTTP library (the platform `fetch`), no SSE library (§10.4), no worker-RPC library (each worker has a typed discriminated-union protocol).

### 5.3 Banned (never added, scanned for)

`[banned.any_client]` items (ads, push, analytics, crash reporting, payment-provider SDKs), plus, for this target: `axios` and every HTTP wrapper (one client, `api-client`); `socket.io` and every WebSocket client (D9); `@microsoft/fetch-event-source` and `eventsource` polyfills (one in-repo reader, §10.4); `js-cookie` and any cookie helper; `localforage` and storage wrappers for credentials; `dangerouslySetInnerHTML` outside a Trusted Types policy (none at launch); `eval`, `new Function`, string `setTimeout`; any model or provider SDK (`[banned.model_provider]`); `wgpu` and any cross-platform GPU layer, in any package or in the crates `web/` consumes (L-150); a WebGL renderer in TypeScript or Rust (§11.4: WebGPU only).

### 5.4 Enforcement

`just lint` runs ESLint (`no-restricted-imports` with the owner table, `boundaries/element-types`, the L-148 barrel rule, `jsx-a11y`, the no-inline-literal rules of §10.8), `tsc --noEmit` per package, and `pnpm -r exec -- depcheck`-equivalent owner check in `tooling/eslint-config` (a package that names a library it does not own fails). The compliance prompt carries one row per banned group.

---

## 6. Element types and comment syntax

### 6.1 Element mapping (the `typescript` column of `_element_map.toml`, change request X3)

| rust-backend element file | react-web element file | TypeScript construct | Syntax |
|---|---|---|---|
| `module.toml` | `file.toml` | the file header of every hand-written `.ts`/`.tsx` | `/* … */` block before the first import, bare lines (no ` * ` prefix), as Kotlin's header |
| `struct.toml` | `type.toml` | `type` aliases and `interface`s (props types included) | TSDoc `/** … */`, ` * ` on every line |
| `enum.toml` | `union.toml` | discriminated unions and `as const` objects (`ApiError`, `SseEvent`, `TransitionToken`) | TSDoc |
| `trait.toml` | — | (no TS equivalent at launch; an `interface` that a class implements takes `type.toml`) | — |
| `method.toml` | `method.toml` | members of the rare class (`ApiClient`, `Session`) | TSDoc |
| `function.toml` | `function.toml` | top-level functions that are not components or hooks | TSDoc |
| — | `component.toml` | a React function component | TSDoc |
| — | `hook.toml` | a `use*` function | TSDoc |
| — | `route.toml` | the `Route` export of a file route | TSDoc |
| `inline-field.toml` | `inline-property.toml` | a property of a type or props type | one-line TSDoc |
| `inline-variant.toml` | `inline-member.toml` | one member of a union or `as const` object | one-line TSDoc |
| `inline-constant.toml` | `inline-constant.toml` | a top-level `const` holding a configuration value | two-line TSDoc (`description - justification` / `Used by: …`) |
| — | `message-entry.toml` | one ICU message in `messages/en.json` | the `description` field of the FormatJS extracted format (JSON holds no comments), ≥ 40 characters |

Exempt: everything under `packages/generated-types/src/**`, `packages/*/pkg/**`, `routeTree.gen.ts`, test files and stories (file header only). Private (non-exported) helpers take one TSDoc line and no stakeholder block, as the rust `[private_helpers]` rule.

### 6.2 Rendering rules

Cited, never restated: `[cross_cutting] must_read = [".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml", ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml", ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml", ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml"]`. The `typescript` row this target asks `_rendering.toml` to carry (X3): file header `/* … */` with bare lines; element docs TSDoc with ` * `; `no_block_tags = true` (no `@param`, `@returns`, `@throws`: TSDoc block tags swallow the following lines, so the stakeholder lines would become the last tag's body; `Parameters:`, `Returns:`, `Errors:` are labelled sections as in Kotlin); stakeholder line ` * Created_on: {date}` in TSDoc and bare `Created_on: {date}` in the header; line length 100 (Prettier `printWidth`); exemptions as §6.1.

### 6.3 Stakeholder metadata block

Every element template ends with one `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry where rust-backend puts order 9. The generator expands the eight lines (`Created_on`, `Created_by`, `Updated_on`, `Updated_by`, `Reviewed_by`, `Review_date`, `Domain_expert`, `Related_tickets`) from `config/developer.toml`, `config/reviewer.toml` and `config/mode.toml` exactly as for the other languages; dates read like `27th-Oct-2026`; `Related_tickets` is `N/A` (L-06). `stack/react-web/comment-conventions/formatting.toml [domain_expert_defaults]` sets per-layer roles (`routes`, `features`: `Product Owner`; `entities`, `api-client`: `Tech Lead`; `ui`: `Design Lead`).

A component, as the generator renders it (synthetic):

```tsx
/*
# Overdue Loan Row
One row of the staff console's overdue queue: the loan's kind, status, age and the takeover entry.

## Architecture Layer: entities
## Bounded Context: loan
## Team: AI Developer
*/
import { FormattedMessage } from "@{project}/i18n";
import { Badge } from "@{project}/ui";
import type { LoanId } from "@{project}/generated-types";
import type { Loan } from "../model/Loan";

/**
 * Purpose: Renders one overdue loan (for example a print-book loan two weeks past its due date) as a
 * table row with its status badge and relative age, so a staff member can pick the oldest first.
 *
 * Props: `loan` - the parsed loan; `onOpen` - called with the loan id when the row is activated.
 *
 * State: Stateless; every value comes from props, and activation is a callback.
 *
 * Accessibility: The row is a link with the loan kind as its accessible name; the status badge has
 * a text label, never colour alone; the row meets the 24 by 24 CSS pixel target size.
 *
 * Strings & Tokens: `queue.row.age`, `loan.kind.*`; tokens `--color-surface`, `--space-3`.
 *
 * Created_on: 27th-Oct-2026
 * Created_by: {developer.name}
 * Updated_on: N/A
 * Updated_by: N/A
 * Reviewed_by: Tech Lead
 * Review_date: N/A
 * Domain_expert: Product Owner
 * Related_tickets: N/A
 */
export function OverdueLoanRow({ loan, onOpen }: OverdueLoanRowProps) { /* … */ }
```

(`{developer.name}` stands for the value the generator reads from `config/developer.toml`.)

### 6.4 Section sets per element

- `component.toml`: `Props:`, `State:` (stateless or which state, hoisted where), `Rendering:` (memoisation, keys, suspense and error boundaries), `Accessibility:` (role, name, keyboard path, focus management, target size, contrast), `Motion:` (which transition token, reduced-motion behaviour), `Strings & Tokens:` (message ids and token names used: the declared list the no-inline-literal scan reads).
- `hook.toml`: `Query Key:` or `Mutation:` (key factory, invalidations), `Errors:` (which `ApiError` variants and which message ids), `Idempotency:` (mutations: where the key is minted and kept across retries).
- `route.toml`: `Path & Search Params:`, `Loader:` (queries ensured), `Pending & Error:`.
- `union.toml`: `Variants:`, `Unknown Handling:` (every generated enum has `Unknown`; the UI renders a neutral state).
- `function.toml`/`method.toml`: rust-backend's sections minus `Generics:`/`Lifetimes:` (TypeScript generics go in `Type Parameters:`), plus `Threading:` renamed `Execution Context:` (main thread, worker, worklet).
- Word minimums copy the rust-backend analogue of each element per section, as kotlin-app §8 does; the new sections take kotlin-app's table values (`State`, `Accessibility`, `Motion` 25 words; per-entry lists 10 words per entry).

---

## 7. File inventory (the `stack/react-web/` config folder; estimates, fixed at generation)

| Sub-folder | Files (estimate) | Content |
|---|---|---|
| `folder-structures/` | ~30 | `web-workspace.toml` (§2.1), one file per app layer category (§4.1), one per package (§4.2), `generated.toml` (§2.5), `wasm.toml` (§2.4) |
| `design-rules/` | ~45 | `_cross_cutting/` (`layer-dependencies`, `feature-vs-entity`, `module-files` (L-148), `no-inline-literals`, `naming`, `external-dependencies`, `security-headers`, `performance-budgets`, `accessibility`, `motion`, `i18n`, `testing`), one rule per category of §4.1–§4.2 with 6–10 keyed rules, `api-client/` rules (`envelope`, `errors`, `idempotency`, `session`, `sse`, `retries`), `wasm/` rules (`redactor`, `graphics-adoption`) |
| `code-structures/typescript/` | ~30 | one template per category with a full commented `output_example` |
| `comment-structures/` | ~70 | per category the element files of §6.1 that occur there, `composition_root/` fallbacks, `comment-conventions/{formatting,none-vs-na}.toml` |
| `compliance-test-prompts-for-llm-agent/` | 1 | the source shape, one row per rule, the four `_cross_target` citation rows, the "mechanical checks first" paragraph |

No `shared/_template` mirror (`mirror = false`): the target has no module/shared split.

---

## 8. Depth calibration

| Sub-folder | Match in depth | New section types |
|---|---|---|
| `folder-structures/` | `stack/rust-backend/folder-structures/domain/models/value_objects.toml`; kotlin-app's feature-module files | `[package]` (name, `exports`, allowed dependencies) instead of `[crate]`; `[barrel]` (the L-148 barrel of the slice) |
| `design-rules/` | `stack/rust-backend/design-rules/_cross_cutting/no-inline-literals.toml`, `layer-dependencies.toml`, `dependencies/external-dependency-wrapping.toml` | `[accessibility_rules]`, `[motion_rules]`, `[csp]`, `[budgets]` tables |
| `code-structures/typescript/` | `rust/modules/_template/application/orchestration/services.toml` | `[imports] order` (React, TanStack, `@{project}/*`, relative), `[exports]` (one primary) |
| `comment-structures/` | `modules/_template/domain/errors/enum.toml`; kotlin-app `composable.toml` for components | the §6.4 sections |
| compliance | `design-rules-compliance-prompts.md` | rows for catalogs (parity of every locale of `market.toml [market] locales`, ICU placeholders), headers, budgets, barrels |

---

## 9. Boundary obligations (from `stack/_cross_target/`)

### 9.1 Obligations per contract

| Concern | What react-web honours | Owner |
|---|---|---|
| Wire contract (user web app) | Every rule of `wire-contract.toml` as a client: `/api/v1` paths from the generated `PATH_*` constants, never spelled; `Authorization: Bearer`; `X-Correlation-Id` minted per operation (`crypto.randomUUID()`, the hyphenated text form); `X-Protocol-Version` from the generated `PROTOCOL_VERSION`; `X-App-Version` as `{project}-web/<version>`; `X-Device-Id` (one per sign-in, minted with the session and held in memory, so each web sign-in is a device row); `Idempotency-Key` on **every** POST, minted once per logical operation and kept across every retry of it; the envelope and `details` only for `VALIDATION_FAILED`; cursor pagination with `page_size` ≤ the generated `MAX_PAGE_SIZE`; bodies ≤ `MAX_JSON_BODY_BYTES`, audio ≤ `MAX_AUDIO_CHUNK_BYTES`, checked before sending (413 never expected); 426 renders the update-required state; 429 waits `Retry-After` (L-137 limits: OTP verify 5 wrong codes then a new session, 120 per minute per user elsewhere); a 404 on a foreign id is rendered as "not found", never "forbidden" (L-138). The browser cannot set `User-Agent`; change request X5 records that | `_cross_target` defines, backend serves |
| Staff tree (staff console) | The same header, envelope, error, idempotency and limit rules (the backend applies its middleware to the whole `/api/v1` tree), staff DTOs from `generated-types/src/staff`, the staff paths from generated constants (B1), SSE per §10.4 | rust-backend |
| Model opacity | User web app and shared packages: the `[grep_patterns]` list applies in full. Staff console: the `provider_words` key applies in full (no vendor name in source; model metadata arrives as data); the `identifiers` key is allow-listed for `web/apps/staff-console/**` and `web/packages/generated-types/src/staff/**` only (proposed in L-149) | `_cross_target` |
| Error codes | The `ErrorCode` union is generated from the registry; every code has a message in every UI locale of `market.toml [market] locales` (the parity check); `message` from the server is never rendered; unknown codes render the generic message with the correlation id | `_cross_target` |
| Shared vocabularies | The `typescript` column (X3) is the generated projection; money rendered with `Intl.NumberFormat(locale, { style: "currency", currency })` from minor units, where `locale` is one of `market.toml [market] locales` and `currency` is `market.toml [market] currency_iso_code`; timestamps as unix ms; the UI locale set is `market.toml [market] locales` (S-51), never a compiled-in tag | `_cross_target` |
| Security and privacy | No secret in any bundle (only the public base URL); the `[pii_patterns]`/`[secret_patterns]` scans cover `web/`; no third-party analytics; the headers of §9.5; the bearer in memory only | `_cross_target` |
| Redaction | User web app: text a user types or speaks that leaves the browser (messages, task goals) passes rust-sdk's `Redactor` in the worker first (§10.6); secret classes become `<SECRET>`, task identifiers become numbered placeholders whose map stays in the worker's memory (L-139: only the device side mints placeholders; the browser session is a device side under L-149). Staff console: redacts nothing it sends (staff text is not user PII input) and never logs a field outside the allow-list | `_cross_target`, rust-sdk |
| Observability | The correlation id is shown as the "reference id" on every error; the browser console logs only allow-listed fields in development builds and nothing in production; no telemetry at launch, so `PATH_TELEMETRY` is not called | `_cross_target` |
| Versioning | `X-Protocol-Version` sent and compared; the WASM seam `wasm_api_version()` compared on worker start with the expectation committed in `wasm-redactor`, a mismatch reported as `SDK_API_MISMATCH` (X7) | `_cross_target`, rust-sdk |
| Product scope | Staff console: the staff tree only. User web app: the browser-carryable subset of §1 item 2 (the app's data: `product/features/feature-scope.toml`), phase 1, behind the `FEATURE_*` flags of `HandshakeResponse` | `_cross_target` §1.1 |

### 9.2 Registry row and scope verdicts (onboarding steps 3–5)

Registry row (`repo.toml [targets.react-web]`): `roots = ["web/"]`, `languages = ["typescript"]`, `builds = ["web"]`, `status = "later"` until `stack/react-web/` exists, `mirror = false`. `[tree] root_entries` gains `"web/"`. `[dependency_flow.edges]` gains `react-web → _cross_target` (generated contracts types), `react-web → rust-sdk` (the built wasm package only), `react-web → rust-backend` (the generated staff types only; HTTP at run time is not a source edge), and, when the `graphics-core` target is onboarded, `react-web → graphics-core` (the built web renderer package only, L-150). Each edge is artefact-only: `check_boundaries.sh` fails any `package.json` dependency, TS import specifier, `tsconfig` path or Vite alias under `web/` that resolves outside `web/`.

| Rule (`rule_id`) | Verdict for `react-web` | Reason |
|---|---|---|
| `cross-target-rules` | binds | every registry id |
| `monorepo-layout` | binds; `[android_build]` excludes it | §2.1: `web/` builds with pnpm and Vite, never Gradle |
| `contracts-workspace` | binds | its Q0 "never copied into a workspace" governs the generated types |
| `cross-workspace-owners` | binds; `[banned.model_provider]` and `[banned.any_client]` bind it; `[banned.single_client_path]` **excludes it** (L-149 names `react-web` and this scope: the web target holds the browser HTTP client by design); `[banned.rust_workspaces]` excludes it (§2.4: `web/` has no Cargo manifest; the WASM crates live in `sdk/` and in the `graphics-core` workspace); `[banned.android_manifests]` excludes it (§1.3) | as stated |
| `generated-artefacts` | binds | §2.5 rows |
| `project-identity` | binds | `@{project}/*` scope, `{display_name}` in `app.name` only |
| `naming-translation` | binds | owes the `typescript` column (X3) |
| `principle-matrix` | binds every row P1–P13 | P1 layers §3; P2 §5; P3 §10.8; P4 §4.4; P5 one `ApiError` union per client package; P6 constants beside their widest consumer, wire values generated; P7 §4.3; P8 §6; P9 §3.4; P10 entity parsers; P11 features meet only in routes; P12 the deferrals of §11.4 and §5.2; P13 §4.3 |
| `wire-contract` | binds | the user web app is a client under L-149; `[clients] permitted` gains `react-web` (X5) |
| `model-opacity` | binds; `[grep_patterns]` binds it with the staff allow-list of §9.1 (L-149) | safety-critical: L-149 is its ledger row |
| `uniffi-contract` | excludes | §9.2.3: a browser has no UniFFI host; the WASM seam is separate (X7) |
| `c-abi-contract` | excludes | §9.2.4: no C host in a browser |
| `versioning-compatibility` | binds | protocol version, plus a new `[[seams]]` row for WASM |
| `shared-vocabularies` | binds | `typescript` column, projection `contracts/xtask export-ts-types` |
| `error-code-registry` | binds | the generated `ErrorCode` union |
| `security-privacy` | binds; `[play_policy]` excludes it | §1.3: Android only |
| `redaction` | binds; `[redaction_points]` binds it (L-149: the browser runs redaction point 1 through rust-sdk's own code) | safety-critical |
| `observability-correlation` | binds | correlation id and log allow-list |
| `cross-language-comments` | binds | owes `typescript` rows in `_element_map` and `_rendering` |
| `feature-scope` | binds | owes a web column in `[[features]]` (the §1 list) |

### 9.3 Forbidden edges (react-web's part of `[forbidden_edges]`)

`web/ → backend/`, `web/ → sdk/`, `web/ → contracts/`, `web/ → android/`, `web/ → c/`, `web/ → workers/` as source, path or manifest edges; and every other target → `web/` except the two named exceptions in `monorepo-layout.toml [forbidden_edges] targets_to_web`: `desktop -> react-web` as the built `dist` only, and `browser-extension -> react-web` as source from `web/packages/*` only. Inside `web/`: `packages/* → apps/*`; `apps/staff-console`, `apps/web` and `apps/desktop` share only packages; `apps/desktop` may import `@{project}/*` packages, `@tauri-apps/api` and its own `transport/`, never `FetchTransport`, `wasm-redactor` (the core redacts) or `audio` (no microphone capture in v1), and opens no SSE or WebSocket; `extensions/* → packages/*` only through their `exports` and never `apps/*`; `apps/*` never import `extensions/*`; an extension never imports another extension; an app → `packages/*/src/**` deep paths; `apps/staff-console → wasm-redactor, audio` (no consumer, and the staff bundle stays small); anything → `generated-types` other than through its `exports`; `generated-types/src/staff/**` imported from `apps/web`, `apps/desktop` or from a shared package other than `api-client` (staff DTOs stay in the staff console's reach).

### 9.4 Change requests this blueprint raises (never applied silently)

Against `_cross_target`:

- **X1** Registry row, `[tree] root_entries` `"web/"`, edges and forbidden edges of §9.2–§9.3; `[justfile_recipes.fan_out.web]` and `[ci.jobs.web]` (§12) when the row turns active; replace §11's "staff console outside this repo" bullet and amend D37 to "lives in `web/apps/staff-console`".
- **X2** Every scope verdict of §9.2, the `[banned.single_client_path]` exclusion and the two safety-critical inner-scope changes (`[grep_patterns]` allow-list, `[redaction_points]`) citing L-149.
- **X3** `typescript` cells in `_element_map.toml`, `_rendering.toml`, `shared-vocabularies.toml` (projection: `contracts/xtask export-ts-types`) and `naming-translation.toml` (§4.3).
- **X4** `generated/artefacts.toml` rows of §2.5 and the `.gitignore` lines.
- **X5** `wire-contract.toml [clients] permitted += ["react-web"]` (user web app only), and a browser note: `User-Agent` is not settable, so the web client sends `X-App-Version: {project}-web/<version>`; the backend's CORS layer must allow the request headers and expose `X-Correlation-Id`, `Retry-After`, `Deprecation`, `X-Protocol-Version`.
- **X6** `contracts-workspace.toml`: an optional cargo feature `ts-export` on the three contracts crates whose derive comes through the serialization owner `shared-serialization` (tier-1 facade re-exporting `ts_rs`), off in every normal build; only `contracts/xtask` turns it on. The "std + thiserror + serialization owner" rule holds for every build but the export run.
- **X7** `versioning-compatibility.toml [[seams]]` row `wasm` (`wasm_api_version() -> u32`, home `shared-wasm-bindings`).
- **X8** `project-identity.toml [enforcement] positions` gains the package scope `@{project}/`.
- **X9** `[justfile_recipes.by_workspace]` gains `export-ts-types` (contracts), `export-staff-ts-types` (backend), `build-wasm-redactor` (sdk), `build-graphics-web` (the `graphics` workspace, deferred, L-150); `check-drift` gains the two TS outputs.
- **X10** `scripts/check_boundaries.sh` reads `web/**/package.json` dependencies (`workspace:` only for `@{project}/*`; no `file:`/`link:`), `tsconfig` `paths`, and import specifiers.

Against `rust-backend`:

- **B1** `backend/xtask export-staff-ts-types`: ts-rs over the staff DTOs (the staff tree's requests and responses, `StaffEvent`) and the staff path constants, written to `web/packages/generated-types/src/staff/`, behind a `ts-export` feature through the backend's serialization owner.
- **B2** The staff SSE route (a `STAFF_STREAM_ROUTE` constant and its handler returning `StaffEvent` frames; rust-backend E3 describes it, the code has the DTO but no route yet).
- **B3** CORS: origins from configuration per environment (the constant list holds only a development origin today), request headers += `Idempotency-Key`, `X-Device-Id`, `X-Protocol-Version`, `X-App-Version`; `Access-Control-Expose-Headers` for the four response headers of X5; the client tree too once L-149 is confirmed.
- **B4** Staff sign-in by OpenID Connect (L-152): a staff-tree route that takes the authorization code result (the ID token, with the nonce the console sent), verifies issuer, audience, signature, expiry and nonce, maps the subject to a staff principal the backend holds, and returns the backend's own short-lived staff bearer; the identity provider's details and the session lifetime carry `[confirm] (S-34)`.
- **B5** The user SSE route (L-153): a fetch-streamed `text/event-stream` route on the client tree, `Authorization: Bearer`, no cookie, no ticket parameter, carrying only events of the caller's own tasks, approvals and messages (L-138), with keep-alive comments; its path constant and event DTOs go in `shared-api-presentation` (a `contracts/` change through `wire-contract.toml`, so the generated types cover it); the device keeps its WebSocket.

Against `rust-sdk`:

- **S1** `sdk/crates/shared/wasm/bindings` (`shared-wasm-bindings`), `wasm-bindgen` as a named exception confined to it (as `uniffi` is to bindings crates), `wasm32-unknown-unknown` in `sdk/rust-toolchain.toml`, `sdk/xtask build-wasm` (build, `wasm-bindgen --target web`, `wasm-opt -Oz`, size gate, copy into `web/packages/wasm-redactor/pkg/`) with `wasm-bindgen-cli` and `wasm-opt` as build-only tools, and the closure check of §2.4.

### 9.5 Security headers

One header set per app in `apps/{app}/security-headers.ts`, used by `vite preview`, asserted by a Playwright test against the preview build, and set at the CDN edge of the static hosting :

| Header | Value |
|---|---|
| `Content-Security-Policy` | `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' {base_url}; worker-src 'self'; media-src 'self' blob:; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'; upgrade-insecure-requests` (`{base_url}` is the build's backend origin; `'wasm-unsafe-eval'` only in the user web app and in an app that adopts `wasm-graphics`; if a Radix primitive injects a `<style>` element, its hash is added to `style-src`: the CSP is hash-based, because a static build behind a CDN has no per-response nonce ) |
| Trusted Types | `trusted-types 'none'`: no policy at launch, so every DOM sink that takes HTML or a script URL throws; a later policy is a reviewed rule change |
| `Cross-Origin-Opener-Policy` | `same-origin` |
| `Cross-Origin-Embedder-Policy` | not sent at launch (no `SharedArrayBuffer` need); `require-corp` only for a page whose `wasm-graphics` build uses threads (§11.4; none planned) |
| `Cross-Origin-Resource-Policy` | `same-origin` |
| `Referrer-Policy` | `no-referrer` |
| `X-Content-Type-Options` | `nosniff` |
| `Permissions-Policy` | staff console: every feature `()`; user web app: `microphone=(self)` and every other `()` |
| `Strict-Transport-Security` | `max-age=63072000; includeSubDomains` (set by the host) |

Files are served with content-hashed names and `Cache-Control: public, max-age=31536000, immutable`; `index.html` with `no-cache`.

---

## 10. Client architecture

### 10.1 Thin client

The apps hold no domain model of their own: entity parsers validate what the backend sent (P10) and components render it; features call one mutation each. TanStack Query is the only server-state cache (`staleTime` per entity constant; `retry: false`, because `api-client` owns retries and their idempotency); UI state lives in components and in typed URL search params (filters, the selected task), so a reload or a shared link restores the view.

### 10.2 Generated types (`just export-ts-types`, `just export-staff-ts-types`)

ts-rs is chosen over JSON-Schema generation. It reads the serde attributes the wire already uses (`rename_all = "snake_case"`, `tag = "type"`, `transparent`, `#[serde(other)] Unknown`) and emits the exact TypeScript shape in one step inside the Rust build; the JSON-Schema route needs a schema derive on the same types (the same dependency cost in `contracts/`), then a Node generator, and loses fidelity on internally tagged enums and `Option` versus absent fields. Rules: `i64`/`u64` fields map to `number`, and every entity parser asserts `Number.isSafeInteger` (unix ms and minor units are below 2^53); every DTO enum includes `"unknown"` as the generated fallback; the generator also writes the `PATH_*`, header, limit and protocol constants, the branded id types (§4.4) and the `ErrorCode` union from the same registry that writes `error_codes.json`. Output is committed and drift-checked; the generated files carry a "generated, do not edit" header and no stakeholder block.

### 10.3 Session and auth

The bearer token lives in a closure inside `api-client`'s `Session` (`setToken`, `clear`, `authorize(headers)`); components never read it. No token in browser storage and no cookie; the one-time PKCE values of amended L-152 are the only stored values, deleted on the callback. Consequences, stated as decisions: a reload or a new tab signs in again (L-149; accepted by the owner); a 401 `UNAUTHENTICATED` or `TOKEN_EXPIRED` clears the session and routes to sign-in, keeping the current URL in the search params. The staff console signs in with OpenID Connect (L-152): it runs the authorization-code flow with PKCE against the company identity provider (a `code_verifier`, `state` and `nonce` kept in `sessionStorage` for the one redirect only, read once on the callback and deleted, per amended L-152; never a token), sends the resulting ID token to the backend's staff sign-in route (B4), and keeps only the backend's short-lived staff bearer it gets back; the identity provider's token is never used as the API bearer and is dropped after the exchange. Provider details and session lifetime `[confirm] (S-34)`; on expiry the console re-runs the flow, which the provider's own session usually completes without a prompt. CSP `connect-src` and `form-action` gain the provider's origins for the staff console only `[confirm] (S-34)`. The user web app signs in with the phone OTP flow of the wire (`PATH_SESSION_LOGIN`, `PATH_SESSION_VERIFY`), respecting L-137 (5 wrong codes spend the challenge; the UI starts a new login, never retries a code automatically).

`api-client` exposes `ApiTransport` (the typed operation surface: one method per operation the features call), `ApiOperation`, `ApiResult` and the `ApiError` union; `createApiClient({ transport })` takes the port. `FetchTransport` is the default for `apps/web` and `apps/staff-console` and keeps the HTTP path, headers, idempotency, retry and SSE code. `apps/desktop` provides `TauriTransport` (`web/apps/desktop/src/transport/tauri.ts`) using `@tauri-apps/api/core` (`invoke`) and `@tauri-apps/api/event` (`listen`); it maps an operation to one shell command and does not retry (the core owns retries and idempotency). `apps/desktop` may not import `FetchTransport`, call `fetch`, open a `WebSocket` or an `EventSource`; an ESLint rule in `web/eslint.config.js` enforces it. `api-client` also exposes a `TokenStore` port (`load`, `save`, `clear`) on `Session` and stays DOM-free (no `window`/`document`, `fetch` and `crypto` only) so it runs unchanged in a service worker; the web apps pass the in-memory store, the extension passes a `storage.session` store. No `api-client` dependency on a browser-extension API.

### 10.4 Streaming (SSE over fetch)

`readEventStream(response.body)` pipes through `TextDecoderStream` and an in-repo `text/event-stream` parser (fields `event`, `data`, `id`, `retry`; comment lines as keep-alives) and yields `SseEvent` values parsed into the generated `StaffEvent` union (`Unknown` kept). The request is `fetch(url, { headers: { Authorization, Accept: "text/event-stream", X-Correlation-Id }, signal })`, never `EventSource` (which cannot set headers) and never a token in the query. Reconnect: jittered backoff with a cap; on every (re)connect the console refetches the overdue queue and the open loan's messages by cursor before trusting the stream, so a missed frame costs nothing (the D39 pattern). The stream is aborted on sign-out, route leave and `pagehide`; one stream per tab.

The user web app has no WebSocket (D9: the browser cannot set `Authorization` on the upgrade). It reads the user SSE route of L-153 (change request B5) with the same reader, the same rules and the same refetch-on-reconnect (`PATH_TASKS` and `PATH_MESSAGES` by cursor); there is no polling.

### 10.5 Errors, idempotency, retries

`ApiError` is one discriminated union (`{ kind: "api", status, code, details, correlationId } | { kind: "network" } | { kind: "aborted" } | { kind: "parse" }`). A mutation mints its `Idempotency-Key` when the user acts and keeps it in the mutation's variables, so every retry (automatic on 429/503 and on network loss, honouring `Retry-After`, capped) reuses it; a 409 `IDEMPOTENCY_CONFLICT` is a bug report, never retried. GETs retry on network loss only.

### 10.6 WASM redactor (user web app)

`packages/wasm-redactor` lazily creates one module Worker (`new Worker(new URL("./worker/redactor.worker.ts", import.meta.url), { type: "module" })`) on the first text submission, instantiates the wasm with streaming compilation, checks `wasm_api_version()`, and answers `redact(text, taskId?)` and `detokenise(text, taskId)` over a typed message protocol. The per-task placeholder map lives only in the worker's memory and is dropped on sign-out; a reload loses it, so older agent text keeps its placeholders (accepted). If the worker or the module fails to load, the composer refuses to send and shows the error with its reference id: no unredacted text leaves the browser.

### 10.7 Internationalisation

`react-intl` with ICU messages, one catalog per locale of `market.toml [market] locales` per app and per package with UI text (`en.json` is the source); extraction with `@formatjs/cli` and precompiled ASTs at build (no runtime parser). Locale negotiation: the user's choice (in memory, plus the URL `?lang=` for sharing) → `navigator.languages` → the market default locale. `lang` and `dir` set on `<html>`. A parity check (`just lint`) fails a key missing in any locale and an ICU placeholder set that differs between locales, as kotlin-app's `localeParityCheck`. Error text comes from `error.{CODE}` ids, one per generated `ErrorCode`.

### 10.8 Design tokens, no inline literals, accessibility

Colours, spacing, radii, typography, z-index, breakpoints and motion durations are CSS custom properties in `packages/ui/tokens/`, exposed through the Tailwind preset; ESLint fails Tailwind arbitrary values (`[#…]`, `[13px]`), a hex or `rgb(` literal in TSX, and a JSX text literal outside a message. Light and dark themes switch token values only. WCAG 2.2 AA is the bar: contrast checked in Storybook's a11y addon and by axe in Playwright on every route; focus visible and not obscured (2.4.11); target size at least 24×24 CSS px (2.5.8); dragging has a single-pointer alternative (2.5.7); consistent help and redundant entry for the sign-in flow (3.2.6, 3.3.7); accessible authentication without a cognitive test (3.3.8: the OTP field allows paste and autofill `one-time-code`).

The desktop app carries the same bar plus the desktop-specific checks: keyboard-only operation, visible focus not obscured by the tray or window chrome, 200% text and 200% OS scaling, Windows high-contrast (`forced-colors`), reduced motion, a screen-reader name for every control and a Narrator walkthrough script per release. The tray menu and the window title are the only native labels; the UI sets the tray labels through a `shell_set_tray_labels` command on mount and on locale change.

### 10.9 Browser-native audio (user web app)

Capture: `getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } })` → an `AudioWorklet` → WebCodecs `AudioEncoder` (`codec: "opus"`, mono, 20 ms frames) → an in-repo Ogg page writer → a `Blob` of type `audio/ogg`, matching the app's audio format (`[values.audio]`, when it defines it) (`_cross_target` §9.2.8) so the backend forwards it untranscoded. Fallback where `AudioEncoder` lacks Opus: `MediaRecorder` with `audio/ogg;codecs=opus` when `isTypeSupported` says so; otherwise the recorder is hidden with an explanation (browser matrix ). The upload is `PATH_COVERS` multipart (the app's audio-upload route; `PATH_RECEIPTS` is the separate recordings-list route) with the `metadata` part, size-checked against `MAX_AUDIO_CHUNK_BYTES`. This replaces the sdk's Opus path in the browser; no wasm codec is shipped.

---

## 11. Graphics and animation

### 11.1 UI motion

Transitions, micro-interactions and route changes use CSS transitions and keyframes on `transform` and `opacity` only, or the Web Animations API (`element.animate`) for sequenced motion; both run on the compositor. Route changes may use the View Transitions API where the browser supports it, falling back to no transition. Durations and easings are motion tokens (`--motion-duration-short`, `--motion-ease-standard`); an animation of `width`, `height`, `top`, `left` or any layout property fails a lint rule. Every animation honours `prefers-reduced-motion: reduce` (the token set collapses to 0 ms or a fade, and `useReducedMotion` gates WAAPI calls); no motion conveys information alone. WASM is never used for DOM animation.

### 11.2 Ordinary charts and visualisation

SVG for charts up to a few thousand marks (accessible: each chart has a title, a description and a data-table alternative), Canvas 2D from TypeScript above that, both in `packages/charts`, styled from tokens, with no chart library until a chart needs one (P12; the library then gets an owner row in §5.2).

### 11.3 Heavy rendering

Tens of thousands of points, custom scenes or 3D are built first in TypeScript (Canvas 2D, or SVG with virtualisation). A feature moves to §11.4 only under its adoption rule; hand-written WebGL from TypeScript is not a middle tier (one GPU path per platform, L-150).

### 11.4 Optional `packages/wasm-graphics` (L-150)

- **What.** The web renderer of L-150: a thin Rust renderer (`webgpu-infrastructure`, exported by `webgpu-presentation` and composed into the shipped module by the root `webgpu-cdylib`) that calls WebGPU directly through `web-sys` (shader modules from the one WGSL source), compiled to WASM with wasm-bindgen, running in a dedicated module Worker and drawing to an `OffscreenCanvas` transferred from the page. It consumes the output of `graphics-domain` and `graphics-application` (scene model, layout, animation timelines, geometry), which also describe the heavy compute behind a visual: large graph layouts, physics, image processing, aggregation of large datasets before they are drawn. No wgpu anywhere (L-150). `packages/wasm-graphics` is the TypeScript side: the worker entry, the typed message protocol, the canvas transfer, the capability check and the degrade path.
- **WebGPU only, no WebGL2 fallback.** The worker checks `navigator.gpu` and `requestAdapter()` before loading the module; without an adapter the feature renders its TypeScript Canvas 2D / SVG version, which exists by construction (the adoption rule means the feature was built in TypeScript first and kept). A WebGL2 backend would be a second hand-written renderer with GLSL shaders to keep in step with the WGSL ones for a shrinking set of browsers, which L-150's "one thin renderer per platform" and P12 both argue against. The degraded path meets the functional requirement, not the frame budget; the browser matrix (last two versions of the evergreen browsers) means WebGPU is a feature that degrades, never a requirement.
- **Adoption rule.** A feature adopts it only when profiling on the reference device shows the TypeScript path misses its frame budget: 60 fps (16.7 ms per frame) on a mid-range Android phone's Chromium-based browser, or an interaction above the INP budget of §13. The profile (trace and numbers) is attached to the PR that adds the dependency. Until a feature adopts it, neither the package nor the `graphics` workspace exists.
- **Where.** `graphics-domain`, `graphics-application`, `webgpu-infrastructure`, `webgpu-presentation` and the root `webgpu-cdylib` in the `graphics` target's Cargo workspace (§2.4, root `graphics/`), `rust-toolchain.toml` with `wasm32-unknown-unknown`. `webgpu-infrastructure` depends on `graphics-domain`, `graphics-application`, `shared-math-domain`, `shared-math-infrastructure`, `thiserror`, `wasm-bindgen-futures`, `js-sys` and `web-sys` (the WebGPU, `OffscreenCanvas` and worker features only); `webgpu-presentation` depends strictly on `graphics-application`, `thiserror`, `wasm-bindgen` and `wasm-bindgen-futures`; `webgpu-cdylib` wires the two into the shipped module. No GPU API, no owner crate, no tokio, no network crate, no `contracts/` or sdk crate.
- **Shaders.** The shader is written once in WGSL in `graphics/shaders/`; naga as a build tool in `xtask` validates it and writes the normalised WGSL `webgpu-infrastructure` embeds, plus the SPIR-V for the Vulkan renderer, both committed and drift-checked (L-154, W3). Shared `graphics-domain` test scenes are the parity check.
- **Build.** `just build-graphics-web` = one `cd graphics && cargo xtask build-web` line (`wasm-build.toml`): `cargo build -p webgpu-cdylib --profile wasm-release --target wasm32-unknown-unknown`, the wasm-bindgen CLI version checked against the locked crate, `wasm-bindgen --target web --out-name {project}_graphics_web`, `wasm-opt -Oz`, the gzip size gate, then copy into `web/packages/wasm-graphics/pkg/` (git-ignored). CI builds it in the web job before lint and test once the package exists.
- **Tests.** `graphics-domain` and `graphics-application`: host `cargo test` of layout, timelines, geometry and compute against fixed synthetic inputs (the same cases the Android renderer consumes). `webgpu-infrastructure` and `webgpu-presentation`: `wasm-bindgen-test` in a headless browser with WebGPU enabled. `packages/wasm-graphics`: Vitest for the protocol and the degrade decision, and a Playwright smoke test that renders a fixed synthetic scene and checks a pixel-sum tolerance, once with WebGPU and once with it disabled (the TypeScript path). A frame-time check on the reference device is a manual release gate.
- **Loading and budget.** Imported with dynamic `import()` only from the route that uses it, never from a shared chunk; the module is fetched only after the capability check passes; its own gzip budget (§13).
- **Edges.** The adopting app → `@{project}/wasm-graphics` (the package and its built `pkg/`) only; nothing else in `web/` imports it; `react-web → graphics` is artefact-only (§9.2). Threads (`SharedArrayBuffer`) are off; enabling them needs COEP on that app (§9.5) and a decision row.

---

## 12. Testing, CI and Justfile recipes

### 12.1 Tests

| Kind | Tool | Scope |
|---|---|---|
| Unit | Vitest (node or jsdom) | parsers, formatters, `api-client` (envelope, error mapping, retry with a kept idempotency key, the SSE parser over chunk boundaries), the Ogg writer, the i18n parity script |
| Component | Vitest + Testing Library + user-event, MSW handlers typed by the generated types | every feature component and every entity component with loading, error (each `ApiError` kind, a 404 on a foreign id) and `Unknown` enum states |
| Design system | Storybook stories + interaction tests + a11y addon | every `ui` primitive in both themes and every UI locale |
| End to end | Playwright against `vite preview` with MSW in the browser for the staff flows, and against a local backend in a nightly job | staff: sign in, queue, takeover, staff message, stream reconnect; user web app: OTP sign-in, message with redaction, approval with hand-off origin check, voice note |
| Accessibility | `@axe-core/playwright` on every route, keyboard-only flow tests | WCAG 2.2 AA |
| Headers | Playwright request to the preview server | every header of §9.5 |
| WASM | `wasm-bindgen-test` (in `sdk/` for the redactor, same cases as the native `Redactor` tests so both builds agree) | §10.6, §11.4 |

### 12.2 Justfile recipes

`[justfile_recipes.fan_out.web]` (owner `react-web`):

- `lint = "cd web && pnpm install --frozen-lockfile && pnpm -r run typecheck && pnpm exec eslint . && pnpm exec prettier --check . && pnpm -r run i18n:check"`
- `test = "cd web && pnpm -r run test && pnpm -r run build && pnpm run check-budgets"`
- `fmt = "cd web && pnpm exec prettier --write . && pnpm exec eslint . --fix"`

By workspace (one `cd` line each): `export-ts-types` → `cd contracts && cargo run -p xtask --features ts-export -- export-ts-types`; `export-staff-ts-types` → `cd backend && cargo run -p xtask --features ts-export -- export-staff-ts-types` (the `cargo xtask` alias cannot select the `ts-export` feature); `build-wasm-redactor` → `cd sdk && cargo xtask build-wasm`; `build-graphics-web` (deferred, L-150) → `cd graphics && cargo xtask build-web`. `check-drift` regenerates both TS outputs to a temp location and diffs them. `dev` gains `cd web && pnpm --filter @{project}/staff-console dev` as one of its lines (its body is written with the scaffold).

### 12.3 CI

`[ci.jobs.web]`: `fan_out = "web"`, `runs = ["lint", "test"]`, `before = ["just build-wasm-redactor"]` once the user web app exists; Playwright browsers installed in the job; a nightly `web-e2e` job against a backend started with the test database (L-144). `[ci.jobs.audit]` gains `cd web && pnpm audit --audit-level high` and, once the `graphics-core` workspace exists, its own `cargo audit` line (its target's row). `[ci.jobs.drift]` is unchanged (it runs `just check-drift`, now covering the TS outputs).

---

## 13. Performance budgets (confirmed by the owner on 9th-Nov-2026, L-151)

| Budget | Staff console | User web app | Gate |
|---|---|---|---|
| Initial JS (gzip, entry chunk and its static imports) | ≤ 200 KB | ≤ 150 KB | `check-budgets` (Vite manifest) |
| Any lazy route chunk (gzip) | ≤ 80 KB | ≤ 60 KB | `check-budgets` |
| CSS total (gzip) | ≤ 30 KB | ≤ 25 KB | `check-budgets` |
| `wasm-redactor` (`.wasm` gzip + glue) | not loaded | ≤ 150 KB | `sdk/xtask build-wasm` size gate |
| `wasm-graphics` (`.wasm` gzip + glue) | ≤ 1.5 MB per adopting route | same | its build script's size gate |
| LCP (p75, reference device, throttled 4G) | ≤ 2.5 s | ≤ 2.5 s | Lighthouse in the nightly job |
| INP (p75) | ≤ 200 ms | ≤ 200 ms | Playwright trace on the nightly job |
| CLS | ≤ 0.1 | ≤ 0.1 | same |
| Frame time (graphics routes) | 16.7 ms (60 fps) on a mid-range Android phone | same | manual release gate (§11.4) |

The reference device is a mid-range Android phone of the launch market and a 4-year-old laptop for the staff console (L-151). Budgets are checked in CI from the build output, not from field data (no analytics, D15).

---

## 14. Decisions and assumptions

A proposed row is written "proposed L-n, owner to confirm"; nothing here is decided until the ledger records it.

| # | Decision | Reason |
|---|---|---|
| D1 | One `web/` target (registry id `react-web`) with three apps (the staff console, the user web app and the desktop UI) and shared packages in one pnpm workspace; the staff console first, the user web app after L-149, the desktop UI when `desktop` activates (S-18) | one toolchain, one design system, one api-client; the staff console has no dependency on L-149; the desktop UI is consumed as a built `dist`, not a second client |
| D2 | React (the current major, pinned exactly at generation), Vite, TypeScript strict (`strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `noImplicitOverride`, `verbatimModuleSyntax`, `isolatedModules`) | owner decision; the strict flags catch the absent-versus-undefined and index errors a wire client meets |
| D3 | pnpm with a committed lockfile, `packageManager` and Node LTS pinned, `workspace:` protocol for internal packages | owner decision; strict linking stops phantom dependencies, which the owner table of §5 relies on |
| D4 | TanStack Router (file routes, typed search params, loaders) and TanStack Query (server cache) | typed URLs make the console's filters shareable; the loader + `ensureQueryData` pair removes fetch waterfalls; one cache with invalidation by key |
| D5 | Tailwind with a token preset owned by `ui`; no arbitrary values | tokens are the one source of visual values (P3); utilities keep CSS within budget |
| D6 | Radix primitives wrapped by an in-repo design system with Storybook | accessible behaviour (focus, keyboard, ARIA) without owning it; one catalogue for review and a11y checks |
| D7 | Vitest + Testing Library + Playwright (+ axe), MSW for typed HTTP mocks | Vite-native unit runner; user-level component tests; real-browser e2e with header and a11y checks |
| D8 | ESLint (flat config, typescript-eslint, boundaries, jsx-a11y, react-hooks) + Prettier; Biome not adopted | the layer, owner and L-148 barrel rules need ESLint's plugin model and type-aware rules; Biome's plugin surface does not cover boundary and a11y depth today; Prettier owns format alone |
| D9 | `react-intl` (FormatJS) with ICU messages, precompiled; the UI locales of `market.toml [market] locales`; parity check | ICU plurals and selects for every locale, including the non-default ones; precompiling removes the runtime parser from the bundle; one market-profile UI locale set |
| D10 | WCAG 2.2 AA, checked in Storybook and Playwright | owner decision; the console is a work tool used for hours |
| D11 | Thin TypeScript client over committed generated types; WASM only where shared Rust logic must match exactly (L-149) | the browser cannot run the sdk's owners (SQLCipher, tokio, reqwest); re-implementing the redactor in TypeScript would create a second set of PII rules to drift |
| D12 | ts-rs for type generation, with `i64` as `number` and a safe-integer check at the edge | §10.2 |
| D13 | Staff DTO types generated by the backend's xtask (B1), never hand-written | P13; the staff DTOs stay backend-owned (D37) |
| D14 | Bearer token in memory only; no cookies, no browser storage; reload signs in again | owner decision; D9/D37; XSS cannot read storage that holds nothing |
| D15 | SSE via `fetch` + `ReadableStream` with an in-repo parser and refetch-on-reconnect | D37, rust-backend D12; the parser is ~100 lines and avoids an owner for a library |
| D16 | No WebSocket in the browser; the user web app reads a fetch-streamed SSE route like the staff console, no polling (L-153, change request B5) | D9; one streaming transport for the staff console and the user web app |
| D24 | Staff sign in with OpenID Connect, authorization code + PKCE in the console; the backend verifies the ID token and issues its own short-lived staff bearer (L-152) | company SSO for staff; the API bearer stays backend-issued and opaque, so every staff route keeps one auth mechanism |
| D25 | Defaults adopted for the owner's remaining answers and confirmed on 9th-Nov-2026: user web app feature list (the app's data: `product/features/feature-scope.toml`) and URL + QR for the payment-rail hand-off on desktop (Q7); placeholder map lost on reload (Q8); one `X-Device-Id` per sign-in (Q9); static hosting behind a CDN, headers at the edge, hash-based CSP (Q11); last two versions of evergreen browsers, WebGPU degrades (Q12); no web telemetry at launch (Q13); graphics root `graphics/` (Q14); shaders per backend (Q16) | the owner's answers of 27th-Oct-2026 |
| D17 | Redactor WASM from `sdk/crates/shared/wasm/bindings`, lazy, in a Worker, CI-built and size-gated, never committed (S1) | one implementation of redaction point 1; the worker keeps the main thread free and the placeholder map away from page scripts |
| D18 | Heavy graphics per L-150 (decided): `packages/wasm-graphics` is the web renderer's TS side over the `graphics` target's `webgpu-cdylib` module (WebGPU through `web-sys`, WGSL, Worker + `OffscreenCanvas`) consuming `graphics-domain` and `graphics-application`; WebGPU only with a capability check and a degrade path to the TypeScript Canvas 2D / SVG version; optional, adopted only on a profiled budget miss, lazy, separately size-gated; no wgpu | L-150; P12: no second (WebGL2) renderer; the TypeScript version already exists under the adoption rule |
| D19 | WebCodecs Opus + an in-repo Ogg writer for voice notes; MediaRecorder Ogg fallback | the wire format is Opus in Ogg; browser-native encoding needs no wasm codec |
| D20 | The §9.5 headers, CSP with Trusted Types enforced and no policy; COOP same-origin; COEP only for threaded graphics | XSS sinks fail closed; cross-origin isolation is not needed at launch |
| D21 | No global client-state library, no form library, no service worker, no web push, no analytics at launch | P12; D15, D34 |
| D22 | Named exports only; file name = primary export; L-148 barrels at three levels | one primary export per file makes the comment and naming scans mechanical |
| D23 | Wire fields keep snake_case in TypeScript; no mapping layer | P13 |

Assumptions: the backend applies its header, idempotency and rate-limit middleware to the staff tree as to the client tree; the staff console is served from its own origin; supported browsers are the last two versions of the evergreen browsers ; hosting is static behind a CDN with the §9.5 headers set at the edge .

### 14.1 L-149 (decided 27th-Oct-2026)

The ledger row records the owner's decision in short form; the text below is this blueprint's reading of it, which the ledger row confirms (plus: the token is held in memory only, and a reload or a new tab signs in again). L-152 (staff OpenID Connect sign-in) and L-153 (the user SSE route) are applied in §10.3, §10.4 and change requests B4–B5.

> **L-149 — Web target client architecture and the second client of the client wire contract** (owner `_cross_target`, react-web; status decided). The `react-web` target (`web/`) joins the registry. (1) **Amends L-07:** rust-sdk stays the one client of the client wire contract on every device target (kotlin-sdk, kotlin-app, c-lib and the shared Android build files stay in `[banned.single_client_path]`); the `react-web` target's user web app (`web/apps/web`) is a second, browser client of that contract, and `react-web` is excluded from `[banned.single_client_path]` for that reason; its one HTTP client is `web/packages/api-client`, which follows every `wire-contract.toml` rule a browser can (it cannot open the WebSocket, D9, nor set `User-Agent`). S-17 adds the browser extension as the third client (`web/extensions/browser-extension/`, through `web/packages/api-client` only, bearer in `storage.session`); it does not change the web app. The staff console (`web/apps/staff-console`) is the client of the staff tree under D37 and L-153. (2) **Thin client:** the web apps use TypeScript types generated from `contracts/` by `contracts/xtask export-ts-types` (ts-rs behind a `ts-export` feature through `shared-serialization`), and staff types generated by `backend/xtask export-staff-ts-types`; both committed and drift-checked. (3) **WASM:** shared Rust logic that must match exactly runs as small, lazy WASM modules in a Web Worker; the first is rust-sdk's `Redactor`, exported by `sdk/crates/shared/wasm/bindings` (no owner crate in its closure), built by `just build-wasm-redactor`, never committed; the browser session is a device side for redaction point 1, so `[redaction_points]` binds `react-web`. (4) **Model opacity:** `[grep_patterns]` binds `react-web`; its `identifiers` key is allow-listed for `web/apps/staff-console/**` and `web/packages/generated-types/src/staff/**` (the D37 carve-out); `provider_words` applies everywhere. (5) Browser-native capabilities replace sdk features where better (WebCodecs/MediaRecorder for Opus audio).

### 14.2 L-151 (decided 9th-Nov-2026)

> **L-151 — Web performance budgets** (owner react-web; status decided 9th-Nov-2026). The numbers of §13 and the reference devices are the confirmed answer; every generated file that holds one carries it without a `[confirm]` marker.

---

## 15. Questions: answered and still open

Answered by the owner on 27th-Oct-2026 (no longer open): Q1 (L-149 decided), Q2 (staff OpenID Connect, L-152), Q3 (a reload or a new tab signs in again, accepted under L-149), Q5 (user SSE route, L-153), Q15 (L-146–L-148 exist on other branches and will merge; L-148 stays cited). Q4 is answered with the change requests: the ts-rs exports stand as B1 and X6.

Answered with this blueprint's default, confirmed by the owner on 9th-Nov-2026 (Q7-Q13):

| # | Topic | Adopted default |
|---|---|---|
| Q7 | user web app features; the payment rail on a desktop browser | the §1 feature list after the staff console (the app's data: `product/features/feature-scope.toml`); checkout URL plus a QR code of the payment-rail URI |
| Q8 | placeholder map on reload | lost on reload, accepted |
| Q9 | `X-Device-Id` in a browser | one per sign-in, in memory |
| Q11 | hosting and headers | static hosting behind a CDN, headers at the edge, hash-based CSP |
| Q12 | browser support | last two versions of the evergreen browsers; WebGPU degrades to the TypeScript path |
| Q13 | web telemetry | none at launch |
| Q14 | graphics workspace | root `graphics/` |
| Q16 | shaders | per backend for now |

Q14 is settled by L-154 (the `graphics/` workspace root) and Q16 by L-154's G1 answer (one WGSL source translated by naga at build time), so neither has a ledger row or a live marker.

Q10 is answered by L-151, confirmed on 9th-Nov-2026. Still open: the identity provider's details and the staff session lifetime (`[confirm] (S-34)`).

---

## 16. Out of scope and later

- Native shells (desktop wrappers, a PWA install prompt, offline mode with a service worker) and web push: not at launch (D21, D34).
- On-device-only features in the browser (the app's device-intake features: notification, call and usage intake and screen control; the app's data: `product/features/feature-scope.toml`).
- Server-side rendering and a Node server: the apps are static builds; nothing runs on a server of this target.
- A public marketing site: not this target.
- Threaded WASM and cross-origin isolation (§11.4).
- iOS and the swift targets (`_cross_target` §11).

---

## 17. Revision notes

History moved out of the published stack.
