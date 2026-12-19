# Blueprint: `typescript-sdk` (S-71)

> **Target ID:** `typescript-sdk`  
> **Root:** `ts-sdk/`  
> **Languages:** `["typescript"]`  
> **Builds:** `["ts_sdk"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-71` (extends `S-68`, `S-69`)

## 1. Purpose and Role

`typescript-sdk` is Hachi's generic standalone publishable npm SDK target (`@{project}/sdk`) for Node >= 20 and modern browsers with **zero React, Vite, DOM, or UI framework coupling**. It brings strict zero-exception 4-layer Hexagonal DDD parity (`api -> application -> domain <- infrastructure`, matching `kotlin-sdk` and `swift-sdk` under `S-68`) to TypeScript.

## 2. Package Layout (`ts-sdk/`)

```text
ts-sdk/
├── package.json                 # Publishable ESM package (@{project}/sdk), explicit "exports" map
├── pnpm-lock.yaml               # Committed lock file
├── tsconfig.json                # Strict TypeScript (no DOM-only globals in domain/application)
├── dependency-owners.toml       # Single-owner npm package registry
├── api/
│   └── public-api.d.ts          # Committed public surface baseline (drift-checked in CI)
├── tooling/
│   ├── eslint.config.mjs        # Bans ambient globals & layer skips in domain/application/api
│   └── check_boundaries.mjs     # Local TS layer-edge and barrel enforcer
└── src/
    ├── index.ts                 # Pure L-148 barrel exporting public API + composition factory only
    ├── kernel/                  # Public SDK kernel types OUTSIDE shared/*/domain (S-68 parity)
    ├── composition/             # Pure composition root (wires infrastructure adapters into application/api)
    ├── generated/               # Drift-checked contract projections (ErrorCodes, WireTypes, FeatureFlags)
    ├── modules/
    │   └── {module}/
    │       ├── domain/          # Pure entities, value objects, ports, errors (zero npm deps, zero globals)
    │       ├── application/     # Use-cases, application errors, re-exports for api (zero npm deps)
    │       ├── infrastructure/  # Driven adapters implementing domain ports
    │       └── api/             # Public module facade (imports application, kernel, shared/common/api ONLY)
    └── shared/
        ├── common/api/          # Public shared error/result envelopes
        ├── core/application/    # CoreFailure & shared application coordinator contracts
        ├── observability/{domain,application,infrastructure}/
        ├── transport/{domain,infrastructure}/  # Platform fetch / AbortSignal / WebSocket only
        ├── storage/{domain,infrastructure}/
        ├── clock/{domain,infrastructure}/
        ├── contracts/infrastructure/           # Wire codec & schema boundary adapter
        └── wasm-bridge/infrastructure/         # Optional artefact-only bridge to wasm-runtime pkg
```

## 3. Strict Boundaries & Acyclic Dependencies

- **Zero `api -> */domain` and `api -> */infrastructure` skips:** `ts-sdk/src/kernel/` sits outside `shared/*/domain` (matching `:sdk:kernel` and `{Project}SdkKernel` under `S-68`), so `api` never imports any `*/domain` or `*/infrastructure` module.
- **Zero ambient globals in `domain` and `application`:** `window`, `document`, `process`, `fetch`, `WebSocket`, `setTimeout`, `setInterval`, and `Date.now` are banned in `domain` and `application`; time and I/O arrive exclusively through injected `ClockPort`, `TransportPort`, and `StoragePort`.
- **Single-client-path & wire contract:** `typescript-sdk` joins `wire-contract.toml [clients]` using standard platform `fetch`, `AbortSignal`, and `WebSocket` inside `shared/transport/infrastructure` only, and stays bound to `cross-workspace-owners:banned.single_client_path` (banning third-party HTTP/gRPC libraries).
- **Acyclic WASM consumption:** `typescript-sdk -> wasm-runtime` is an optional **artefact-only** dependency on the built `wasm-runtime` package; `wasm-runtime` NEVER depends on `typescript-sdk`.
- **Standalone execution:** Builds, lints, typechecks, verifies `api/public-api.d.ts` drift, and runs unit + conformance fixture tests cleanly without sibling repos.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`, `banned.single_client_path`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract`, `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-71`), `redaction:redaction_points` (`S-71`), `cross-workspace-owners:banned.android_manifests` (`S-71`), `cross-workspace-owners:banned.rust_workspaces` (`S-71`).
