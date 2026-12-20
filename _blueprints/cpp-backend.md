# Blueprint: `cpp-backend` (S-75)

> **Target ID:** `cpp-backend`  
> **Root:** `cpp-backend/`  
> **Languages:** `["cpp"]`  
> **Builds:** `["cpp_backend"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-75` (extends `S-65`, `S-66`, `S-69`)

## 1. Purpose and Role

`cpp-backend` is Hachi's generic C++23 high-performance async backend target for services that need:
1. **Drogon on Trantor async I/O with C++20/23 coroutines** (`drogon::Task<T>`) isolated strictly in `cpp-backend/modules/shared/web/presentation/` so framework headers never leak into `domain` or `application`,
2. **Zero-exception, performance-first business core** built with `-Wall -Wextra -Werror` and explicit `std::expected<T, E>` error propagation (`-fno-exceptions` in `domain`/`application` targets, with strict exception-to-`std::expected` translation boundaries around third-party C++ libraries), and
3. **Strict 4-layer Hexagonal DDD** (`presentation -> application -> domain <- infrastructure`) mechanically enforced through CMake target visibility (`PRIVATE` vs `PUBLIC` link interfaces), header include directories, Clang-Tidy checks, and sanitizer verification (`ASan`/`UBSan`).

No `infrastructure -> presentation` or `presentation -> domain` exception is permitted anywhere in `cpp-backend/`.

## 2. Workspace Layout (`cpp-backend/`, CMake + Ninja + CTest)

```text
cpp-backend/
├── CMakeLists.txt                   # Root CMake project ({project}_cpp_backend), C++23, compiler flags
├── CMakePresets.json                # Presets: lint (Clang-Tidy), test (CTest), audit (ASan/UBSan + boundary checks)
├── vcpkg.json                       # Pinned third-party C++ dependencies (or conanfile.txt)
├── dependency-owners.toml           # Single-owner external library registry (drogon, simdjson/glaze, libpqxx)
├── .clang-format                    # ColumnLimit: 100, C++23 style
├── .clang-tidy                      # Static analysis, lifetime, modernization, and bugprone checks
├── cmake/                           # Boundary firewall, target helpers, and Clang-Tidy / sanitizer wiring
├── src/
│   ├── main.cpp                     # Thin native server entrypoint delegating exclusively to bootstrap/
│   └── bootstrap/                   # Pure composition root wiring adapters, DB pools, and Drogon controllers
├── modules/
│   ├── {module}/
│   │   ├── domain/                  # {module}_domain: pure C++23 entities, value objects, ports, std::expected errors
│   │   ├── application/             # {module}_application: stateless use-cases, DTOs, application errors
│   │   ├── infrastructure/          # {module}_infrastructure: async PostgreSQL repositories, driven adapters
│   │   └── presentation/            # {module}_presentation: Drogon controllers, wire mappers, HTTP error mapping
│   └── shared/
│       ├── web/presentation/        # Sole owner of Drogon HTTP/Trantor headers and coroutine router helpers
│       ├── json/
│       │   ├── infrastructure/      # Single owner of simdjson / glaze for outbound & persistence codecs
│       │   └── presentation/        # Single owner of simdjson / glaze for HTTP request/response codecs
│       ├── db/infrastructure/       # Single owner of async PostgreSQL (drogon::orm::DbClient / libpqxx)
│       ├── observability/{domain,application,infrastructure}/
│       └── clock/{domain,infrastructure}/
└── tests/                           # CTest unit, integration, sanitizer, and contract conformance suites
```

## 3. Build, Toolchain & Performance Discipline

- **Standard & Warnings:** `CMAKE_CXX_STANDARD 23`, `CMAKE_CXX_STANDARD_REQUIRED ON`, `CMAKE_CXX_EXTENSIONS OFF`, `-Wall -Wextra -Werror` across all first-party targets.
- **Zero-Exception Core:** `{module}_domain` and `{module}_application` compile cleanly under `-fno-exceptions` and propagate typed failures via `std::expected<T, E>`. Third-party libraries that may throw (such as `libpqxx` or Drogon helpers) are confined to `infrastructure` or `presentation` and wrapped in `try/catch` boundaries that translate failures into typed `std::expected` values before crossing layer borders.
- **Coroutine Discipline:** Async HTTP handlers and database calls use `drogon::Task<T>` on Trantor event loops with zero blocking I/O on event-loop threads, value/owned captures only across `co_await` suspension points, and bounded timeouts on every outbound call.
- **Verification Presets (`CMakePresets.json`):**
  - `lint`: Ninja build with Clang-Tidy and CMake `#include` / target-link boundary verification.
  - `test`: Ninja build + `ctest --preset test --output-on-failure` (deterministic in-memory fakes for domain/application + standalone conformance vectors).
  - `audit`: Ninja build with `-fsanitize=address,undefined -fno-omit-frame-pointer` + `ctest --preset audit --output-on-failure` and dependency-owner verification.

## 4. Contract Consumption & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated wire schemas, error-code registries, and contract fixtures from `../contracts/` (no direct `#include` into sibling workspace private sources).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract artefacts from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional Layer & Library Firewalls:**
  - `{module}_presentation` links `{module}_application` and `shared_web_presentation` / `shared_json_presentation` ONLY (never `{module}_domain` or `{module}_infrastructure`).
  - `{module}_infrastructure` links `{module}_domain` and shared infrastructure owners ONLY (never `*_presentation`).
  - `{module}_application` links `{module}_domain` ONLY (zero Drogon, simdjson, glaze, or PostgreSQL headers).
  - `{module}_domain` links zero outer-layer targets and zero third-party runtime libraries.
  - **Drogon** is gated strictly in `cpp-backend/modules/shared/web/presentation/` (HTTP/WebSocket) and `cpp-backend/modules/shared/db/infrastructure/` (`drogon::orm::DbClient` when selected).
  - **simdjson** / **glaze** are gated strictly in `cpp-backend/modules/shared/json/{infrastructure,presentation}/`.
  - **PostgreSQL** (`drogon::orm::DbClient` / `libpqxx`) is gated strictly in `cpp-backend/modules/shared/db/infrastructure/`.

## 5. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider` where applicable), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract`, `model-opacity` (client-facing HTTP responses enforce opacity; vendor adapters remain backend-internal), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction` (including `redaction:redaction_points`), `observability-correlation`, `cross-language-comments` (`[languages.cpp]` in `_rendering.toml`), `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-75`), `cross-workspace-owners:banned.android_manifests` (`S-75`), `cross-workspace-owners:banned.any_client` (`S-75`), `cross-workspace-owners:banned.single_client_path` (`S-75`), `model-opacity:grep_patterns` (`S-75`: backend infrastructure may wrap external providers behind driven ports while keeping client responses strictly opaque).
