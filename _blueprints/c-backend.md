# Blueprint: `c-backend` (S-78)

> **Target ID:** `c-backend`  
> **Root:** `c-backend/`  
> **Languages:** `["c"]`  
> **Builds:** `["c_backend"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-78` (extends `S-65`, `S-66`, `S-69`)

## 1. Purpose and Role

`c-backend` is Hachi's generic C17/C23 high-performance async backend target for services that need:
1. **`libh2o` async HTTP/1.1+2+3 server** (peak TechEmpower C throughput) isolated strictly in `c-backend/modules/shared/web/presentation/` so framework headers and `h2o_req_t` handles never leak into `domain` or `application`,
2. **Zero-exception, explicit-arena business core** built with `-Wall -Wextra -Werror -std=c17` (or `-std=c23`), explicit arena/allocator structs injected into `domain`/`application` (zero raw `malloc`/`free` or global mutable state in `domain`), checked integer arithmetic, zero unchecked casts, and explicit `{c_prefix}_status_t` status-code propagation, and
3. **Strict 4-layer Hexagonal DDD** (`presentation -> application -> domain <- infrastructure`) mechanically enforced through CMake library targets (`{module}_domain`, `{module}_application`, `{module}_infrastructure`, `{module}_presentation`), `PRIVATE` vs `PUBLIC` link interfaces, `#include` firewalls, Clang-Tidy checks, and sanitizer verification (`ASan`/`UBSan`).

No `infrastructure -> presentation` or `presentation -> domain` exception is permitted anywhere in `c-backend/`.

## 2. Workspace Layout (`c-backend/`, CMake + Ninja + CTest)

```text
c-backend/
├── CMakeLists.txt                   # Root CMake project ({project}_c_backend), C17/C23, strict warnings
├── CMakePresets.json                # Presets: lint (Clang-Tidy), test (CTest), audit (ASan/UBSan + boundary checks)
├── vcpkg.json                       # Pinned third-party C dependencies (or CMake lock / conanfile.txt)
├── dependency-owners.toml           # Single-owner external library registry (libh2o, yyjson, libpq)
├── .clang-format                    # ColumnLimit: 100, C17/C23 style
├── .clang-tidy                      # Static analysis, bounds, bugprone, and cert checks
├── cmake/                           # Boundary firewall, target helpers, and Clang-Tidy / sanitizer wiring
├── src/
│   ├── main.c                       # Thin native server entrypoint delegating exclusively to bootstrap/
│   └── bootstrap/                   # Pure composition root wiring arenas, adapters, libpq pools, and libh2o handlers
├── modules/
│   ├── {module}/
│   │   ├── domain/                  # {module}_domain: pure C17/C23 entities, value objects, vtable ports, status enums
│   │   ├── application/             # {module}_application: stateless use-cases, DTOs, application status codes
│   │   ├── infrastructure/          # {module}_infrastructure: async libpq repositories, driven adapters
│   │   └── presentation/            # {module}_presentation: libh2o handlers, wire mappers, HTTP error mapping
│   └── shared/
│       ├── allocator/domain/        # Explicit arena/allocator vtable contracts injected into domain & application
│       ├── web/presentation/        # Sole owner of libh2o HTTP/1.1+2+3 headers, event loop, and request pools
│       ├── json/
│       │   ├── infrastructure/      # Single owner of yyjson for outbound & persistence JSON codecs
│       │   └── presentation/        # Single owner of yyjson for HTTP request/response JSON codecs
│       ├── db/infrastructure/       # Single owner of async libpq PostgreSQL connections & parameterized queries
│       ├── observability/{domain,application,infrastructure}/
│       └── clock/{domain,infrastructure}/
└── tests/                           # CTest unit, integration, sanitizer, and contract conformance suites
```

## 3. Build, Toolchain, Memory & Event-Loop Discipline

- **Standard & Warnings:** `CMAKE_C_STANDARD 17` (C23 optional where supported), `CMAKE_C_STANDARD_REQUIRED ON`, `CMAKE_C_EXTENSIONS OFF`, `-Wall -Wextra -Werror -std=c17` across all first-party targets.
- **Explicit Arena & Safety Core:** `{module}_domain` and `{module}_application` never call raw `malloc`/`calloc`/`realloc`/`free` directly and hold zero mutable file-scope or static globals. Any dynamic allocation uses an explicit arena/allocator struct passed by pointer (backed per request by `h2o_mem_pool_t` or a bounded scratch arena in tests). Every size calculation uses checked integer arithmetic, every pointer conversion avoids unchecked casts, and every fallible function returns an explicit `{c_prefix}_status_t` annotated with `warn_unused_result` / `[[nodiscard]]` and writes out-parameters only on OK.
- **Non-Blocking Event-Loop Discipline:** `libh2o` event-loop threads execute zero blocking filesystem, DNS, `sleep`/`usleep`, or synchronous `PQexec` calls. PostgreSQL queries run through non-blocking `libpq` (`PQsendQueryParams` / `PQconsumeInput` / `PQisBusy` / `PQgetResult`) integrated with the event loop and bounded by explicit timeouts; every `PGresult` (`PQclear`) and `yyjson_doc` (`yyjson_doc_free`) is freed deterministically on both success and error paths.
- **Verification Presets (`CMakePresets.json`):**
  - `lint`: Ninja build with Clang-Tidy and CMake `#include` / target-link boundary verification.
  - `test`: Ninja build + `ctest --preset test --output-on-failure` (deterministic in-memory fakes, fixed arenas, and virtual clocks + standalone conformance vectors).
  - `audit`: Ninja build with `-fsanitize=address,undefined -fno-omit-frame-pointer` + `ctest --preset audit --output-on-failure` and dependency-owner verification.

## 4. Contract Consumption & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated wire schemas, error-code registries, and contract fixtures from `../contracts/` (no direct `#include` into sibling workspace private sources).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract artefacts from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional Layer & Library Firewalls:**
  - `{module}_presentation` links `{module}_application` and `shared_web_presentation` / `shared_json_presentation` ONLY (never `{module}_domain` or `{module}_infrastructure`).
  - `{module}_infrastructure` links `{module}_domain` and shared infrastructure owners ONLY (never `*_presentation`).
  - `{module}_application` links `{module}_domain` and shared domain/application contracts (`shared_allocator_domain`, `shared_clock_domain`, `shared_observability_domain`) ONLY (zero `libh2o`, `yyjson`, or `libpq` headers).
  - `{module}_domain` links zero outer-layer targets and zero third-party runtime libraries (only `shared_allocator_domain` where arena contracts are needed).
  - **`libh2o`** is gated strictly in `c-backend/modules/shared/web/presentation/`.
  - **`yyjson`** is gated strictly in `c-backend/modules/shared/json/{infrastructure,presentation}/`.
  - **`libpq`** is gated strictly in `c-backend/modules/shared/db/infrastructure/`.

## 5. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider` where applicable), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract`, `model-opacity` (client-facing HTTP responses enforce opacity; vendor adapters remain backend-internal), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction` (including `redaction:redaction_points`), `observability-correlation`, `cross-language-comments` (`[languages.c]` in `_rendering.toml`), `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-78`), `cross-workspace-owners:banned.android_manifests` (`S-78`), `cross-workspace-owners:banned.any_client` (`S-78`), `cross-workspace-owners:banned.single_client_path` (`S-78`), `model-opacity:grep_patterns` (`S-78`: backend infrastructure may wrap external providers behind driven ports while keeping client responses strictly opaque).
