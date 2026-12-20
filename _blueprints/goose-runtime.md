# Blueprint: `goose-runtime` (S-83)

> **Target ID:** `goose-runtime`  
> **Root:** `goose-runtime/`  
> **Languages:** `["goose"]`  
> **Builds:** `["goose_runtime"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-83` (extends `S-65`, `S-66`, `S-69`, `S-70`, `S-80`)

## 1. Purpose and Role

`goose-runtime` is Hachi's generic portable **Goose** (`https://aardappel.github.io/goose/`) runtime target for repositories that need:
1. A **portable pure-Goose zero-GC inline-data-stack core** (`domain`, `application`, AND `presentation` — pure `.goose` files with inline fixed buffers `u8[..N]`, slices `u8[:]`, builders `u8[>..]`, multiple-return `(Out, ErrEnum)` with error last, `return ... from` structured propagation, `assert(...)` for broken internal invariants only, ZERO `extern fn`, ZERO `*.build` sidecars, ZERO OS/POSIX/Win32/socket/filesystem/thread/`libuv` calls, and ZERO domain types leaked into `presentation`, compiling identically across any Goose C backend or embedded target),
2. **Native service / daemon hosting** (thin native daemon entrypoint at `goose-runtime/main.goose` backed by `libuv` event loops, timers, and IPC via `extern fn` in shared infrastructure owners linked by the root `main.build`), and
3. **Embeddable Goose library hosting** (pure umbrella re-export module `goose-runtime/src/runtime.goose` and logic-free composition root wiring in `goose-runtime/src/wiring/`).

It preserves strict zero-exception 4-layer Hexagonal DDD (`presentation -> application -> domain <- infrastructure`) enforced mechanically by `hachi boundaries`, `goose check`, and local boundary/portability scripts, with zero `infrastructure -> presentation`, zero `presentation -> domain`, and zero `presentation -> infrastructure` exceptions.

## 2. Workspace Layout (`goose-runtime/`, `goose check` + `goose build` + `goose run`)

```text
goose-runtime/
├── dependency-owners.toml        # Single-owner external C library registry + portable = true flags
├── scripts/
│   ├── check_boundaries.sh       # Enforces 4-layer DDD import graph, extern fn & *.build firewall
│   └── check_portability.sh      # Verifies portable = true domain/application/presentation pure-.goose core
├── main.goose                    # Thin native daemon entrypoint delegating to src/wiring/
├── main.build                    # Native sidecar linking the registered owners’ C sources and libraries
├── src/
│   ├── runtime.goose             # Pure umbrella re-export module for embeddable library consumers
│   └── wiring/                   # Pure composition root (wires libuv/yyjson/sqlite3 adapters into application/presentation)
├── modules/
│   ├── {module}/
│   │   ├── domain/               # Pure portable .goose models, transitions, ports, error enums (ZERO extern fn, ZERO *.build, ZERO OS/libuv/socket/thread)
│   │   ├── application/          # Pure portable .goose use-cases, DTOs, error mapping (depends on domain only; ZERO extern fn / *.build)
│   │   ├── infrastructure/       # Driven adapters calling shared native owners
│   │   └── presentation/         # Pure portable .goose driving facades (depends on application ONLY; ZERO domain types, ZERO extern fn / *.build)
│   └── shared/
│       ├── gateway/infrastructure/       # Sole libuv owner, also the boundary for wire transport and codecs
│       ├── observability/{domain,application,infrastructure}/
│       ├── clock/{domain,infrastructure}/
│       └── storage/{domain,infrastructure}/
└── tests/
    └── all_tests.goose           # Deterministic pure-Goose core test runner & conformance fixtures
```

## 3. Contract Consumption, Portability & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated contract modules, error codes, and vocabulary definitions exported from `../contracts/` (omitting any backend-only presentation contracts unconditionally; wire transport stays confined to `modules/shared/gateway/infrastructure`).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract bundles from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional bans:** `presentation -> domain`, `presentation -> infrastructure`, `infrastructure -> presentation`, cross-module imports outside `modules/shared/`, backend-only presentation contracts across all of `goose-runtime/`, and wire client serialization/transport outside `goose-runtime/modules/shared/gateway/infrastructure`.
- **Portable pure-Goose core gate:** Every module layer tagged `portable = true` in `goose-runtime/dependency-owners.toml` (all `domain`, `application`, AND `presentation` modules by default) must be strictly pure `.goose` inline-data-stack code with ZERO `extern fn` declarations, ZERO `*.build` sidecars, ZERO OS/POSIX/Win32/socket/filesystem/thread/`libuv` calls, and ZERO global mutable state so the portable core compiles identically on every Goose C backend and embedded target.
- **Single dependency ownership:** Native third-party C libraries (`libuv` for event loop/timers/IPC, `yyjson` for JSON wire/config codecs, `sqlite3` for local persistence) are registered once in `goose-runtime/dependency-owners.toml` and wrapped strictly behind single-owner `modules/shared/{capability}/infrastructure` modules via `extern fn` + `*.build` sidecars (`c_sources = [...]`, `c_libs = [...]`), returning variable-length diagnostics or payloads through `u8[>..]&` builder parameters (`gs_rref` + `gs_bld_append`).
- **Compiler & test baseline:** All targets pass `goose check main.goose`, `goose build main.goose`, `goose run tests/all_tests.goose`, and `hachi boundaries`.

### Native host lifecycle

The `main.goose` template delegates to `src/wiring/wiring.goose`. The host project supplies
the two private C sources named in `main.build` and their libraries. The gateway's
`uv_bridge.c` owns libuv, including the monotonic clock. Storage's `item_store_bridge.c`
owns SQLite. Include `goose.h` in bridges that use Goose builders. The sample consumes
in-process close-item events and needs no wire codec.

Both opens return positive opaque handles and release partial state on failure. The gateway's
synchronous `gs_host_uv_next` waits for a close-item event, a shutdown request, or an error.
It returns 1 for an event, 0 to stop, and a negative value on failure. For each event the
bridge appends at most 64 ID bytes to the supplied builder and writes 0 or 1 to the active
flag. It must release borrowed references before returning. C never calls into Goose.
Wiring sends each event through the existing portable facade and saves through the storage
adapter. On stop or failure it closes every acquired handle once in reverse order. Each
close consumes its handle and returns zero on success. A clean stop exits 0. An open,
poll, application, save, or cleanup failure exits 1.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients] permitted`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-83`), `redaction:redaction_points` (`S-83`), `cross-workspace-owners:banned.android_manifests` (`S-83`), `cross-workspace-owners:banned.rust_workspaces` (`S-83`), `cross-workspace-owners:banned.single_client_path` (`S-83`).
