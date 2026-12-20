# Blueprint: `rust-runtime` (S-70)

> **Target ID:** `rust-runtime`  
> **Root:** `runtime/`  
> **Languages:** `["rust"]`  
> **Builds:** `["runtime"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-70` (extends `S-65`, `S-66`, `S-69`)

## 1. Purpose and Role

`rust-runtime` is Hachi's generic Rust runtime target for repositories that need:
1. A **portable pure transition core** (`domain` + `application`, zero OS/IO/async-runtime dependencies, mechanically verified against `wasm32-unknown-unknown`),
2. **Native service / daemon hosting** (`[[bin]]` thin entrypoint in `runtime/src/main.rs`), and
3. **Embeddable Rust library hosting** (`rlib` root package `{project}-runtime`, pure L-148 `runtime/src/lib.rs` with composition wiring in `runtime/src/wiring/`).

It preserves strict zero-exception 4-layer Hexagonal DDD (`presentation -> application -> domain <- infrastructure`) with zero `infrastructure -> presentation` or `presentation -> domain` exceptions.

## 2. Workspace Layout (`runtime/`, Cargo Workspace 6)

```text
runtime/
├── Cargo.toml                   # Workspace + root composition package {project}-runtime (rlib + bin)
├── Cargo.lock                   # Committed lock file
├── dependency-owners.toml       # Single-owner external crate registry
├── .cargo/config.toml           # [alias] xtask = "run -p xtask --"
├── src/
│   ├── lib.rs                   # Pure L-148 mod / pub use re-exports only
│   ├── main.rs                  # Thin native daemon entrypoint delegating to wiring/
│   └── wiring/                  # Pure composition root (wires infrastructure into application/presentation)
├── crates/
│   ├── {module}/
│   │   ├── domain/              # Pure domain models, transitions, ports (zero IO/async/serde; thiserror only)
│   │   ├── application/         # Use-cases & application DTOs/errors re-exporting pure domain contracts
│   │   ├── infrastructure/      # Driven adapters (persistence, timers, transport, runtime adapters)
│   │   └── presentation/        # Driving surface (CLI/RPC/embedded facade; imports *-application only)
│   └── shared/
│       ├── gateway/infrastructure/       # Sole importer of shared-api-infrastructure in runtime/
│       ├── observability/{domain,application,infrastructure}/
│       ├── clock/{domain,infrastructure}/
│       └── storage/{domain,infrastructure}/
└── xtask/                       # Enforcer: cargo xtask check (firewall + wasm32 portability on portable crates)
```

## 3. Contract Consumption & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes the 6 client contract crates from `../contracts/crates/shared/...` (omitting `shared-api-presentation` unconditionally).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract crates from `[registries.{project}-contracts]` (never replacing `crates-io`) or `.contracts-cache/contract/rust/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional bans:** `presentation -> *-domain` banned; `infrastructure -> *-presentation` banned; `shared-api-presentation` banned across all of `runtime/`; `shared-api-infrastructure` confined strictly to `runtime/crates/shared/gateway/infrastructure`.
- **Portability gate:** Every crate tagged `portable = true` in `runtime/dependency-owners.toml` (all business `domain` and `application` crates by default) must compile cleanly for `wasm32-unknown-unknown` with zero OS/thread/async-runtime dependencies so `wasm-runtime` can reuse them directly or via versioned `[[upstream_artifacts]]`.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.rust_workspaces`, `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients] permitted`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-70`), `redaction:redaction_points` (`S-70`), `cross-workspace-owners:banned.android_manifests` (`S-70`), `cross-workspace-owners:banned.single_client_path` (`S-70`).
