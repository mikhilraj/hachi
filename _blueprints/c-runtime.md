# Blueprint: `c-runtime` (S-80)

> **Target ID:** `c-runtime`  
> **Root:** `c-runtime/`  
> **Languages:** `["c"]`  
> **Builds:** `["c_runtime"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-80` (extends `S-65`, `S-66`, `S-69`, `S-70`, `S-77`)

## 1. Purpose and Role

`c-runtime` is Hachi's generic C17/C23 runtime target for repositories that need:
1. A **freestanding / portable pure-C transition core** (`domain` + `application`, `-std=c17` with C23 opt-in, zero OS/POSIX/Win32/socket/filesystem/thread/`libuv` headers, zero global mutable state, zero direct `malloc`/`free` — all variable-sized storage arrives via explicit caller-supplied arena/buffer spans — compiling identically for native hosts, embedded targets, and `wasm32`),
2. **Native service / daemon hosting** (thin native daemon binary at `c-runtime/src/main.c` backed by `libuv` for event loops, timers, and IPC), and
3. **Embeddable C library hosting** (umbrella re-export header `c-runtime/include/{project}/runtime.h`, CMake library target `{project}_runtime`, and pure composition wiring in `c-runtime/src/wiring/`).

It preserves strict zero-exception 4-layer Hexagonal DDD (`presentation -> application -> domain <- infrastructure`) enforced mechanically by CMake target visibility (`{module}_domain`, `{module}_application`, `{module}_infrastructure`, `{module}_presentation`) and `#include` boundary checks, with zero `infrastructure -> presentation` or `presentation -> domain` exceptions.

## 2. Workspace Layout (`c-runtime/`, CMake + Ninja + CTest)

```text
c-runtime/
├── CMakeLists.txt               # Root CMake project ({project}_runtime lib + daemon bin + CTest)
├── CMakePresets.json            # Presets: lint, test, native-debug (ASan/UBSan), native-release, embedded-freestanding, wasm32
├── dependency-owners.toml       # Single-owner external C library registry + portable = true flags
├── .clang-tidy                  # Static analysis baseline (zero warnings, strict C17/C23 checks)
├── .clang-format                # 100-column formatting baseline
├── cmake/
│   ├── CheckBoundaries.cmake    # Enforces CMake target graph & #include layer firewall
│   ├── CheckPortability.cmake   # Verifies portable = true domain/application targets on native, embedded & wasm32
│   └── Sanitizers.cmake         # -Wall -Wextra -Werror -std=c17 + ASan/UBSan configuration
├── include/
│   └── {project}/runtime.h      # Pure umbrella re-export header for embeddable library consumers
├── src/
│   ├── main.c                   # Thin native daemon entrypoint delegating to wiring/
│   └── wiring/                  # Pure composition root (wires libuv/yyjson/sqlite3 adapters into application/presentation)
├── modules/
│   ├── {module}/
│   │   ├── domain/              # Pure freestanding C17/C23 models, transitions, vtable ports, status enums (zero OS/IO/malloc/libuv)
│   │   ├── application/         # Use-cases, DTOs, status mapping (pure freestanding C17/C23; depends on domain only)
│   │   ├── infrastructure/      # Driven adapters (libuv, yyjson, sqlite3, OS clocks)
│   │   └── presentation/        # Driving surface (embeddable C API & daemon RPC; depends on application only)
│   └── shared/
│       ├── gateway/infrastructure/       # Sole wire-contract client adapter in c-runtime/ (libuv + yyjson)
│       ├── observability/{domain,application,infrastructure}/
│       ├── clock/{domain,infrastructure}/
│       └── storage/{domain,infrastructure}/
└── tests/                       # CTest deterministic core suites, sanitizer runs, & conformance fixtures
```

Define configure and build presets for `lint` and `test`, and a matching CTest
preset for `test`. Run `cmake --preset test`, `cmake --build --preset test` and
`ctest --preset test --output-on-failure` from this package root.

For the example, stage the headers listed under `[install].module_headers` in
`folder-structures/composition_root.toml` from the selected module's layer include roots
into `include/`, preserving their relative paths. Install the project umbrella.
A consumer includes only `<{project}/runtime.h>` with the installed `include/` directory.
Keep concrete handlers, adapters, domain types and implementation headers private.

## 3. Contract Consumption, Portability & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated contract headers, error codes, and vocabulary definitions exported from `../contracts/` (omitting any backend-only presentation contracts unconditionally; wire transport stays confined to `modules/shared/gateway/infrastructure`).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract bundles from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional bans:** `presentation -> {module}_domain` banned; `infrastructure -> {module}_presentation` banned; backend-only presentation contracts banned across all of `c-runtime/`; wire client serialization/transport confined strictly to `c-runtime/modules/shared/gateway/infrastructure`.
- **Freestanding / portability gate:** Every CMake library tagged `portable = true` in `c-runtime/dependency-owners.toml` (all business `domain` and `application` targets by default) must be strictly pure freestanding/portable C17/C23 (only `<stddef.h>`, `<stdint.h>`, `<stdbool.h>`, `<limits.h>`, and bounded `<string.h>` primitives; zero `<unistd.h>`, `<sys/*>`, `<pthread.h>`, `<windows.h>`, `<winsock2.h>`, `<stdio.h>` file I/O, `<threads.h>`, `<time.h>`, or `<uv.h>` includes; zero global mutable state; zero direct `malloc`/`calloc`/`realloc`/`free` — explicit caller-supplied arena/buffer spans only) and compile cleanly for native hosts, embedded targets, and `wasm32`.
- **Single dependency ownership:** Native third-party C libraries (`libuv` for event loop/timers/IPC, `yyjson` for JSON wire/config codecs, `sqlite3` for local persistence) are pinned once at the root CMake build, registered in `c-runtime/dependency-owners.toml`, and wrapped strictly behind single-owner `modules/shared/{capability}/infrastructure` libraries.
- **Compiler & sanitizer baseline:** All targets compile with `-std=c17` (C23 opt-in), `-Wall -Wextra -Werror`, `clang-tidy`, and CTest runs under AddressSanitizer and UndefinedBehaviorSanitizer.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients] permitted`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-80`), `redaction:redaction_points` (`S-80`), `cross-workspace-owners:banned.android_manifests` (`S-80`), `cross-workspace-owners:banned.rust_workspaces` (`S-80`), `cross-workspace-owners:banned.single_client_path` (`S-80`).
