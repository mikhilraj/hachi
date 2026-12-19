# Blueprint: `wasm-runtime` (S-72)

> **Target ID:** `wasm-runtime`  
> **Root:** `wasm/`  
> **Languages:** `["rust", "typescript"]`  
> **Builds:** `["wasm"]`  
> **Mirror:** `false`  
> **Ledger Row:** `S-72` (extends `S-65`, `S-66`, `S-69`, `S-70`, `S-71`)

## 1. Purpose and Role

`wasm-runtime` is Hachi's generic browser Web Worker + `wasm32-unknown-unknown` runtime target. It hosts pure Rust state-transition cores inside a Web Worker with a bounded asynchronous host bridge, isolating browser persistence (OPFS / IndexedDB) and Worker timers (`setTimeout`, `performance.now`, `AbortSignal`) strictly outside the pure core and completely free of DOM APIs.

## 2. Flattened Workspace Layout (`wasm/`, Cargo Workspace 7 + Worker Host)

```text
wasm/
├── Cargo.toml                   # Virtual Rust workspace at depth 1 (no root package)
├── Cargo.lock                   # Committed lock file
├── dependency-owners.toml       # Single-owner Rust crate registry
├── .cargo/config.toml           # [alias] xtask = "run -p xtask --"
├── crates/
│   ├── {module}/
│   │   ├── domain/              # Pure domain models/transitions (zero wasm-bindgen/web-sys/IO)
│   │   ├── application/         # Use-cases & ports (zero wasm-bindgen/web-sys/IO)
│   │   ├── infrastructure/      # Driven WASM/host adapters
│   │   └── presentation/        # Driving WASM facade (imports *-application only)
│   └── shared/
│       ├── storage/domain/      # StoragePort & quota error contracts
│       ├── timers/domain/       # TimerPort & monotonic clock contracts
│       ├── wasm/presentation/   # Sole wasm-bindgen export boundary + wasm_runtime_api_version()
│       ├── host-storage/infrastructure/
│       ├── host-timers/infrastructure/
│       └── contracts/infrastructure/
├── cdylib/                      # Pure cdylib composition root ({project}-wasm-runtime)
├── xtask/                       # Enforcer: wasm32 closure, zero DOM/OS/thread crates, wasm-opt -Oz gzip gate
└── worker/                      # TypeScript Web Worker host & main-thread RPC client
    ├── package.json
    ├── pnpm-lock.yaml
    ├── tsconfig.worker.json     # lib: ["ES2022", "WebWorker"] — ZERO "DOM" lib
    ├── pkg/                     # Git-ignored built wasm-bindgen output (never committed)
    └── src/
        ├── index.ts             # Pure L-148 barrel exporting public Worker client facade
        ├── domain/              # Protocol version (EXPECTED_WASM_RUNTIME_API_VERSION), bounded-bridge ports, errors
        ├── application/         # Request queue, cancellation, quota & overload orchestration
        ├── infrastructure/
        │   ├── storage/         # OPFS / IndexedDB adapter + InMemoryStorage test double
        │   ├── timers/          # Worker setTimeout / performance.now + VirtualClock test double
        │   └── wasm-loader/     # Loads built pkg/ and checks wasm_runtime_api_version()
        ├── presentation/
        │   ├── worker/          # DedicatedWorkerGlobalScope message handler
        │   └── client/          # Main-thread WorkerRpcClient (transferable ArrayBuffer byte caps)
        └── composition/         # Pure Worker & client wiring
```

## 3. Strict Boundaries, Seam & Local Codes

- **Portable core reuse (monorepo & polyrepo):** In monorepo mode, `wasm/Cargo.toml [workspace.dependencies]` may reference ONLY `../runtime/crates/{module|shared/cap}/{domain|application}` (never `infrastructure`, `presentation`, `xtask`, or `runtime/` root). In polyrepo mode (`S-69`), it pins versioned portable crates via `[[upstream_artifacts]]`.
- **Strictly acyclic:** `typescript-sdk -> wasm-runtime` (artefact-only) is allowed; `wasm-runtime` NEVER depends on `typescript-sdk`.
- **Zero DOM in Worker:** `wasm/worker/tsconfig.worker.json` uses `lib: ["ES2022", "WebWorker"]` only; `window`, `document`, `localStorage`, `sessionStorage`, and `cookieStore` are mechanically banned in `wasm/worker/src/**`.
- **Transport isolation:** Network transport stays outside the Worker (or flows through an explicitly injected `TransportPort` callback); `wasm-runtime` stays bound to `cross-workspace-owners:banned.single_client_path` and excluded from `wire-contract`.
- **Seam `wasm-runtime` (`versioning-compatibility.toml [[seams]]`):** `wasm_runtime_api_version() -> u32` exported from `shared-wasm-presentation`, compared against `EXPECTED_WASM_RUNTIME_API_VERSION` on Worker init; mismatch reports `SDK_API_MISMATCH`.
- **Local error codes:** Declares `[local_codes] codes = ["STORAGE_QUOTA_EXCEEDED", "HOST_BRIDGE_OVERLOADED"]` for browser storage exhaustion and bounded host-bridge backpressure.
- **Size budgets:** Default gzipped `.wasm` and Worker JS budgets live in `_cross_target/folder-structures/generated/artefacts.toml [wasm_runtime]`.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.rust_workspaces`, `banned.model_provider`, `banned.any_client`, `banned.single_client_path`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `wire-contract` (`S-72`), `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-72`), `redaction:redaction_points` (`S-72`), `cross-workspace-owners:banned.android_manifests` (`S-72`).
