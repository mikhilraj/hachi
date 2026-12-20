# Blueprint: `goose-sdk` (S-82)

> **Target ID:** `goose-sdk`  
> **Root:** `goose-sdk/`  
> **Languages:** `["goose"]`  
> **Builds:** `["goose_sdk"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-82` (extends `S-68`, `S-69`)

## 1. Purpose and Role

`goose-sdk` is Hachi's generic standalone, high-performance, zero-GC embeddable client SDK target in **Goose** (`https://aardappel.github.io/goose/`). Built with `goose check`, `goose build`, and `goose run`, it delivers strict zero-exception 4-layer Hexagonal DDD parity (`api -> application -> domain <- infrastructure`, matching `rust-sdk`, `kotlin-sdk`, `swift-sdk`, `typescript-sdk`, `cpp-sdk`, and `c-sdk` under `S-68` and `S-82`) over Goose's inline data stack: pure `.goose` `domain`, `application`, `api`, and `kernel/` layers (zero `extern fn`, zero `*.build` sidecars, zero hidden heap allocations or GC pauses), paired with `extern fn` + `*.build` C-interop driven adapters in `infrastructure/` over `libcurl` (multi), `yyjson`, and `sqlite3`, plus a stable Goose and C-ABI public `api/` surface backed by growing byte builders (`u8[>..]&`, bridged to C via `goose.h` `gs_rref` + `gs_bld_append`).

## 2. Package Layout (`goose-sdk/`)

```text
goose-sdk/
├── dependency-owners.toml               # Single-owner native C dependency registry (libcurl, yyjson, sqlite3)
├── api/
│   └── public-api.goose                 # Committed public Goose / C-ABI surface baseline (drift-checked in CI)
├── kernel/                              # Pure .goose SDK kernel types (SdkStatus, SdkError, ResourceId) OUTSIDE modules/shared/*/domain (D2, S-68, S-82)
├── src/
│   ├── composition/
│   │   ├── sdk.goose                    # Pure composition root & sole public umbrella entry point
│   │   └── sdk.build                    # Optional top-level link sidecar aggregating infrastructure C bridges
│   └── generated/                       # Drift-checked contract projections (error_codes.goose, wire_types.goose, feature_flags.goose)
├── modules/
│   ├── {module}/
│   │   ├── domain/                      # Pure .goose entities, value structs, port contracts, error enums (ZERO extern fn, ZERO *.build)
│   │   ├── application/                 # Pure .goose use-cases, DTOs, application errors (ZERO extern fn, ZERO *.build)
│   │   ├── infrastructure/              # Driven adapters implementing domain ports; extern fn + *.build C-interop bridges allowed here only
│   │   └── api/                         # Pure .goose public facade importing application, kernel, and shared/common/api ONLY (ZERO extern fn, ZERO domain/infra)
│   └── shared/
│       ├── common/api/                  # Public shared status/error/builder envelopes (SdkStatus, SdkError)
│       ├── core/application/            # Shared application failure & orchestration contracts
│       ├── observability/{domain,application,infrastructure}/
│       ├── transport/{domain,infrastructure}/  # libcurl (multi-handle async/pooled HTTP/TLS) via extern fn + *.build
│       ├── storage/{domain,infrastructure}/    # sqlite3 local persistence via extern fn + *.build
│       └── contracts/infrastructure/           # yyjson zero-copy JSON wire codec via extern fn + *.build
└── tests/
    └── all_tests.goose                  # Standalone Goose unit + conformance fixture suite with deterministic pure-.goose fake ports
```

## 3. Strict Boundaries, Inline-Stack Discipline & C-Interop Isolation

- **Zero `api -> */domain` and `api -> */infrastructure` skips (D2, S-68, S-82):** `goose-sdk/kernel/` lives strictly outside `modules/shared/*/domain` (matching `:sdk:kernel`, `{Project}SdkKernel`, `ts-sdk/src/kernel/`, `cpp-sdk/include/{project}/kernel/`, and `c-sdk/include/{project}/kernel/`), so `api/` never imports any `*/domain` or `*/infrastructure` module and never names domain entity structs or domain error enums.
- **Pure `.goose` inner layers (ZERO `extern fn` / ZERO `*.build`):** `domain/`, `application/`, `api/`, and `kernel/` are 100% pure `.goose` inline-data-stack code with ZERO `extern fn` declarations, ZERO `*.build` sidecars, and ZERO references to `libcurl`, `yyjson`, `sqlite3`, sockets, filesystems, or OS clocks. Time, network transport, and local persistence enter strictly through injected domain port contracts.
- **Idiomatic Goose error handling & builder ABI:** Expected domain, application, and SDK failures return explicit multiple-return `(Out, ErrEnum)` tuples with the error enum last (or non-local `return ... from` early exits within a bounded call extent); `assert(...)` is reserved strictly for broken invariants and bounds-check elimination, never for untrusted input or I/O failures. Variable-length byte outputs across public APIs and C-interop boundaries use Goose slices (`u8[:]`), fixed inline buffers (`u8[..64]`), and growing builders (`u8[>..]` / `u8[>..]&`, bridged to C via `goose.h` `gs_rref` and `gs_bld_append`). `goose-sdk/api/public-api.goose` tracks the committed public surface and fails CI on unreviewed drift.
- **Performance-first driven adapters behind single owners:** `libcurl` (multi-handle pooled/async HTTP/TLS), `yyjson` (zero-copy JSON serialization/deserialization), and `sqlite3` (local persistence) are bound strictly inside `modules/shared/*/infrastructure/` via `extern fn ... = "c_symbol";` and root/package `.build` sidecars (`c_sources = ["..."];`, `c_libs = ["curl", "yyjson", "sqlite3"];`), registered once each in `goose-sdk/dependency-owners.toml`.
- **Workspace & artifact mode parity (`S-69`):** `goose-sdk/` passes `goose check sdk.goose`, `goose build sdk.goose`, `goose run tests/all_tests.goose`, and `api/public-api.goose` drift verification standalone in both monorepo `mode = "workspace"` and polyrepo `mode = "artifact"`.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients]`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-82`), `redaction:redaction_points` (`S-82`), `cross-workspace-owners:banned.android_manifests` (`S-82`), `cross-workspace-owners:banned.rust_workspaces` (`S-82`), `cross-workspace-owners:banned.single_client_path` (`S-82`).
