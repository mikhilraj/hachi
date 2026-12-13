# Blueprint: browser-extension (Manifest V3 browser extension: Chrome, Edge, Firefox, Safari) — revision 3 (4th-Nov-2026)

Stack blueprint. The generated config under `stack/browser-extension/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

Target folder (to be generated after the owner approves this draft): `.code-generation-config/stack/browser-extension/`
Model to follow: `.code-generation-config/stack/react-web/` (read-only source model for the TypeScript, React, pnpm and comment shapes) and `stack/_blueprints/react-web.md` (the sibling whose section structure this blueprint mirrors, with §9a added for onboarding steps 3 to 6 as the brief requires).
Shared config: `.code-generation-config/config/{project,mode,developer,reviewer}.toml`.
Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins; every change this blueprint needs from `_cross_target`, `react-web`, `rust-sdk` or the backend is listed once, in §9a, and is never applied silently.
Decisions: `.code-generation-config/stack/_blueprints/DECISIONS.md` is the one decisions ledger. This blueprint writes no ledger row. It applies **S-17** (the target and the third client of the client wire contract), **S-16** (the shared onboarding and the named `browser-extension -> react-web` source edge), **L-07** as amended by S-17 (one client per client platform, the extension as the third sanctioned client), **L-149** as amended by S-17 (the extension's token in `storage.session`, `TRUSTED_CONTEXTS`, explicit extension-origin CORS) and **D3**, **D9**, **D34**, **D39**, **D40** of `_cross_target`. It follows **L-148** for module files and **L-110** for scope verdicts.

Revision state: revision 3, the fix round of 4th-Nov-2026, applies the consolidated review list. `stack/browser-extension/` was generated on 5th-Nov-2026 (146 files) and the target is `status = "active"`; the generated folder is the agreed result. This draft raises no ledger row; every value it cannot settle from S-17 or `_cross_target` carries `[confirm] (S-24)` and is listed in §10.

How to read this blueprint:

- Paths written `extensions/browser-extension/...` are relative to `web/`. Paths written `design-rules/...`, `folder-structures/...`, `comment-structures/...` are relative to the future `stack/browser-extension/` config folder. Other repo paths (`web/packages/`, `contracts/`, `backend/`, `sdk/`) are relative to the repo root.
- Sections §1–§9, §10–§12 follow the brief's model (react-web.md's structure, compressed to the twelve sections the brief names), and §9a holds every change request as one list.
- Example data is synthetic and uses the neutral library-lending sample domain (`stack/examples/library/`, S-1): loans, due dates, renewals, fines, member card numbers. It is an illustration in a stack rule, never a product feature.

Tokens used throughout (never hard-code the name; `just rename-check` fails a literal):

| Token | Source | Use in this target |
|---|---|---|
| `{project}` | `config/project.toml [project].name` | the pnpm package scope `@{project}/extension`, the `X-App-Version: {project}-extension/<version>` token, and the wasm stem it consumes; never in prose |
| `{Project}` | PascalCase of `{project}` (`project-identity.toml [tokens]`) | code identifiers only: `{Project}ExtensionApi`, `{Project}MessageRouter` |
| `{PROJECT}` | `[project].env_prefix` | build-time variables `VITE_{PROJECT}_EXTENSION_API_BASE_URL` and CI variables |
| `{display_name}` | `[project].display_name` | user-facing text only: the manifest `name`/`short_name`, the `_locales` `extName`, the store listing title; every other surface takes it as a run-time argument |
| `{extension_id}` | derived from the pinned Chromium public key | the Chromium extension ID (32 letters a–p) in the CORS origin, the store URL and the overlay comments |
| `{gecko_id}` | derived (`{project}@{project_package}`) `[confirm] (S-24)` | the Firefox add-on ID in `browser_specific_settings.gecko.id` |
| `{safari_bundle_id}` | derived (`{bundle_id}.SafariExtension`) | the Safari Web Extension bundle id in the overlay, the containing app family and the App Store Connect record |
| `{chrome_key}` | `config/project.toml [project].chrome_extension_key` | the public key in the Chromium overlay only; never a secret |
| `{base_url_production}`, `{base_url_staging}` | `config/project.toml` (L-03; values are product data) | the build-time API base URL passed to `ApiClient`; never a literal in source |
| `{app}` | context folder name | `background`, `content`, `injected`, `popup`, `options`, `offscreen` |
| `{feature}`, `{entity}` | slice names, lower kebab-case | `capture`, `session`, `renewal` / `loan`, `renewal`, `notice` |
| `{Name}` | PascalCase primary export of a file | `LoanCaptureButton`, `useLoanList` |

---

## 1. Role and scope

**What this target governs.** All TypeScript, TSX, CSS, JSON and packaging code under `web/extensions/browser-extension/`: the Manifest V3 manifest source and its four per-browser overlays, the DOM-free background context, the content script and its page bridge, the injected Shadow-DOM UI, the popup and options React surfaces, the Chromium offscreen host for the WASM redactor, the extension's shared message protocol and storage adapters, its locale and store metadata, and its per-browser packaging.

It is the third sanctioned client of the client wire contract (L-07 as amended by S-17, after `rust-sdk` and `react-web`'s user web app under L-149). Its one transport is `web/packages/api-client`; its token is in `storage.session`; it is excluded from `cross-workspace-owners:banned.single_client_path` by S-17. It imports the web packages as source through the named `browser-extension -> react-web` exception of S-16: `web/packages/*` only, never `web/apps/*`, and nothing imports `web/extensions/`.

**What the extension is for.** A browser companion for the stack's lending sample domain, not a second web app:

1. **Capture** the active page or the user's selection after a deliberate action, redact it in the browser, and attach it to a loan or a notice. The content script reads only what the user selected or what the injected UI is mounted beside; it does not crawl the page.
2. **Review** the signed-in member's loans, due dates and pending approval sign-offs in a small popup; the checkout-style hand-off for a fine is opened as a URL after its origin is checked, never fetched.
3. **Notify** the member of a due date or an approval decision, through `browser.notifications` where the browser has it; no push transport (D34), and Safari has no `notifications` API.
4. **Reconcile** by cursor when the worker wakes (D39): a missed event costs a refetch, never a lost capture.

**What it must never be.** The extension is not a general page scraper, an ad or analytics surface, a remote-code loader, a second backend client library, a native bridge, or a WASM host for the whole core. It reads no notification, call, screen or passive signal: those stay on the device targets. It has no page-global writes, no `eval`, no remote script, no `externally_connectable`, no `<all_urls>` host permission at install, and no token in a content script.

**Where the code lives.** `web/extensions/browser-extension/`, nested under the existing `web/` root entry and inside the existing pnpm workspace (S-16, S-17). The workspace root, lockfile, `tsconfig.base.json`, ESLint entry and the `web/packages/*` owners stay `react-web`'s; the extension adds one workspace package and owns only its subtree (`web-workspace.toml [workspace.workspace_file] packages`, change request C-1). One `pnpm install` and one lockfile remain.

### 1.1 Four browsers, one codebase, four stores

| Concern | Chrome / Edge | Firefox | Safari (macOS and iOS) |
|---|---|---|---|
| Manifest V3 floor `[confirm] (S-24)` | Chrome/Edge 121+ | Firefox 115+ | Safari 16.4+ |
| Background | `background.service_worker`, `type: "module"` | `background.scripts`, `type: "module"` (event page, no service worker) | `background.scripts`, `type: "module"` (a document; DOM available) |
| Offscreen / WASM host | offscreen document (`offscreen` permission) | background page (DOM available) | background page (DOM available) |
| Token | `storage.session`, `TRUSTED_CONTEXTS` (Chrome 102+) | `storage.session` (115+); no `setAccessLevel`, so the code never exposes it | `storage.session` (16.4+) `[confirm] (S-24)`, `TRUSTED_CONTEXTS` (17.1+) |
| Notifications | `browser.notifications`, optional | `browser.notifications`, optional | not available; the containing app owns notifications |
| Native messaging | no (out of scope) | no (out of scope) | only through the containing app (out of scope) |
| Packaging | one Chromium ZIP for two listings | AMO ZIP plus source ZIP | Safari ZIP to App Store Connect |
| Tests | Playwright persistent context, Vitest | `web-ext lint` plus a smoke run, Vitest | manual / TestFlight |

The manifest is one base plus four overlays (Chrome, Edge, Firefox, Safari), generated at build time and snapshot-tested (S-17). The base sets no `background` entry, because Chrome before 121 refuses `background.scripts` and later Chrome ignores it; each overlay sets exactly one background form. Chrome and Edge share the pinned `{chrome_key}` and therefore one `chrome-extension://{extension_id}` origin; the Edge overlay re-exports the Chromium manifest and adds only Edge store metadata, which keeps the "four overlays" honest without a fourth manifest shape.

### 1.2 Release order

Chrome and Edge first from one Chromium ZIP and two listings, then Firefox from an AMO build with its source ZIP, then Safari through the App Store Connect ZIP packager (S-17). Safari is never embedded in `swift-app`: the packager produces the containing app from the ZIP, and a native bridge would be a `safari/` slice of this target only when one is chosen (out of scope, §11).

---

## 2. Project layout

### 2.1 The extension tree

```
web/extensions/browser-extension/            # registry id browser-extension, roots ["web/extensions/browser-extension/"]
├── package.json                             # private; name @{project}/extension; scripts typecheck, lint, test, build, build:all, package, manifest:check, i18n:check, i18n:build, test:e2e, check-budgets
├── tsconfig.json                            # extends ../../tsconfig.base.json; strict flags of the web workspace; DOM lib only where a context has DOM
├── vite.config.ts                           # multi-entry build: background, content, popup, options, offscreen; worker format "es"; no remote input
├── eslint.config.js                         # re-exports @{project}/eslint-config and adds the extension rules of §5.5
├── manifest/
│   ├── base.ts                              # the shared Manifest V3 object (no background key, no host_permissions)
│   ├── overlays/{chrome,edge,firefox,safari}.ts
│   └── build.ts                             # merge base + overlay, validate against the schema, write dist/{browser}/manifest.json
├── src/
│   ├── background/                          # DOM-free composition root and the one fetch client
│   │   ├── index.ts                         # top-level listener registration only (P9)
│   │   ├── listeners/                       # runtime.onInstalled/onStartup/onMessage, alarms.onAlarm, notifications.onClicked
│   │   ├── router/                          # the typed operation table and its per-context allowlist
│   │   ├── session/                         # storage.session token store, sign-in and sign-out
│   │   ├── api/                             # the one ApiClient construction; no other context builds one
│   │   ├── alarms/                          # reconcile and due-date alarms
│   │   ├── offscreen/                       # Chromium offscreen client and redactor host request
│   │   └── notifications/                   # optional local notifications
│   ├── content/                             # isolated world, injected on demand under activeTab
│   │   ├── index.ts                         # mounts the injected UI or forwards a selection; no token, no fetch
│   │   ├── bridge/                          # window.postMessage bridge with source/origin checks
│   │   └── mount/                            # Shadow DOM host and teardown
│   ├── injected/                            # React components rendered inside the Shadow root
│   ├── popup/                               # React popup: sign-in, capture, loan list, renewal, options entry
│   ├── options/                             # React options: account, site access, notifications, locale, sign-out, data rights
│   ├── offscreen/                           # Chromium-only document that hosts the redactor Worker
│   ├── shared/
│   │   ├── protocol/                        # tagged request/response unions, one validator per message
│   │   ├── storage/                         # storage.session/local/sync adapters; the token adapter is background-only
│   │   ├── browser/                         # the one chrome.*/browser.* adapter ({Project}ExtensionApi)
│   │   ├── constants/                       # alarm names, storage keys, message types, permission strings
│   │   ├── errors/                          # ExtensionError union and code-to-message mapping
│   │   └── i18n/                            # manifest-store message source and _locales generator
│   ├── messages/{locales}.json        # UI catalogs, extracted with @formatjs/cli (reuses @{project}/i18n)
│   └── _locales/{locales}/messages.json  # generated, committed, drift-checked (manifest/store strings only)
├── packaging/
│   ├── package.ts                           # per-browser ZIPs, deterministic, no source maps, Firefox source ZIP
│   └── listings/{chrome,edge,firefox,safari}.json  # store metadata (product data)
├── public/icons/                            # 16/32/48/128 px PNGs, one source SVG
├── e2e/                                     # Playwright persistent-context specs
└── tests/                                   # manifest, protocol, storage and origin tests beside the Vitest suites
```

`web/extensions/browser-extension/` holds no Rust source, no Cargo manifest and no Gradle file. It consumes the redactor only as the built `web/packages/wasm-redactor/pkg/` and never compiles Rust.

### 2.2 Contexts and their boundaries

| Context | DOM | Trust | May import | Must never hold |
|---|---|---|---|---|
| `background` | no (Chromium service worker); a document on Firefox/Safari, but the code assumes no DOM | trusted | `shared/*`, `@{project}/api-client`, `@{project}/generated-types`, `@{project}/i18n` (the framework-free error map only), `@{project}/wasm-redactor` (the Firefox/Safari background host only; the Chromium background uses `background/offscreen/`) | a React component, `window`, `document`, `localStorage`, a UI token |
| `content` | yes, isolated world | untrusted | `shared/protocol`, `shared/constants`, `injected/*` | the token, `api-client`, `storage.session`, arbitrary fetch |
| `injected` | yes, Shadow DOM | untrusted | `@{project}/ui`, `@{project}/i18n`, `shared/protocol` (types only) | the token, `api-client`, page-global writes |
| `popup` | yes | trusted | `@{project}/ui`, `@{project}/i18n`, `@{project}/generated-types`, `shared/protocol` | `api-client`, the token, `background/*` internals |
| `options` | yes | trusted | the same as `popup` | `api-client`, the token |
| `offscreen` | yes (Chromium only) | trusted | `shared/protocol`, `@{project}/wasm-redactor` | UI, the token, a second `ApiClient` |
| `shared` | no (guards only) | n/a | `@{project}/generated-types` (types only) | a surface, a listener, a token |
| `manifest` | n/a | build-time | `shared/constants` | a runtime import |

The layers point inward: a surface or content script → `shared` → packages; `background` → `shared` and `api-client`; `offscreen` → `shared` and `wasm-redactor`. No context imports another context's files; every cross-context call is a typed `runtime` message (§3.4). This is the extension's reading of P1 and P11.

### 2.3 Manifest source and the four overlays

`manifest/base.ts` is the single source of the shared keys: `manifest_version: 3`, `name`/`description` from `_locales` (`__MSG_extName__`/`__MSG_extDescription__`), `version` from the build, `default_locale: "en"`, `action.default_popup`, `options_ui`, `icons`, `permissions: ["storage", "alarms", "scripting", "activeTab"]`, the optional host patterns under one list, `content_security_policy.extension_pages`, `web_accessible_resources` (empty: the injected UI uses bundled CSS and inline SVG, so no extension file is exposed to a page), and no `background` entry. Each overlay adds exactly the keys of its row in §1.1 and nothing else. The build merges base and overlay, validates the result against a checked-in JSON schema, and writes `dist/{browser}/manifest.json`; a Vitest snapshot per browser is the review artefact. The generated manifests are build outputs, never committed; the TypeScript sources carry the file header and the `Manifest Overlay:` section.

The Chrome and Edge overlays set `key: "{chrome_key}"`, `minimum_chrome_version: "121"`, `background.service_worker` and the `offscreen` permission. The Firefox overlay sets `background.scripts` with `type: "module"`, `browser_specific_settings.gecko.id = "{gecko_id}"`, `strict_min_version: "115.0"`, `data_collection_permissions` `[confirm] (S-24)` (its schema and value are rechecked at generation) and the optional `notifications` permission. The Safari overlay sets `background.scripts` with `type: "module"`, `browser_specific_settings.safari` with `{safari_bundle_id}` `[confirm] (S-24)`, and neither `notifications` nor `offscreen`.

### 2.4 Packages the extension imports

| Package | Use | Change needed |
|---|---|---|
| `@{project}/ui` | popup, options and injected components; tokens and primitives | none; the injected root uses a Shadow root and constructed stylesheets, with a `<style>` fallback if a floor blocks them `[confirm] (S-24)` |
| `@{project}/i18n` | locale negotiation, formatters, error-message ids in the extension pages | RE-3: export the `_locales` message-id map, the parity helper and the framework-free `errors` subpath. |
| `@{project}/api-client` | the one HTTP transport and SSE reader, in the background only | a `TokenStore` port for `Session` (RE-2) |
| `@{project}/generated-types` | wire DTOs, `PATH_*`, `ErrorCode`, limits; never `src/staff/**` | none |
| `@{project}/wasm-redactor` | the redactor wrapper in the offscreen/background host | RE-1: the one entry point `new RedactorClient({ expectedApiVersion })`; the extension passes only the committed `EXPECTED_WASM_API_VERSION` — no `wasmUrl`, `workerUrl` or `workerFactory` |

The extension does not import `@{project}/audio`, `@{project}/charts` or `@{project}/wasm-graphics` in v1. It imports no `web/apps/*` and no `web/apps` deep path.

### 2.5 Generated and built outputs

| Output | Generator (recipe) | Committed | Drift / gate |
|---|---|---|---|
| `_locales/{locales}/messages.json` | `just export-extension-locales` from `src/shared/i18n/manifestMessages.ts` | yes | `just check-drift`; `manifest:check` parity |
| `dist/{browser}/manifest.json` | `manifest/build.ts` during `pnpm build` | no | per-browser snapshot test |
| `dist/{browser}/**` | Vite multi-entry build | no | `check-budgets` |
| `web/packages/wasm-redactor/pkg/` | `just build-wasm-redactor` (unchanged, react-web's) | no | the existing size gate |
| `dist/packages/{project}-extension-{chromium,firefox,safari}-<version>.zip` | `just package-extension` | no | the release job and the store upload |
| `dist/packages/{project}-extension-firefox-<version>-source.zip` | `just package-extension --source` | no | AMO source submission |

`web/extensions/browser-extension/` is added to the root `.gitignore` for `web/extensions/browser-extension/dist/` and to the workspace `.gitignore` for its package `dist/` and `node_modules/`.

### 2.6 Packaging and the Safari path

- **Chromium:** one ZIP from `dist/chrome` and `dist/edge` (identical bytes, one key) for Chrome Web Store and Edge Partner Center.
- **Firefox:** one AMO ZIP from `dist/firefox` plus a source ZIP; `web-ext lint` runs in CI and `data_collection_permissions` is part of the manifest.
- **Safari:** one ZIP from `dist/safari` for the App Store Connect ZIP packager, which converts it into the containing app; there is no generated Xcode project in slice 1. The upload step may still require a macOS runner; the release job budgets one unless the App Store Connect API proves otherwise (`[confirm] (S-24)`). A native bridge is later and would add a `safari/` slice with its own Swift root, never an `swift-app` target.

---

## 3. Layer model

### 3.1 The context graph

The extension has six runtime contexts and one build-time context. They are not layers of one app: each is a separate entry with its own trust level and its own bundle. The invariant is that only `background` builds the HTTP client, only `background` reads the token, and every other context reaches data through the typed message router.

```
popup ─┐
options ┼─ runtime.sendMessage ─→ background router ─→ api-client ─→ backend
content ┘                         │
injected ─ (window.postMessage) ──┘ (content validates, then runtime)
background ─ runtime.sendMessage ─→ offscreen (Chromium) ─→ wasm-redactor
```

### 3.2 Dependency directions (the `layer-dependencies.toml` table)

| From \ To | background | content | injected | popup | options | offscreen | shared | packages |
|---|---|---|---|---|---|---|---|---|
| `background` | no | no | no | no | no | yes (messages only) | yes | yes |
| `content` | no | no | yes (mount) | no | no | no | yes | no |
| `injected` | no | no | no | no | no | no | yes (types) | `ui`, `i18n` only |
| `popup` | no | no | no | no | no | no | yes | `ui`, `i18n`, `generated-types` |
| `options` | no | no | no | no | no | no | yes | `ui`, `i18n`, `generated-types` |
| `offscreen` | no | no | no | no | no | no | yes | `wasm-redactor` |
| `shared` | no | no | no | no | no | no | yes | `generated-types` (types only) |
| `manifest` | no | no | no | no | no | no | yes (constants) | no |

Enforced by `@{project}/eslint-config` (`eslint-plugin-boundaries` element types per context and per folder) and by a `no-restricted-imports` table. A cross-context import is a build failure; a `runtime` message is the only path.

### 3.3 Package graph

`background` → `api-client`, `generated-types`, `i18n`, and `wasm-redactor` in the Firefox/Safari background host only (Chromium reaches it through `background/offscreen/`); `popup`/`options` → `ui`, `i18n`, `generated-types`; `injected` → `ui`, `i18n`; `offscreen` → `wasm-redactor`; `shared` → `generated-types`. `ui` → `i18n`; `api-client` → `generated-types`; `i18n` → `generated-types`; `wasm-redactor` → its own `pkg/` only. No cycle. The extension's `package.json` names only `@{project}/*` workspace dependencies plus the framework libraries of §5.2; no `file:` or `link:` dependency and no path outside `web/`.

### 3.4 Composition roots, the message router and trust

Each entry is a composition root and wires only (P9): `background/index.ts`, `content/index.ts`, `popup/main.tsx`, `options/main.tsx`, `offscreen/index.ts`, `manifest/build.ts`.

- **Listener registration is synchronous at top level.** `background/index.ts` calls `registerRuntimeListeners()`, `registerAlarmListeners()`, `registerNotificationListeners()` and `registerActionListener()` before any `await`; every handler is a thin adapter to the router. No listener is registered in a promise callback, because the worker may be terminated before it resolves.
- **The router is a table, not a proxy.** `shared/protocol/operations.ts` lists every operation (`session.status`, `session.login`, `session.verify`, `session.signOut`, `handshake.get`, `loans.list`, `loans.get`, `renewals.decide`, `capture.send`, `data.export`). Each has a request validator, a response type and a handler in the background. The router checks `sender.id === runtime.id`, then the sender's context (`popup`, `options`, `content`), then the operation's per-context allowlist. A content script can call only `capture.send` and `session.status`; it can never name a route, a URL or a header. There is no `fetch` proxy.
- **Page messages are not extension messages.** The content script's `window.postMessage` bridge checks `event.source === window`, `event.origin === location.origin` and an exact origin allowlist from configuration, validates the payload shape, and forwards only allow-listed fields. The page never gets a token, a fetch, a route or an extension id.
- **One HTTP client.** `background/api/` constructs `ApiClient` with the base URL from `VITE_{PROJECT}_EXTENSION_API_BASE_URL`, the `Session` backed by `storage.session` (RE-2), and `credentials: "omit"`. No other file imports `api-client` at run time.
- **One extension-API adapter.** `shared/browser/{Project}ExtensionApi.ts` is the only file that reads `globalThis.browser ?? globalThis.chrome`; every other file calls it. It exposes only the calls in use, promisified and typed, so a browser gap is a compile error at the adapter, not a runtime surprise in a surface.

### 3.5 The background lifecycle and the token

The background is ephemeral on every browser: Chrome may end the service worker after 30 s idle, Firefox and Safari unload the event page. The design is event-driven, never a long-lived process:

- **State lives in storage, not in the worker.** `storage.session` holds the bearer token, the sign-in challenge and the last route cursor; `storage.local` holds the install's opaque `DeviceId` and the preferences (no loan data, no page text, no token); `storage.sync` holds only non-sensitive preferences (locale, theme, notification opt-in) and never the token, the device id or a page capture. Server data is refetched, not persisted, in v1; Safari does not sync `storage.sync`, and the backend is the real sync.
- **The token.** The bearer is written to `storage.session` by the background only, with `TRUSTED_CONTEXTS` where the API exists (Chrome 102+, Safari 17.1+); Firefox has no `setAccessLevel`, so the adapter never exposes `storage.session` to a content script and the router never returns the token. `fetch` uses `credentials: "omit"`; the token never leaves the background; a content script gets scoped results only. Sign-out calls `storage.session.clear()` and drops the redactor placeholder map. This is the deliberate difference from L-149's web memory-only rule, recorded by S-17.
- **`X-Device-Id` is per install.** A random opaque id is minted at first launch and kept in `storage.local`; it survives a worker death and a browser restart, is never derived from the user or the page, and is not PII. A "forget this device" sign-out mints a new one. The token does not survive a browser restart; the user signs in again.
- **Alarms, not timers.** `alarms` wake the worker: `capture-reconcile` (1 minute while a capture is pending, 15 minutes idle), `due-date` (daily, only with notification opt-in), `session-expiry` (at the token expiry). The background never calls `setTimeout` for work that must survive it and never holds a `setInterval`.
- **The stream.** The background holds no long-lived SSE stream; it reconciles by cursor on every wake (D39). The popup holds no stream; it reads the latest snapshot through the typed router, and the background reconciles by cursor. There is no WebSocket and no `EventSource`.
- **Offscreen.** On Chromium the redactor runs in an offscreen document created with `offscreen.createDocument({ reasons: ["WORKERS"], justification })`, reused across requests and closed after 30 s idle. Its placeholder map lives only in that document's memory and is lost on teardown or browser restart, so older circulation text keeps its placeholders (accepted; the same rule as react-web §10.6). On Firefox and Safari the redactor runs in the background page, which is a document. If the host or the module fails, the composer refuses to send; no unredacted text leaves the browser.

### 3.6 Sign-in, origins and the CORS proof

- **Default sign-in** is the wire's phone-OTP flow (`PATH_SESSION_LOGIN`, `PATH_SESSION_VERIFY`) run by the background; the popup only collects the number and the code. The login response's challenge id lives in `storage.session`; a wrong code spends the challenge (L-137), and the popup starts a new login rather than retrying silently.
- **OIDC, when the product uses it,** goes through a first-party web tab, never the `identity` API (Safari has none): the background opens the product's sign-in page in a tab, the page completes the flow and hands back a one-time code, and the background exchanges it for the bearer on the product's existing session route. No cookie is set or read, the code is single-use and short-lived, and the bearer is never in a URL. If the product has no existing exchange route, the OIDC path is later work and needs its own wire-contract row `[confirm] (S-24)`.
- **Origins.** Every request from the background carries `Origin: chrome-extension://{extension_id}` (Chrome and Edge), `moz-extension://<uuid>` (Firefox) or `safari-web-extension://{safari_bundle_id}` (Safari). The backend CORS allowlist names those origins per environment, allows `Authorization, Content-Type, X-Correlation-Id, X-Protocol-Version, X-App-Version, X-Device-Id, Idempotency-Key`, exposes `X-Correlation-Id, Retry-After, Deprecation, X-Protocol-Version`, and does not allow credentials. The extension sends `credentials: "omit"`. Host permissions are for page access, not for the API: the design does not assume that an optional host grant bypasses CORS, and a preflight is an expected, tested path.
- **Sign-out** clears `storage.session`, drops the redactor map, cancels the alarms and the in-flight requests, and leaves the install's `DeviceId` in place unless the user chooses "forget this device".

---

## 4. Category inventory

### 4.1 Categories per context

| Context | Category folder | File pattern (primary export) | Example (neutral) |
|---|---|---|---|
| background | `background/listeners/` | `register{Name}Listeners.ts` | `registerRuntimeListeners` |
| background | `background/router/` | `route{Name}.ts`, `messageRouter.ts` | `routeCaptureSend` |
| background | `background/session/` | `{name}Session.ts`, `sessionStore.ts` | `sessionStore` |
| background | `background/api/` | `createApiClient.ts` | `createApiClient` |
| background | `background/alarms/` | `{name}Alarm.ts` | `captureReconcileAlarm` |
| background | `background/offscreen/` | `offscreenClient.ts`, `redactText.ts` | `redactText` |
| background | `background/notifications/` | `notify{Name}.ts` | `notifyDueDate` |
| content | `content/bridge/` | `pageBridge.ts` | `pageBridge` |
| content | `content/mount/` | `mount{Name}.ts` | `mountCaptureButton` |
| content | `content/` | `index.ts` (the entry) | — |
| injected | `injected/components/` | `{Name}.tsx` | `LoanCaptureButton` |
| injected | `injected/root/` | `InjectedRoot.tsx` | `InjectedRoot` |
| popup | `popup/components/` | `{Name}.tsx` | `LoanList`, `RenewalPanel` |
| popup | `popup/hooks/` | `use{Name}.ts` | `useLoanList` |
| popup | `popup/` | `main.tsx`, `App.tsx` | — |
| options | `options/components/` | `{Name}.tsx` | `SiteAccessPanel` |
| options | `options/hooks/` | `use{Name}.ts` | `usePermissions` |
| shared | `shared/protocol/` | `{Name}Request.ts`, `{Name}Response.ts`, `operations.ts` | `CaptureSendRequest` |
| shared | `shared/storage/` | `{name}Store.ts` | `tokenStore`, `preferenceStore` |
| shared | `shared/browser/` | `{Project}ExtensionApi.ts` | `{Project}ExtensionApi` |
| shared | `shared/constants/` | `{name}Constants.ts` | `alarmNames`, `storageKeys` |
| shared | `shared/errors/` | `ExtensionError.ts`, `toExtensionError.ts` | `ExtensionError` |
| shared | `shared/i18n/` | `manifestMessages.ts`, `buildLocales.ts` | `buildLocales` |
| manifest | `manifest/` | `base.ts`, `overlays/{browser}.ts`, `build.ts` | `chromeOverlay` |
| packaging | `packaging/` | `package.ts`, `listings/{browser}.json` | — |
| tests | beside the file | `{File}.test.ts(x)`; e2e `e2e/{flow}.spec.ts` | `capture.spec.ts` |

### 4.2 Package categories

The extension has no shared package of its own beyond `@{project}/extension`. Inside it, the categories are the contexts above; `shared/` is the only folder every context may import, and it is deliberately small.

### 4.3 File and declaration naming

File name = primary export name, except the fixed entry files (`background/index.ts`, `content/index.ts`, `popup/main.tsx`, `options/main.tsx`, `offscreen/index.ts`) and the manifest build (`manifest/build.ts`), which are exempt like a file route. Components and types PascalCase; hooks `use` + PascalCase; functions and constant objects camelCase; folders kebab-case. Message types are `{Name}Request` / `{Name}Response`; storage keys are `SCREAMING_SNAKE` constants in `storageKeys`; alarm names are `kebab-case` constants in `alarmNames`. No TypeScript `enum` (generated string-literal unions and `as const` objects only). Wire field names keep their snake_case spelling in the generated types; no camelCase mapping layer (P13). The naming-translation `typescript` rows already exist; the extension adds only the entry-file exemption and the `_locales` message-entry mapping (§9a.6).

### 4.4 Primitive wrapping (P4)

Ids are branded strings at the edge: `type LoanId = string & { readonly __brand: "LoanId" }`, minted only by the parser that validated the generated field. Branded id types are generated once in `@{project}/generated-types`, never hand-declared in the extension. Money stays `{ minor_units: number, currency: <product/contracts/market.toml [market] currency_iso_code> }` and is rendered only through `formatMoney`; no inline division. The page snapshot is its own value object (`PageSelection`) with a length cap and a plain-text projection; the raw DOM never crosses the router.

### 4.5 The module-file rule (L-148)

- An `index.ts` is a barrel only: `export { Name } from "./path/Name"` and `export type { Name } from "./path/Name"`, nothing else. No `export *`, no declaration, no side effect. The only barrels are `shared/protocol/index.ts` (the public message protocol) and `shared/index.ts` (the shared surface); a context folder has no barrel.
- One primary export per file. The only secondary exports are a component's props type and a message union's member types. A private helper is not exported.
- Cross-context imports are forbidden by the layer lint, so the barrel question does not arise between contexts.

### 4.6 Categories deliberately not used

`domain/`, `application/`, `infrastructure/`, repositories, use cases, aggregates, commands: the backend decides; the extension reads, renders and relays. No router (TanStack Router or any other): the popup and options are single screens, and the extension has no URL space. No global store (Redux, Zustand): the popup uses TanStack Query for server state and local component state for UI. No second design system: `@{project}/ui` is the only one, and the injected UI uses its tokens inside a Shadow root.

---

## 5. Dependency firewall

### 5.1 Principle

P2 in the extension idiom: every third-party library has one owner; everything else uses the owner's facade. The extension names directly only React, React DOM and TanStack Query (the framework it renders with, as the web apps do); every other runtime library is named by exactly one `web/packages/*` owner or by the extension's own `package.json` with a written justification. Versions are exact pins (no `^`, no `~`), recorded in `stack/browser-extension/design-rules/_cross_cutting/external-dependencies.toml` and written into `package.json` at the first install, as the generated file states.

### 5.2 Library shortlist

| Library | Purpose | Owner | Who may import |
|---|---|---|---|
| `react`, `react-dom` | popup, options and injected UI | the extension (app-level) | the three UI contexts |
| `@tanstack/react-query` | server cache in popup/options, keyed by the message client | the extension (app-level) | `popup/`, `options/` |
| `@{project}/ui` | design system and tokens | `web/packages/ui` | popup, options, injected |
| `@{project}/i18n` | locale, formatters, error-message ids in the extension pages; the background imports only the framework-free error map | `web/packages/i18n` | all UI contexts and the background (error map only) |
| `@{project}/api-client` | the one HTTP transport and SSE reader | `web/packages/api-client` | background only |
| `@{project}/generated-types` | generated wire types and constants | `web/packages/generated-types` | background, popup, options, shared |
| `@{project}/wasm-redactor` | the redactor wrapper | `web/packages/wasm-redactor` | offscreen and the Firefox/Safari background host |
| `@types/chrome` (dev) | the raw `chrome.*` surface behind the adapter | the extension (dev) | `shared/browser/` only |
| `vite`, `typescript`, `vitest`, `@testing-library/react`, `@testing-library/user-event`, `jsdom`, `msw`, `@playwright/test`, `@axe-core/playwright`, `web-ext` (dev) | build, typecheck, unit, component, e2e, accessibility, Firefox lint/run | the extension's dev dependencies and `web/tooling/*` | tests, `e2e/`, config only |

Nothing else at launch: no extension framework plugin, no `webextension-polyfill` (the in-repo adapter is smaller and typed for the calls in use), no form library, no CSS-in-JS, no HTTP library (the platform `fetch`), no SSE library, no worker-RPC library.

### 5.3 Banned (never added, scanned for)

The `[banned.any_client]` groups (ads, push, third-party analytics or crash reporting, payment-provider SDKs) apply in full. `browser.notifications` is a local notification API, not a push transport; it is allowed only as the optional notification path of §3.5 and never as a push substitute (D34). Also banned in this target:

- Any remote code path: a remote `<script>`, a dynamic `import()` from a URL, `eval`, `new Function`, string `setTimeout`, a `data:` or `blob:` script, a CDN-loaded library.
- Any second HTTP client: `axios`, `ky`, `superagent`, `got`, a `fetch` wrapper outside `background/api/`, a WebSocket client, `socket.io`, `eventsource` or an SSE polyfill.
- `js-cookie` and any cookie helper; `localforage` and any storage wrapper for credentials; a token in `localStorage`, `sessionStorage`, IndexedDB, the Cache API or a URL.
- `dangerouslySetInnerHTML`, `innerHTML`, `outerHTML` and `insertAdjacentHTML` in any context; a content script that writes to the page's `window` or DOM beyond its own Shadow host.
- `webextension-polyfill` (the adapter is the one place the raw API is named), an extension framework plugin, `@crxjs/*`.
- `nativeMessaging`, `externally_connectable`, `webRequest`, `cookies`, `tabs`, `history`, `bookmarks`, `downloads` and every permission outside the allowlist of §5.4.
- Any model or provider SDK, prompt or token-count constant (`[banned.model_provider]`, `model-opacity.toml [grep_patterns]`).

### 5.4 The permission allowlist

The merged manifest is validated against one allowlist, and a test fails any permission outside it:

| Permission | Where | Why |
|---|---|---|
| `storage` | base | `storage.session` token, `storage.local` install id and preferences, `storage.sync` non-sensitive preferences |
| `alarms` | base | reconcile and due-date work; events over timers |
| `scripting` | base | on-demand injection under `activeTab`; no declarative content script |
| `activeTab` | base | temporary host access after the user opens the popup; the only install-time page access |
| `offscreen` | Chromium overlays only | the WASM redactor host |
| `notifications` | Chromium/Firefox optional | local due-date and renewal reminders; never a push transport |
| optional host patterns | base, one product list | automatic capture on named sites; requested only after an in-product explanation |

`host_permissions` is empty at install. There is no `<all_urls>`, no `tabs` (the popup uses `activeTab`), and no `webRequest`. `optional_host_permissions` is used on Chromium; Firefox and Safari take the same patterns through `optional_permissions`, under one source list (`[confirm] (S-24)` on the exact key support at the pinned floors).

### 5.5 Enforcement

`just lint` runs ESLint (context boundaries, `no-restricted-imports`, `no-restricted-globals`, `jsx-a11y`, the L-148 barrel rule, the no-inline-literal rules) and `tsc --noEmit`. Extra extension rules:

- `background/`, `shared/` and `manifest/` may not reference `window`, `document`, `localStorage` or `sessionStorage` (a type-only guard is allowed in `shared/browser/`).
- `fetch` may appear only in `background/api/`; `XMLHttpRequest`, `WebSocket`, `EventSource` and `sendBeacon` may appear nowhere.
- `chrome.*`/`browser.*` may appear only in `shared/browser/`.
- The token store may be imported only by `background/session/` and `background/router/`.
- A manifest permission outside §5.4, a non-empty `host_permissions`, or a remote URL in the built bundle fails `manifest:check`/`check-budgets`.

---

## 6. Element types and comment syntax

### 6.1 Element mapping (the `typescript` column of `_element_map.toml`)

| Construct | Element file | Syntax |
|---|---|---|
| every hand-written `.ts`/`.tsx` file | `file.toml` | `/* … */` block with bare lines (no ` * ` prefix) before the first import |
| `type` alias, `interface`, props type | `type.toml` | TSDoc `/** … */`, ` * ` on every line |
| discriminated union, `as const` object (`ExtensionRequest`, `ExtensionResponse`, `ExtensionError`) | `union.toml` | TSDoc |
| member of the rare class (`{Project}ExtensionApi`) | `method.toml` | TSDoc |
| top-level function that is not a component or hook | `function.toml` | TSDoc |
| React function component | `component.toml` | TSDoc |
| `use*` function | `hook.toml` | TSDoc |
| property of a type or props type | `inline-property.toml` | one-line TSDoc |
| member of a union or `as const` object | `inline-member.toml` | one-line TSDoc |
| top-level `const` configuration value | `inline-constant.toml` | two-line TSDoc (`description - justification` / `Used by: …`) |
| one manifest/store message in `src/shared/i18n/manifestMessages.ts` | `message-entry.toml` | the `description` field of the generated `_locales` JSON, at least 40 characters |

No new cross-target element row is needed: the `typescript` cells of `_element_map.toml` already cover every construct the extension uses (the entry file takes `file.toml`; the message protocol takes `union.toml` and `inline-member.toml`; the injected UI takes `component.toml`; `_locales` takes `message-entry.toml`). The target's `comment-structures/` adds only the extension's section names (`## Extension Context:`, `Lifecycle:`, `Trust Boundary:`, `Registrations:`), never a new element type.

Exempt: `dist/**`, `manifest.json` (generated), `_locales/**` (generated; carries `description`), `node_modules/**`, test files and stories (file header only). A private helper takes one TSDoc line and no stakeholder block.

### 6.2 Rendering rules

Cited, never restated: `[cross_cutting] must_read = [".code-generation-config/stack/_cross_target/comment-structures/_rendering.toml", ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml", ".code-generation-config/stack/_cross_target/comment-structures/_element_map.toml", ".code-generation-config/stack/_cross_target/design-rules/comments/cross-language-comments.toml"]`.

The `typescript` rendering row this target uses: file header `/* … */` with bare lines; element docs TSDoc with ` * `; `no_block_tags = true` (no `@param`, `@returns` or `@throws`; `Parameters:`, `Returns:` and `Errors:` are labelled sections); stakeholder line ` * Created_on: {date}` in TSDoc and bare `Created_on: {date}` in the header; line length 100 (Prettier `printWidth`); exemptions as §6.1. The extension adds one file-header line, `## Extension Context: background | content | injected | popup | options | offscreen | shared | manifest`, so every file states its trust context.

### 6.3 Stakeholder metadata block

Every element template ends with exactly one `[[sections]] type = "include" path = ".code-generation-config/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"` entry, where the source places order 9. The generator expands the eight lines (`Created_on`, `Created_by`, `Updated_on`, `Updated_by`, `Reviewed_by`, `Review_date`, `Domain_expert`, `Related_tickets`) from `config/developer.toml`, `config/reviewer.toml` and `config/mode.toml`; dates read like `4th-Nov-2026`; `Related_tickets` is `N/A` (L-06). `stack/browser-extension/comment-structures/comment-conventions/formatting.toml [domain_expert_defaults.by_context]` sets per-context roles: `background`, `shared`, `manifest`: `Tech Lead`; `popup`, `options`, `injected`: `Design Lead`; `content`, `offscreen`: `Tech Lead`.

A component, as the generator renders it (synthetic):

```tsx
/*
# Loan Capture Button
One action beside a selection on a library page: attach the selected text to the open loan after redaction.

## Architecture Layer: injected
## Extension Context: injected
## Bounded Context: loan
## Team: AI Developer
*/
import { Button } from "@{project}/ui";
import { FormattedMessage } from "@{project}/i18n";

/**
 * Purpose: Renders the capture action inside the extension's Shadow root, so a member can attach
 * the selected catalogue text (for example a due date) to the open loan after it is redacted.
 *
 * Props: `selection` - the validated page selection, never raw DOM; `disabled` - true while a
 * capture is in flight or the member is signed out.
 *
 * State: Stateless; the pending state comes from the injected root, and activation is a callback.
 *
 * Accessibility: The button is reachable by Tab inside the shadow root, has a text label and a
 * 24 by 24 CSS pixel target; Escape closes the panel and returns focus to the host trigger.
 *
 * Strings & Tokens: `capture.action`, `capture.pending`; tokens `--color-surface`, `--space-3`.
 *
 * Created_on: 4th-Nov-2026
 * Created_by: {developer.name}
 * Updated_on: N/A
 * Updated_by: N/A
 * Reviewed_by: Tech Lead
 * Review_date: N/A
 * Domain_expert: Design Lead
 * Related_tickets: N/A
 */
export function LoanCaptureButton({ selection, disabled }: LoanCaptureButtonProps) { /* … */ }
```

(`{developer.name}` stands for the value the generator reads from `config/developer.toml`.)

### 6.4 Section sets per element

- `component.toml`: `Props:`, `State:`, `Rendering:`, `Accessibility:`, `Motion:` (reduced-motion behaviour), `Strings & Tokens:`.
- `hook.toml`: `Query Key:` or `Mutation:`, `Errors:` (which `ExtensionError` kinds and message ids), `Cancellation:` (the `AbortController` and the message request id).
- `union.toml`: `Variants:`, `Unknown Handling:` (a message type the receiver does not know is rejected with a typed error, never silently dropped).
- `function.toml`/`method.toml`: rust-backend's sections minus `Generics:`/`Lifetimes:`, plus `Type Parameters:` when the function is generic and `Execution Context:` (one of the §6.2 contexts).
- `file.toml` (the header only): `## Extension Context:` is mandatory; a background file adds `Lifecycle:` (when the worker may die and what survives) and `Registrations:` (the listener names and when they register), a content file adds `Trust Boundary:` (what it may read and what it must never hold), and a manifest source adds `Manifest Overlay:` (the keys it adds over the base).
- Word minimums copy the rust-backend analogue of each element per section, as kotlin-app §8 does; the new sections take kotlin-app's table values (25 words; per-entry lists 10 words per entry).

---

## 7. File inventory (the `stack/browser-extension/` config folder, generated 5th-Nov-2026)

| Sub-folder | Files (estimate) | Content |
|---|---|---|
| `folder-structures/` | 20 | `extension-workspace` (§2.1), `manifest` and `manifest-overlays` (§2.3), one per context (`background`, `content`, `injected`, `popup`, `options`, `offscreen`), `shared-protocol`, `shared-storage`, `shared-browser-api`, `i18n-locales`, `permissions`, `packaging`, `store-listings`, `wasm-host`, `generated`, `built-outputs`, `testing` |
| `design-rules/` | 40 | `_cross_cutting/` 19 (`layer-dependencies`, `extension-contexts`, `trust-boundaries`, `runtime-messaging`, `manifest`, `permissions`, `background-lifecycle`, `storage`, `auth-session`, `external-dependencies`, `no-inline-literals`, `naming`, `module-files`, `i18n`, `accessibility`, `security-csp`, `observability`, `testing`, `performance-budgets`); `background/` 7 (listeners, router, session, alarms, offscreen, notifications, api-transport); `content/` 4 (isolation, page-bridge, injection, capture); `ui/` 4 (popup, options, injected-ui, design-tokens); `manifest/` 2 (overlays, permissions); `wasm/` 1 (redactor-host); `store/` 3 (review, privacy, packaging) |
| `code-structures/typescript/` | 30 | one or more templates per category of §4.1 with a full commented `output_example`: 30 templates: background 7 (listeners, router, session, api, alarms, offscreen client, notifications), content 3, injected 2, popup 3, options 2 (components, hooks), shared 6, manifest 3 (base, overlay, build), packaging 2 (package, listings), tests 2 (unit, e2e). The `src/offscreen/` document is the offscreen client's host page and takes the `background/offscreen.toml` client template plus the `offscreen/` comment templates; it is not a 31st template |
| `comment-structures/` | 55 | per context the element files of §6.1 that occur there (background 8, content 6, injected 6, popup 7, options 6, offscreen 5, shared 9, manifest 4, `composition_root/` 2), `comment-conventions/{formatting,none-vs-na}.toml` |
| `compliance-test-prompts-for-llm-agent/` | 1 | one row per `rule_id`, the manifest/permission/origin rows, the four `_cross_target` citation rows (`wire-contract`, `model-opacity`, `project-identity`, `feature-scope`), the "mechanical checks first" paragraph |
| **Total** | **146** | |

No `shared/_template` mirror (`mirror = false`): the target has no module/shared split. The count is about half of `react-web`'s 264 and fits the 140–160 estimate; a future `safari/` Swift slice would add ~20–25 files and is out of scope.

---

## 8. Depth calibration

| Sub-folder | Match in depth | New section types |
|---|---|---|
| `folder-structures/` | `stack/react-web/folder-structures/web-workspace.toml`; `stack/rust-backend/folder-structures/domain/models/value_objects.toml` | `[context]` (name, DOM, trust, entry), `[manifest]` (base keys, overlay keys), `[permissions]` (required, optional, per-browser), `[lifecycle]` (worker death, what survives, alarms) |
| `design-rules/` | `stack/react-web/design-rules/_cross_cutting/layer-dependencies.toml`, `security-headers.toml`, `external-dependencies.toml` | `[contexts]`, `[trust]`, `[message_operations]`, `[manifest_overlays]`, `[csp]`, `[alarm_budget]`, `[permission_requests]` |
| `code-structures/typescript/` | `stack/react-web/code-structures/typescript/ui/_template/component.toml`, `.../shared/_template/hooks.toml` | `[imports]` order (React, `@{project}/*`, relative), `[exports]` (one primary), `[context]` (the file's context and its forbidden imports) |
| `comment-structures/` | `stack/react-web/comment-structures/ui/_template/component/component.toml`; kotlin-app's `composable.toml` | the §6.4 sections (`Lifecycle:`, `Trust Boundary:`, `Registrations:`, `Execution Context:`) |
| compliance | `stack/react-web/compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md` | rows for the permission allowlist, the no-remote-code scan, the token-storage scan, the per-browser overlay parity, the CORS origin list |

---

## 9. Boundary obligations (from `stack/_cross_target/`)

### 9.1 File-level verdicts (all 20 files)

| Rule (`rule_id`) | Verdict for `browser-extension` | One-line reason |
|---|---|---|
| `cross-target-rules` | binds | every registry id; the index and the onboarding list |
| `monorepo-layout` | binds; `[android_build]` excludes it | the extension builds with pnpm and Vite, never Gradle (§2.1) |
| `contracts-workspace` | binds | it consumes the generated contract types through `react-web`; never a copied DTO (S-17) |
| `cross-workspace-owners` | binds | the ban groups' scans reach its code; `single_client_path` excludes the third client (S-17) |
| `generated-artefacts` | binds | it consumes the committed TS types and the built WASM, and adds its own package outputs |
| `project-identity` | binds | `@{project}/extension`, `{display_name}` in the manifest, the three extension ids, the `X-App-Version` token |
| `naming-translation` | binds | the `typescript` rows already exist; the entry-file exemption is local |
| `principle-matrix` | binds | every row P1–P13; the idiom is the context model of §3 |
| `wire-contract` | binds | the third sanctioned client; `[clients] permitted` gains `browser-extension` |
| `model-opacity` | binds | no provider or model name in any context; no allowlist in the extension |
| `uniffi-contract` | excludes | a browser has no UniFFI host; the WASM seam is separate (§9.2.3) |
| `c-abi-contract` | excludes | no C host in a browser; it consumes the WASM package, never the C header (§9.2.4) |
| `versioning-compatibility` | binds | wire version plus the existing `wasm` seam; no new seam |
| `shared-vocabularies` | binds | the `typescript` column and its generated projection already exist |
| `error-code-registry` | binds | the generated `ErrorCode` union and one message per code in the three locales |
| `security-privacy` | binds | no secret in any context; the token is in `storage.session`; the pattern scans cover the root |
| `redaction` | binds | it runs rust-sdk's `Redactor` through WASM before text leaves the browser |
| `observability-correlation` | binds | one correlation id per operation; the log allow-list; no telemetry |
| `cross-language-comments` | binds | the `typescript` element and rendering rows; `_locales` takes `message-entry` |
| `feature-scope` | binds | every feature names a `browser-extension` owner module in the product lock |

### 9.2 Inner scopes

| File | Table | Verdict | Reason |
|---|---|---|---|
| `monorepo-layout` | `[android_build]` | excludes | §2.1: `web/extensions/browser-extension/` builds with pnpm and Vite, never with the Gradle build |
| `cross-workspace-owners` | `[banned.rust_workspaces]` | binds | no Cargo manifest under the extension; the scan finds nothing |
| `cross-workspace-owners` | `[banned.model_provider]` | binds | no model or provider SDK in any context; safety-critical, and a bind needs no ledger exception |
| `cross-workspace-owners` | `[banned.any_client]` | binds | no ads, push, analytics, crash-reporting or payment SDK; `browser.notifications` is local, not a push transport |
| `cross-workspace-owners` | `[banned.single_client_path]` | **excludes** | S-17 names `browser-extension` and this full scope: it is the third sanctioned client, with `web/packages/api-client` as its one transport (L-07 as amended by S-17) |
| `cross-workspace-owners` | `[banned.android_manifests]` | binds | no `AndroidManifest.xml` under the extension; the scan finds nothing, and a bind needs no safety-critical exclusion |
| `model-opacity` | `[grep_patterns]` | binds | no provider or model identifier in the extension; the `web/` scan root already covers the nested root |
| `security-privacy` | `[play_policy]` | **excludes** | S-50: no AndroidManifest.xml and no Play surface; the extension's manifest rules are `cross-workspace-owners.toml [banned.android_manifests]`, so a bind would add no obligation |
| `redaction` | `[redaction_points]` | binds | the extension runs redaction point 1 through rust-sdk's own `Redactor` in WASM before text leaves the browser |
| `principle-matrix` | each `[[principles]]` row | binds all P1–P13 | P1/P11 §3.2; P2 §5; P3 §4.3; P4 §4.4; P5 one `ExtensionError` union; P6 constants in `shared/constants`; P7 §4.3; P8 §6; P9 §3.4; P10 the router validators; P12 no speculative library; P13 the generated types |

No other inner scope exists. `[contracts_owners]`, `[root_claude_md]`, `[banned]`'s note, `[quick_checklist]` and the rule's ordinary tables take their file's scope.

### 9.3 Forbidden edges around the extension

- `web/extensions/browser-extension/ → web/apps/*`: forbidden. The extension imports `web/packages/*` only, through their `exports` entries.
- `web/extensions/browser-extension/ → contracts/`, `backend/`, `sdk/`, `android/`, `c/`, `workers/`, `graphics/`: forbidden as source, path or manifest edges. The allowed forms are the committed `generated-types` package and the built `wasm-redactor/pkg/`.
- `web/apps/* → web/extensions/*`: forbidden. The web apps never import the extension.
- Any other target → `web/extensions/*`: forbidden.
- Inside the extension: `background` ↔ another context's file; `content`/`injected` → `api-client` or `storage.session`; `popup`/`options` → `api-client` or the token; `shared` → a context; `offscreen` → a UI context. Cross-context calls are `runtime` messages only.
- The page bridge does not make the page a client: no page message may name a route, a URL, a header, a token or a raw storage key.

### 9.4 The extension's CSP and header set

`content_security_policy.extension_pages` is generated per build from one constant. The policy keeps to the directives every pinned browser accepts (`script-src`, `object-src`, `worker-src`); the backend origin is enforced by CORS and the optional host list, not by `connect-src`:

| Directive | Value |
|---|---|
| `script-src` | `'self' 'wasm-unsafe-eval'` (the redactor; Chrome disables WebAssembly without it) |
| `object-src` | `'self'` |
| `worker-src` | `'self'` |

No `'unsafe-eval'`, no `'unsafe-inline'`, no remote script, no `sandbox` page. `web_accessible_resources` is empty: the injected UI's CSS is bundled and its icons are inline SVG, so a page cannot load or probe an extension file. `fetch` uses `credentials: "omit"`; there is no cookie and no `event.data` that carries a token.

### 9.5 Obligations per contract

| Contract | What the extension honours | Owner |
|---|---|---|
| Wire contract | `/api/v1` paths from the generated `PATH_*` constants, never spelled; `Authorization: Bearer`; `X-Correlation-Id` minted per operation; `X-Protocol-Version` from the generated constant; `X-App-Version: {project}-extension/<version>`; `X-Device-Id` per install; `Idempotency-Key` on **every** POST, minted once per logical operation and kept across retries; the envelope and `details` only for `VALIDATION_FAILED`; cursor pagination with `page_size` ≤ `MAX_PAGE_SIZE`; bodies ≤ `MAX_JSON_BODY_BYTES`; 426 renders the update-required state; 429 waits `Retry-After`; a 404 on a foreign id is "not found", never "forbidden"; no WebSocket, no cookie, no token in a URL; the three extension origins in the CORS allowlist | `_cross_target` defines, backend serves |
| Model opacity | No provider, model, prompt, token count or routing hint in any context or in the injected UI; no allowlist in the extension; the log allow-list only | `_cross_target` |
| Redaction | Redaction point 1 runs in the browser before text leaves it: secrets become `<SECRET>`, loan identifiers become numbered placeholders, and the map lives only in the offscreen/background host's memory and is dropped on sign-out or teardown; a failure to load the redactor refuses the send | `_cross_target`, `rust-sdk` |
| Security and privacy | No secret in any bundle (only the public base URL and the public Chrome key); the bearer in `storage.session`, never in local/sync storage, a cookie or a URL; the `[pii_patterns]`/`[secret_patterns]` scans cover the root; no third-party analytics or crash reporting | `_cross_target` |
| Observability | The correlation id is shown as the "reference id" on every error; development logs carry only the allow-listed fields; production logs nothing; no telemetry route is called | `_cross_target` |
| Versioning | `X-Protocol-Version` sent and compared; `wasm_api_version()` checked on host start against the expectation committed in `web/packages/wasm-redactor`; a mismatch is `SDK_API_MISMATCH` and the composer refuses to send | `_cross_target`, `rust-sdk` |
| Product scope | Every feature names a `browser-extension` owner module in the product lock; a phase-2 feature generates no context, message or surface; the extension takes a feature's vocabulary from the lock, never invents one | `_cross_target` §1.1 |
| Comments | The `typescript` element and rendering rows; the UI catalogs and `_locales` entries take `message-entry`; the eight stakeholder lines on every hand-written element | `_cross_target` |

---

## 9a. Change requests for onboarding steps 3 to 6

Every item below was a change request; the branch applies those that do not wait for activation. The line numbers are the files at the 4th-Nov-2026 writing, before the edits they request; the named table or key is authoritative where one is given.

The A3 pass adds `stack/scripts/add_target_verdicts.py` (S-16), and step 4 applies these verdicts through it, in the one migration S-16 names: one literal verdict table that refuses a second run and fails if an id is already present. Only the 20 `_cross_target` design-rules files and their inner scopes are in scope; the other targets' design-rules files keep the id lists they were generated with and are not swept.

### 9a.1 Registry row and `[tree]`

`folder-structures/repo.toml`, after the `react-web` row (`[targets.react-web]` at line 106, `mirror` at line 115):

```toml
[targets.browser-extension]
# The Manifest V3 browser extension: Chrome, Edge, Firefox and Safari from one TypeScript codebase,
# nested in the web pnpm workspace (S-16, S-17). It imports web/packages/* as source and the built
# wasm-redactor package only, and it is the third client of the client wire contract (L-07 as
# amended by S-17).
roots = ["web/extensions/browser-extension/"]
languages = ["typescript"]
builds = ["extension"]
status = "active"
mirror = false
```

- `[tree] root_entries` (lines 176–194) gains **no** entry: the root starts with the existing `"web/"` entry. `[tree.entries] "web/"` (line 213) is amended to name `extensions/browser-extension/` beside `apps/` and `packages/`.
- No `reserved` entry changes.

### 9a.2 Dependency flow and forbidden edges

`design-rules/organization/monorepo-layout.toml`:

- `[dependency_flow.edges]` (line 133) gains, after the `react-web` row (line 148):
  ```toml
  # The extension imports web/packages/* as source (S-16, S-17) and the built wasm-redactor package
  # only; it never imports web/apps/*, and nothing imports web/extensions/. The WASM package is
  # reached through react-web; HTTP at run time is not a source edge.
  browser-extension = ["react-web"]
  ```
  The `react-web` side is source for `web/packages/*`, and the built WASM package is reached through `react-web`; HTTP at run time is not a source edge. There is no edge to `rust-sdk`: it would license a direct `sdk/` import the design forbids.
- `[forbidden_edges] web_to_web` (line 186) gains: `extensions/*` imports `packages/*` only through their `exports`, never `apps/*`; `apps/*` never import `extensions/*`; an extension never imports another extension. `web_source_edges` (line 185) needs no new line: the extension's `web/packages/*` imports are inside `web/`, and the cross-registry edge is the named exception below.
- `[forbidden_edges] targets_to_web` (line 187) becomes exactly the two named exceptions of S-16: `browser-extension -> react-web` (source, `packages/*` only) and `desktop -> react-web` (artefact-only, the built `dist`); nothing imports `web/extensions/`.
- `[android_build]` (line 204) adds `browser-extension` to `[android_build.excludes]` with the reason "§2.1: it builds with pnpm and Vite, never with the Gradle build".

`design-rules/organization/cross-workspace-owners.toml`:

- file `binds` (line 19) gains `browser-extension`.
- `[banned.rust_workspaces].binds` (line 120) gains `browser-extension`.
- `[banned.model_provider].binds` (line 141) gains `browser-extension`.
- `[banned.any_client].binds` (line 163) gains `browser-extension`; the `[banned.any_client].scope_note` names the extension's no-analytics/no-push rule.
- `[banned.single_client_path].binds` (line 177) does **not** gain `browser-extension`; the id is excluded from this scope, and `[banned.single_client_path.excludes]` gains, citing S-17:
  ```toml
  browser-extension = "S-17: `browser-extension` is the third sanctioned client of the client wire contract, with `web/packages/api-client` as its one transport and no WebSocket; a ledger row names the target and this full scope, as §7.2.1 requires"
  ```
  Its `reason` key also names the extension as the third client, after `rust-sdk` and the web app.
- `[banned.android_manifests].binds` (line 192) gains `browser-extension`; the `scope_note` says the scan finds no `AndroidManifest.xml` under the extension root.

### 9a.3 `[coverage]` cells and the comment tables

No new language column is needed. `typescript` is already a registry language and already has:

- a cell in every `[element_map.*]` row (`_element_map.toml`, rows 22–124);
- `[languages.typescript]` in `_rendering.toml` (line 67) — add `"browser-extension"` to `targets = ["react-web"]` (line 68);
- a cell in every `[translation.*]` row (`naming-translation.toml`, lines 44–121) and its `[coverage]` table (line 124);
- a cell in every `[values.*]` row (`shared-vocabularies.toml`, lines 61–158) and `[coverage.projections].typescript` (line 170), whose projection `contracts/xtask export-ts-types` already writes the package the extension consumes.

The other comment-table edits are the merged ones of CD-5:

- `_rendering.toml:16` `targets = ["rust-backend", "rust-sdk", "desktop"]`.
- `:31` `targets = ["kotlin-sdk", "kotlin-app", "wear-app"]`; `:43` becomes "in all three Kotlin targets' code-structure [formatting]".
- `:68` `targets = ["react-web", "browser-extension"]`.
- `:88` `targets = ["swift-sdk", "swift-app", "macos-app", "watchos-app"]`.
- `_element_map.toml:6-8` and `:17`: the language prose names the five new targets (`browser-extension` under typescript, `desktop` under rust, `wear-app` under kotlin, `macos-app` and `watchos-app` under swift).
- `_element_map.toml:75` "composable.toml for @Composable (the Kotlin app targets)".
- `:119` "none (the Kotlin apps' @Composable is composable.toml, a Kotlin-only element)".
- `:121` and `:129` "view.toml (every SwiftUI target: swift-app, macos-app and watchos-app)".
- `:127` "string-entry.toml (the Kotlin targets)".
- `_cross_target.md:357` and `:822`: "kotlin-app only" becomes "the Kotlin app targets".

No new `[coverage]` cell or projection is owed; every language already has one. The only values edit is a one-line note in `shared-vocabularies.toml [coverage.projections].typescript` that the extension's message parser asserts the same `Number.isSafeInteger`/id checks as the web entity parser.

The sibling edits CD-5 names: `wear-app.md` §9a.3 replaces "None." with a citation of this change request; `macos-app.md` §9a.5 keeps the existing `:121`/`:129` request and uses the merged text; `watchos-app.md` §9a item 4 adds `:129` to the existing `:121` edit.

### 9a.4 Seam hosts and `[[seams]]` rows

- `contracts/uniffi-contract.toml [hosts.*]`: **none**. The extension is excluded from the file; a browser has no UniFFI host.
- `contracts/c-abi-contract.toml [hosts.*]`: **none**. The extension is excluded; it consumes the WASM package, never the C header.
- `contracts/versioning-compatibility.toml`: **no new `[[seams]]` row**. The existing `wasm` row (lines 60–67) gains `browser-extension` in `carried_by` and `notes`: the extension compares `wasm_api_version()` on host start against the expectation committed in `web/packages/wasm-redactor`, reports a mismatch as `SDK_API_MISMATCH`, and refuses to send. No other seam is hosted. The same A3 pass applies CD-2's merged seam change (three new rows `desktop-ipc`, `relay` and `wear-companion` after the `c-abi` row and before `[seams_rules]`, `independent` "The nine numbers are independent: a change on one seam never bumps another", `new_seam` naming all three and `[quick_check]` naming nine): the extension hosts none of the three.

### 9a.5 Recipes, CI jobs and artefact tables

`folder-structures/repo.toml`:

- new `[justfile_recipes.fan_out.extension]` after `[justfile_recipes.fan_out.web]` (lines 347–355), after the table's `fmt` line:
  ```toml
  [justfile_recipes.fan_out.extension]
  owner = "browser-extension"
  lint = "cd web && pnpm install --frozen-lockfile && pnpm --filter @{project}/extension run typecheck && pnpm exec eslint extensions/browser-extension && pnpm exec prettier --check extensions/browser-extension && pnpm --filter @{project}/extension run manifest:check"
  test = "cd web && pnpm --filter @{project}/extension run test && pnpm --filter @{project}/extension run build:all && pnpm --filter @{project}/extension run check-budgets"
  package = "cd web && pnpm --filter @{project}/extension run package -- --target=chromium,firefox"
  fmt = "cd web && pnpm exec prettier --write extensions/browser-extension && pnpm exec eslint extensions/browser-extension --fix"
  ```
- `[justfile_recipes.by_workspace] recipes` (line 385) gains `"package-extension"` and `"export-extension-locales"`, and a new `[justfile_recipes.by_workspace.package-extension]` table (beside `build-wasm-redactor`, line 448) has `workspace = "web"`, `owner = "browser-extension"`, and the `pnpm --filter @{project}/extension run package` line.
- `[justfile_recipes.by_workspace.export-extension-locales]` runs `cd web && pnpm --filter @{project}/extension run i18n:build`; `just export-ts-types` and `just build-wasm-redactor` stay unchanged and are the extension's upstream recipes.
- new `[ci.jobs.extension]` after `[ci.jobs.web]` (lines 552–561), after the table's `nightly` line:
  ```toml
  [ci.jobs.extension]
  fan_out = "extension"
  runs = ["package"]
  before = ["just build-wasm-redactor"]
  extra = ["cd web && pnpm exec playwright install --with-deps chromium", "cd web && pnpm --filter @{project}/extension run test:e2e"]
  nightly = ["extension-e2e"]
  ```
  The root `[ci.jobs.web]` keeps the workspace-wide `lint`/`test` and therefore runs the extension's unit checks once; `[ci.jobs.extension]` owns the extension e2e, the manifest/permission checks and the packaging. A tagged `[ci.jobs.extension-release]` on `macos-26`, added at scaffold time (owner, 9th-Nov-2026), builds and uploads the four store artefacts; its Safari upload step carries `[confirm] (S-24)`.
- `[ci.jobs.audit]` (line 586) already audits `pnpm-lock.yaml`; add one line for the packaged extension's dependency set only if the packaging adds a runtime dependency (none is planned).

`design-rules/organization/generated-artefacts.toml` (the rule file):

- file `binds` (line 18) gains `browser-extension`; the same pass adds the other four new ids (CD-11).
- new extension-locales `[[artefacts]]` row in `folder-structures/generated/artefacts.toml`: `path = "_locales/{locales}/messages.json"`, `generator = "just export-extension-locales"`, `source = "src/shared/i18n/manifestMessages.ts"`, `owner_target = "browser-extension"`, `drift_check = "just check-drift; the RE-3 parity helper checks every locale of product/contracts/market.toml [market] locales"`.
- the host-library fields live in the data file's host-library `[[artefacts]]` row (the desktop request carries the text).

`folder-structures/generated/artefacts.toml` (the data file):

- new `[extension]` table after line 317: the four store ids (`chrome-web-store`, `edge-add-ons`, `addons.mozilla.org`, `app-store-connect`), the pinned floors and ids of §1.1, the package output names of §2.5, and the size budget (`[confirm] (S-24)`).
- the same pass adds `[desktop]`, `[macos]`, `[watchos]` and `[wear]` after line 317; `[ios]` (lines 299–316) gains the macOS fields and keeps `committed_generated_files` (2N + M + 8; 34 when N = 11 and M = 4).
- the IPC fixtures are `[hand_authored.desktop_ipc_fixtures]` with `path = "desktop/fixtures/ipc/"`, `why = "the versioned command and event contract examples"`, `check = "cargo xtask check-ipc + the web app's Vitest contract test"`, `assertions = [...]`, `readers = "the Rust contract test and web/apps/desktop's Vitest test"`, not a new `[[artefacts]]` row (the desktop request).

`stack/react-web/folder-structures/web-workspace.toml` (react-web's, change request C-1):

- `[workspace.workspace_file] packages` becomes `["apps/*", "packages/*", "extensions/*", "tooling/*"]` for the extension only; the desktop request adds no `packages` edit.
- `[workspace.scripts]` (lines 47–55): `typecheck`, `lint` and `test` include the extension exactly once through `pnpm -r`; `build`, `dev` and `e2e` filter it out with `--filter '!@{project}/extension'`, because the extension builds through its own recipe; `check_budgets` gains the extension's budget check.
- The desktop request adds `[apps.desktop]` mirroring `[apps.staff_console]` with `packages = ["ui", "api-client", "i18n", "generated-types"]` and `never = ["wasm-redactor", "audio", "charts", "wasm-graphics", "FetchTransport"]`, a `desktop_note = "apps/desktop/ (app 3: the Tauri UI, S-18)"` under `[apps]`, the three-app wording in the header description, `[apps].shared_shape` "all three apps" and `apps/desktop` in `[apps].no_app_imports`. The `[apps.staff_console].packages` and `[apps.web].packages` keys and `[packages].count = 8` stay unchanged: the extension is not an app and not one of the eight shared packages.

### 9a.6 Exact lines of other blueprints and rules that must change

Paths are relative to `_cross_target/design-rules/`; the short names sit in their own subfolder (`contracts/`, `naming/`, `organization/`, `security/`, `principles/`, `comments/`, `product/`, `observability/`). `folder-structures/` is under `_cross_target/`; `react-web/` is under `stack/`.

| File:line | Change |
|---|---|
| `contracts/wire-contract.toml:20` | file `binds` gains `browser-extension` |
| `.../wire-contract.toml:59` | `[clients] permitted` becomes `["rust-sdk", "react-web", "browser-extension"]` |
| `.../wire-contract.toml:60-63` | `statement` and `second_client` name the extension as the third sanctioned client; `browser` gains the extension's `X-App-Version: {project}-extension/<version>`, `X-Device-Id` per install and the three-origin CORS rule; `no_storage` records the `storage.session` exception (S-17). No context opens a stream: the old visible-surface sentence is deleted, not amended |
| `.../wire-contract.toml:166` and `:63` | `[auth].token` and `[clients].no_storage` record the `storage.session` exception; `unauthenticated` stays the four routes |
| `.../wire-contract.toml:188-192` | `[headers.HEADER_DEVICE_ID]` notes the extension's per-install id in `storage.local` |
| `.../wire-contract.toml:466-475` | `[who_implements]` gains `browser_extension` and amends `react_web` |
| `.../wire-contract.toml:476-494` | `[quick_check]` gains the extension lines (no token in a content script, no remote code, extension-origin CORS) and splits the old "no token in storage" line: the web app holds none, the extension holds it in `storage.session` (S-17) |
| `organization/cross-workspace-owners.toml:19,120,141,163,192` | the binds of §9a.2 |
| `organization/contracts-workspace.toml:17` | file `binds` gains `browser-extension` |
| `organization/cross-workspace-owners.toml:186` | `[banned.single_client_path.excludes]` gains `browser-extension` with the S-17 reason of §9a.2; the inner `binds` at `:177` stays unchanged |
| `organization/monorepo-layout.toml:18` | file `binds` gains `browser-extension` |
| `organization/monorepo-layout.toml:133-158` | the `[dependency_flow.edges]` row of §9a.2 |
| `organization/monorepo-layout.toml:186-187` | the `web_to_web` and `targets_to_web` strings of §9a.2 (`web_source_edges` is unchanged) |
| `organization/monorepo-layout.toml:204-232` | `[android_build.excludes]` gains `browser-extension` |
| `contracts/model-opacity.toml:18` | file `binds` gains `browser-extension` |
| `contracts/model-opacity.toml:102` | `[grep_patterns] binds` gains `browser-extension` |
| `contracts/model-opacity.toml:148` | `[scan_roots].today` names `web/extensions/browser-extension/` inside the `web/` root |
| `security/security-privacy.toml:15` | file `binds` gains `browser-extension` |
| `security/security-privacy.toml:39-46` | `[invariant]` records the extension's `storage.session` credential beside the sdk store |
| `security/security-privacy.toml:48-52` | `[secrets].only_client_credential` records the `storage.session` token exception (S-17) |
| `security/security-privacy.toml:58-80` | `[device_identity]` and `[encrypted_store]` record that the extension has no encrypted store and keeps the token in `storage.session` |
| `security/security-privacy.toml:81-85` | `[transport].tls` scopes the bundled-roots rule to the sdk owners and records that the browser clients (react-web and browser-extension) use the platform `fetch`/TLS stack |
| `security/security-privacy.toml:113-128` | `[play_policy].excludes` names `browser-extension` (S-50); the `no_android_manifest` note says the scan finds nothing, and the manifest rules are `cross-workspace-owners.toml [banned.android_manifests]` |
| `security/security-privacy.toml:181-196` | `[quick_checklist]`'s token line names the extension's `storage.session` beside the sdk store |
| `security/redaction.toml:14-27` | file `binds` gains `browser-extension` |
| `security/redaction.toml:54` | `[tokenisation_rules].mapping_home` records the extension's offscreen/background host memory and its loss on teardown |
| `security/redaction.toml:64-72` | `[redaction_points].binds` gains `browser-extension`; `device` names the offscreen/background WASM host |
| `security/redaction.toml:122` | `[quick_check]`'s mapping line names the extension's host memory beside the sdk store |
| `contracts/uniffi-contract.toml:19-30` | `[metadata.excludes]` gains the `browser-extension` line of §9.1 |
| `contracts/c-abi-contract.toml:17-30` | `[metadata.excludes]` gains the `browser-extension` line of §9.1 |
| `contracts/versioning-compatibility.toml:14-20` | file `binds` gains `browser-extension` |
| `contracts/versioning-compatibility.toml:60-67` | the `wasm` seam's `carried_by`/`notes` name both browser clients |
| `contracts/versioning-compatibility.toml:93-96` and `:150` | `[seams_rules]` `independent` becomes "The nine numbers are independent: a change on one seam never bumps another"; `new_seam` names `desktop-ipc`, `relay` and `wear-companion`; `[quick_check]` names nine seams (CD-2) |
| `organization/generated-artefacts.toml:18` | file `binds` gains `browser-extension` |
| `organization/generated-artefacts.toml:36-55` | the description's built-output list names the extension packages |
| `folder-structures/generated/artefacts.toml [[artefacts]]` | the extension-locales row joins the table (the row of §9a.5); the rule file keeps no `[committed.*]` copy |
| `folder-structures/generated/artefacts.toml [ios]` | `[extension]` goes after `[ios]`; `[ios]` gains the macOS fields, `committed_generated_files` (2N + M + 8; 34 when N = 11 and M = 4) stays |
| `naming/project-identity.toml:17` | file `binds` gains `browser-extension` |
| `naming/project-identity.toml [invariant] user_facing`, `[tokens.display_name] used_in`, `[never_hard_code] user_facing_name` and `[enforcement] positions` position 9 | the `{display_name}` wording becomes "the one place per platform: `app_name` on Android, `CFBundleDisplayName` (and `CFBundleName` on macOS) on Apple platforms, and the extension manifest `name` on the browser extension" |
| `naming/project-identity.toml:64` | `{project}` `used_in` gains `@{project}/extension` and `{project}-extension` |
| `naming/project-identity.toml [enforcement] positions position 10` | position 10 gains `@{project}/extension` and `{project}-extension/<version>` |
| `naming/project-identity.toml [enforcement] positions` | positions 13–15, after position 12 and before the closing `]`, in the order below; position 5 and position 9 change in the same pass |
| `naming/project-identity.toml [enforcement]` quick_check | "twelve [enforcement] positions" becomes "fifteen" |
| `naming/naming-translation.toml:18` | file `binds` gains `browser-extension` |
| `naming/naming-translation.toml:97` | the `typescript` file cell gains the fixed entry files (`background/index.ts`, `popup/main.tsx`) as an exemption, like a file route |
| `contracts/shared-vocabularies.toml:18` | file `binds` gains `browser-extension` |
| `contracts/shared-vocabularies.toml:122` | the `typescript` cell that names "the user web app" says "the browser clients"; no value changes |
| `contracts/error-code-registry.toml:17` | file `binds` gains `browser-extension` (no cell change) |
| `observability/observability-correlation.toml:14` | file `binds` gains `browser-extension` |
| `principles/principle-matrix.toml:17,45,53,61,69,77,85,93,101,109,117,125,133,141` | file `binds` and every one of the thirteen `[[principles]]` rows gain `browser-extension` |
| `comments/cross-language-comments.toml:14` | file `binds` gains `browser-extension`; `typescript_folds` at `:44` names the extension entry files and `_locales` |
| `product/feature-scope.toml:14` | file `binds` gains `browser-extension`; the product lock adds the extension owner per feature (product data, not this file) |
| `_cross_target_rules.toml:17` | file `binds` gains `browser-extension` |
| `_cross_target_rules.toml:172` | the `[scope_convention] registry` list names all sixteen ids |
| `_cross_target_rules.toml:215` | onboarding step 1's example names `browser-extension` and S-17 |
| `folder-structures/repo.toml:106-115` | the new registry row of §9a.1; `mirror` is at `:115` |
| `folder-structures/repo.toml [tree] entries "web/"` | the `web/` tree entry description |
| `folder-structures/repo.toml:347-355` | the `web` fan-out stays; the extension fan-out is new, after the table's `fmt` line |
| `folder-structures/repo.toml:384-385` | `package-extension` joins the by-workspace recipe list |
| `folder-structures/repo.toml:552-561` | `[ci.jobs.web]` stays the workspace check; `[ci.jobs.extension]` is new, after the table's `nightly` line |
| `react-web/folder-structures/web-workspace.toml [workspace.workspace_file] packages` and `[workspace.scripts]` | the workspace includes `extensions/*` and filters it exactly once (C-1); the app package lists and `[packages].count` stay unchanged |
| `react-web/design-rules/_cross_cutting/external-dependencies.toml` | no change: the extension owns `@types/chrome` and `web-ext` in its own table |
| `stack/_blueprints/react-web.md:57-92` | the `web/` tree gains `extensions/browser-extension/` |
| `stack/_blueprints/react-web.md:418-420` | the forbidden edges gain the `extensions/*` clauses of §9a.2 |
| `stack/_blueprints/react-web.md:625` | the L-149 reading gains one line: S-17 adds the extension as the third client and does not change the web app |
| `stack/_blueprints/_cross_target.md:335` | "all eleven" becomes "all sixteen" |
| `stack/_blueprints/_cross_target.md:452` | "all eleven / the ten non-worker / the nine active" becomes "all sixteen / the fifteen non-worker / the eleven active plus the five later", and `browser-extension`, `desktop`, `macos-app`, `watchos-app` and `wear-app` join the list |
| `stack/_blueprints/_cross_target.md:456-475` and `:478-492` | every file row and inner-scope row gains the five verdicts |
| `stack/_blueprints/_cross_target.md:357` and `:822` | "kotlin-app only" becomes "the Kotlin app targets" |
| `stack/_blueprints/_cross_target.md:857`, `:859`, `:890` | D1 names five Cargo workspaces, D3 names the browser extension and the watch relay, D34 gains the watch sentence |
| `stack/_blueprints/GENERATION.md:48` and §3 `:52-70` (table `:56-65`) | the onboarding route and the count table gain five rows: browser-extension 146, desktop 125, macos-app 286 (78 `rule_id`s, 82 compliance rows), watchos-app 185 (66 `rule_id`s, 70 compliance rows), wear-app 211 (61 `rule_id`s and 4 citation rows) |
| `stack/STACK.md:3`, `:11-25` | cite `:3` for the count and `:11-25` for the list. Leave `:3` at "eleven generated target folders" through A3; add `swift-sdk/` and `swift-app/` to the list in the same pass; insert `wear-app/` after `kotlin-app/` (`:16-17`) and `desktop/` after `graphics/` (`:21`); increment once per generation and end at sixteen. Do not write "twelve" |
| `stack/rust-backend/design-rules/presentation/middleware.toml:20` | the `cors` rule gains "the two web apps and the browser-extension background (`chrome-extension://`, `moz-extension://`, `safari-web-extension://`) are the callers that send an Origin header; a host permission never bypasses the preflight (B3, L-149, S-17)" |
| `stack/rust-backend/design-rules/_cross_cutting/boundaries/wire-contract.toml:78` | the `cors` rule gains the same sentence |
| `stack/rust-backend/design-rules/_cross_cutting/constants-placement.toml ENV_CORS_ALLOWED_ORIGINS` | the `CORS_ALLOWED_ORIGINS` note adds the three extension origins; the Firefox mechanism is `[confirm] (S-24)`: `moz-extension://<uuid>` is per-profile and cannot be composed from the gecko id, so it is matched at run time |

`project-identity.toml` position block, in S-16 order:

- **Position 13, browser-extension:** `{extension_id}`, `{gecko_id}`, `{safari_bundle_id}`, `{chrome_key}` and the four store identifiers (`chrome-web-store`, `edge-add-ons`, `addons.mozilla.org`, `app-store-connect`) wherever an overlay, a packaging file, a store listing or a CI step names one. The package and version tokens are `@{project}/extension` and `{project}-extension/<version>`; these go in position 10, which gains both.
- **Position 14, desktop:** `{project}-desktop`, `{project}.desktop`, the MSIX `Identity Name`/`PackageFamilyName`, the window title/`productName`/MSIX `DisplayName`/tray tooltip/notification app name, the Linux `.desktop`/mutex/autostart names, the log/data/cache folder names and the keyring service/account names. No new token is introduced: `{project}.desktop` is a derived identifier, not a config key.
- **Position 15, watchos-app:** the exact text in `watchos-app.md` §9a item 7: "The watchOS companion's identifiers and paths (S-16, S-20): the modules `{Project}WatchShell`, `{Project}WatchRelay`, `{Project}WatchUI`, `{Project}WatchDesignSystem`, `{Project}WatchComplications`, `{Project}WatchCommon` and `{Project}WatchTesting` wherever a manifest, a project, a scheme or a source file names one; the file names `{Project}Watch.xcodeproj`, `{Project}Watch.xcworkspace`, `{Project}Watch.xctestplan` and `{Project}Watch.entitlements`; the project name in `project.pbxproj` (`PBXProject "{Project}Watch"`); the scheme `{project}-watch`; the `xcodebuild` arguments `-scheme {project}-watch`, `-testPlan {Project}Watch` and `-workspace {Project}Watch.xcworkspace` in the Justfile, a script or CI; the watch app and widget bundle ids `{bundle_id}.watchkitapp` and `{bundle_id}.watchkitapp.widgets`; the App Group `group.{bundle_id}.watchkitapp`; and the embedded `Watch/{Project}Watch.app` path in the iOS archive."

Also in the same pass:

- Position 5 appends `{project}.wear.*` to the Gradle convention-plugin ids.
- Position 9 adds the extension manifest `name`/`short_name` and the store listing title, and the macOS `CFBundleName` value beside `CFBundleDisplayName`.
- `[invariant] user_facing` and position 9 write the one-place-per-platform sentence: `{display_name}` expands in one place per platform: `app_name` on Android, `CFBundleDisplayName` (and `CFBundleName` on macOS) on Apple platforms, and the extension manifest `name` on the browser extension.
- The `[enforcement]` quick_check changes "twelve" to "fifteen".
- The macOS half of position 9 is also requested in `macos-app.md` §9a.5; apply it once.

### 9a.7 `react-web` package changes

- **C-1** `web-workspace.toml` as §9a.5 (the shared workspace root).
- **RE-1** `web/packages/wasm-redactor`: the one entry point is `new RedactorClient({ expectedApiVersion })`; the package imports its worker as a Vite `?worker&url` entry and resolves it against the host's own origin, so the web app and the extension's offscreen/background hosts pass no `workerUrl` (the optional `workerUrl` exists only for a test stub) and no `workerFactory`. The extension passes only the committed `EXPECTED_WASM_API_VERSION`, and the client starts the package's bundled `assets/redactor.worker-<hash>.js` beside the bundled `shared_wasm_presentation_bg-<hash>.wasm`; there is no copy step and no second redactor wrapper.
- **RE-2** `web/packages/api-client`: expose a `TokenStore` port (`load`, `save`, `clear`) on `Session`, and keep the package DOM-free (no `window`/`document`, `fetch` and `crypto` only) so it runs unchanged in a service worker; the web app passes the in-memory store, the extension passes a `storage.session` store. No `api-client` dependency on a browser-extension API.
- **RE-3** `web/packages/i18n`: export the `_locales` message-id map and the parity helper the extension's `export-extension-locales` recipe reads, plus a framework-free `errors` subpath (`errorMessageId`, the `error.{CODE}` ids) so the background bundle does not pull in React; no runtime change for the web apps.

### 9a.8 Config keys

`config/project.toml [project]` gains `chrome_extension_key` (an empty value with `# [confirm] (S-24)` until the owner sets it). `{extension_id}` is derived from it; `{gecko_id}` `[confirm] (S-24)` and `{safari_bundle_id}` `[confirm] (S-24)` are derived from `name`/`bundle_id`. The `X-App-Version` token is `{project}-extension/<version>` and needs no key.

---

## 10. Decisions and assumptions

A proposed value is written `[confirm] (S-24)`; the ledger row S-17 is decided and S-24 holds the values it leaves open, so only such a value carries the marker.

| # | Decision | Reason |
|---|---|---|
| D1 | One `browser-extension` target at `web/extensions/browser-extension/`, nested in the existing pnpm workspace; not a third `react-web` app and not a separate `extension/` root | S-17, S-16; one install, one lockfile, one set of `web/packages/*` owners |
| D2 | Manifest V3, one base plus four overlays (Chrome, Edge, Firefox, Safari), generated and snapshot-tested; the toolbar action opens the manifest's `action.default_popup`, and no other flow is bound to the click (owner, 9th-Nov-2026) | S-17; Chrome 121+ refuses `background.scripts`, and one manifest with both keys cannot serve every browser |
| D3 | Chrome/Edge `service_worker`; Firefox/Safari `background.scripts` with `type: "module"`; one DOM-free background contract; Chromium offscreen document for the WASM host | S-17; the memo's per-browser background table |
| D4 | `storage.session` for the bearer, `TRUSTED_CONTEXTS` where supported, `storage.local` for the opaque per-install `DeviceId` and non-sensitive preferences; `storage.sync` only for non-sensitive preferences; no token in local, sync, a cookie or a URL; no server data is persisted in v1 | S-17, L-149 as amended; Safari has no encrypted sdk store |
| D5 | The extension is the third sanctioned client of the client wire contract; `web/packages/api-client` is its one transport; `cors` names `chrome-extension://{extension_id}`, `moz-extension://<uuid>` and `safari-web-extension://{safari_bundle_id}` explicitly | S-17, L-07; host permissions are not assumed to bypass CORS |
| D6 | `activeTab` + `scripting` + `storage` + `alarms` at install; `host_permissions = []`; optional hosts requested only after an in-product explanation; no `<all_urls>` | S-17; the minimum permission set |
| D7 | Permissions: `notifications` optional, Chromium/Firefox only; `offscreen` Chromium only; no `tabs`, `webRequest`, `cookies`, `nativeMessaging`, `externally_connectable` | the memo's browser matrix; D34 (no push) |
| D8 | Content scripts are injected on demand under `activeTab`, run in the isolated world, mount a Shadow root, and never hold the token or `api-client` | the trust model of §3.4; no declarative content script, no page-global writes |
| D9 | The background is the only context that builds `ApiClient` and reads the token; every other context calls the typed router | one HTTP client; a content script gets scoped results only |
| D10 | The router is an operation table with a per-context allowlist, not a URL/method proxy | P10, least authority; a compromised surface cannot fetch arbitrary URLs |
| D11 | No long-lived SSE in the background; `alarms` + cursor refetch (D39); no other context opens a stream; no WebSocket or `EventSource` | D9, D39; the worker may die at 30 s |
| D12 | The redactor runs in the offscreen document on Chromium and the background page on Firefox/Safari; the placeholder map lives only there and is lost on teardown | the memo; react-web §10.6; no unredacted text leaves the browser |
| D13 | Share `web/packages/{ui,i18n,api-client,generated-types,wasm-redactor}` as source through the named `browser-extension -> react-web` edge; never `web/apps/*` | S-16, S-17 |
| D14 | Vite multi-entry build with an in-repo manifest generator, not an extension framework plugin | P12; fewer owners, and the manifest is a small typed object |
| D15 | The one raw extension API is behind `shared/browser/{Project}ExtensionApi.ts`; no `webextension-polyfill` | one adapter, typed for the calls in use; no second API surface |
| D16 | Chrome/Edge 121+, Firefox 115+, Safari 16.4+ at generation `[confirm] (S-24)` | the memo's floors; recheck the exact pins at generation |
| D17 | Release order Chrome/Edge, Firefox, Safari; Safari through the App Store Connect ZIP packager; no Xcode wrapper in slice 1 | S-17; the packager removes Xcode, not necessarily the macOS upload step |
| D18 | Tests: Vitest + Testing Library + MSW for unit/component; Playwright persistent Chromium context for e2e; `web-ext lint`/smoke for Firefox; Safari manual/TestFlight | S-17; a WebKit extension harness is not proven |
| D19 | Store review per §1.1 and §5.3: single purpose, minimum permissions, privacy policy, no remote code, readable/minified-not-obfuscated code, AMO source ZIP, Firefox `data_collection_permissions`, Safari guideline 4.4 | the memo's store rules |
| D20 | Budgets `[confirm] (S-24)`: popup initial JS ≤ 150 KB gzip, injected ≤ 100 KB, background ≤ 80 KB, CSS ≤ 25 KB, redactor `.wasm` ≤ 150 KB (the existing gate), package ZIP ≤ 5 MB | no ledger row yet; the numbers are the extension's defaults, and the injected budget sits about 15% above the ~87 KB reference build (React and react-dom/client alone gzip to about 66 KB) |
| D21 | No telemetry, no analytics, no crash-reporting SDK; the correlation id is shown as the reference id; logs only the allow-listed fields in development | `_cross_target` D15, `observability-correlation.toml` |

Assumptions: the `web/` workspace root and lockfile stay `react-web`'s and accept one more package; `web/packages/*` exports are stable; the backend CORS configuration can name the three extension origins per environment; `storage.session` exists on every floor; Chromium has `offscreen`; the Safari packager accepts the ZIP with the Safari overlay; the Firefox ID and the Chromium key are set before the first store submission; the AMO `data_collection_permissions` schema is rechecked at generation because Mozilla's next policy set takes effect on 1st-Dec-2026.

---

## 11. Out of scope and later

- A native bridge: native messaging to a separately installed host, a Swift `safari/` slice, an App Group, and Safari's containing-app handler. Option B of the research; later, only for a product that needs installed-app capabilities.
- A generated Xcode wrapper for Safari: the App Store Connect ZIP packager is the v1 path; a wrapper is added only with the native bridge.
- Embedding the Safari extension in `swift-app`: never; `swift-app` is the iOS product app, and its extension targets are iOS app extensions, not Safari Web Extensions.
- A WASM core or the full Rust core in the browser: only the narrow `shared-wasm-bindings` redactor. SQLCipher, tokio and reqwest are not usable as the sdk uses them.
- Push and a push SDK: D34; `browser.notifications` is local and optional.
- `externally_connectable`, `nativeMessaging`, `webRequest`, `cookies`, `tabs`, `downloads`, a side panel as the primary surface, a Chromium-only API as a requirement, Firefox Android, Chrome on iOS, and Safari automation.
- A durable offline mutation queue; a second storage engine; a SQLite/WASM cache.
- Store submission automation beyond packaging and the release job. The tag-filtered `[ci.jobs.extension-release]` job is added at scaffold time (owner, 9th-Nov-2026); the exact App Store Connect API upload path is `[confirm] (S-24)`.
- Page-wide scraping, a page-global API, remote configuration, A/B testing, analytics, crash reporting and a payment-provider SDK.
- The `audio`, `charts` and `wasm-graphics` packages; a microphone capture in the popup; heavy rendering.
- Product feature selection: `product/product.toml [targets]` and the `extension` owner cells are product data, not this blueprint.

---

## 12. Revision notes

History moved out of the published stack.
