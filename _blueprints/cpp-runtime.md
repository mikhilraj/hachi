# Blueprint: `cpp-runtime` (S-77)

> **Target ID:** `cpp-runtime`  
> **Root:** `cpp-runtime/`  
> **Languages:** `["cpp"]`  
> **Builds:** `["cpp_runtime"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-77` (extends `S-65`, `S-66`, `S-69`, `S-70`)

## 1. Purpose and Role

`cpp-runtime` is Hachi's generic C++23 runtime target for repositories that need:
1. A **portable pure C++23 transition core** (`domain` + `application`, `-fno-rtti` friendly, `std::expected`, zero POSIX/Win32/socket/filesystem/thread/Boost includes, compiling identically for native hosts and Emscripten/`wasm32`),
2. **Native service / daemon hosting** (thin native daemon binary at `cpp-runtime/src/main.cpp` backed by `Boost.Asio` with an optional Linux `io_uring` backend), and
3. **Embeddable C++ / C-ABI library hosting** (umbrella re-export header `cpp-runtime/include/{project}/runtime.hpp`, CMake library target `{project}_runtime`, and pure composition wiring in `cpp-runtime/src/wiring/`).

It preserves strict zero-exception 4-layer Hexagonal DDD (`presentation -> application -> domain <- infrastructure`) enforced mechanically by CMake target visibility (`{module}_domain`, `{module}_application`, `{module}_infrastructure`, `{module}_presentation`) and `#include` boundary checks, with zero `infrastructure -> presentation` or `presentation -> domain` exceptions.

## 2. Workspace Layout (`cpp-runtime/`, CMake + Ninja + CTest)

```text
cpp-runtime/
├── CMakeLists.txt               # Root CMake project ({project}_runtime lib + daemon bin + CTest)
├── CMakePresets.json            # lint, test, native-debug (ASan/UBSan), native-release, wasm32-emscripten
├── dependency-owners.toml       # Single-owner external C++ library registry + portable = true flags
├── .clang-tidy                  # Static analysis baseline (zero warnings, no raw owning new/delete)
├── .clang-format                # 100-column formatting baseline
├── cmake/
│   ├── CheckBoundaries.cmake    # Enforces CMake target graph & #include layer firewall
│   ├── CheckPortability.cmake   # Verifies portable = true domain/application targets on native + wasm32
│   └── Sanitizers.cmake         # -Wall -Wextra -Werror + ASan/UBSan configuration
├── include/
│   └── {project}/runtime.hpp    # Pure umbrella re-export header for embeddable library consumers
├── src/
│   ├── main.cpp                 # Thin native daemon entrypoint delegating to wiring/
│   └── wiring/                  # Pure composition root (wires infrastructure into application/presentation)
├── modules/
│   ├── {module}/
│   │   ├── domain/              # Pure C++23 models, transitions, ports, errors (zero OS/IO/Boost)
│   │   ├── application/         # Use-cases, DTOs, ApplicationError (pure C++23; depends on domain only)
│   │   ├── infrastructure/      # Driven adapters (Boost.Asio/io_uring, simdjson/glaze, sqlite3/SQLiteCpp)
│   │   └── presentation/        # Driving surface (embeddable C++/C-ABI facade & daemon RPC; depends on application only)
│   └── shared/
│       ├── gateway/infrastructure/       # Sole wire-contract client adapter in cpp-runtime/
│       ├── observability/{domain,application,infrastructure}/
│       ├── clock/{domain,infrastructure}/
│       └── storage/{domain,infrastructure}/
└── tests/                       # CTest deterministic core suites, sanitizer runs, & conformance fixtures
```

The shared workspace commands and standalone CI use named presets in this package.
Define both configure and build presets for `lint` and `test`, and a CTest preset
named `test` with the same configure preset. The lint build runs Clang-Tidy.
The test configuration can inherit `native-debug` with tests enabled. Ensure that
`cmake --preset test`, `cmake --build --preset test` and
`ctest --preset test --output-on-failure` run in sequence from the package root.

For the example, stage the headers listed under `[install].module_headers` in
`folder-structures/composition_root.toml` from the selected module's layer include roots
into `include/`, preserving their relative paths. Install the project umbrella.
A consumer includes only `<{project}/runtime.hpp>` with the installed `include/` directory.
Keep concrete handlers, adapters, domain types and implementation headers private.

## 3. Contract Consumption, Portability & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated contract headers, error codes, and vocabulary definitions exported from `../contracts/` (omitting any backend-only presentation contracts unconditionally; wire transport stays confined to `modules/shared/gateway/infrastructure`).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract bundles from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional bans:** `presentation -> {module}_domain` banned; `infrastructure -> {module}_presentation` banned; backend-only presentation contracts banned across all of `cpp-runtime/`; wire client serialization/transport confined strictly to `cpp-runtime/modules/shared/gateway/infrastructure`.
- **Portability gate:** Every CMake library tagged `portable = true` in `cpp-runtime/dependency-owners.toml` (all business `domain` and `application` targets by default) must be strictly pure C++23 (`-fno-rtti` friendly, `std::expected` error propagation, zero `<filesystem>`, `<thread>`, `<mutex>`, `<unistd.h>`, `<sys/socket.h>`, `<windows.h>`, or `<boost/...>` includes) and compile cleanly for both native hosts and Emscripten/`wasm32`.
- **Single dependency ownership:** Native third-party libraries (`Boost.Asio` with optional Linux `io_uring` backend, `simdjson`/`glaze`, `sqlite3`/`SQLiteCpp`) are pinned once at the root CMake build, registered in `cpp-runtime/dependency-owners.toml`, and wrapped strictly behind single-owner `modules/shared/{capability}/infrastructure` libraries.
- **Compiler & sanitizer baseline:** All targets compile with C++23, `-Wall -Wextra -Werror`, `clang-tidy`, and CTest runs under AddressSanitizer and UndefinedBehaviorSanitizer.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients] permitted`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-77`), `redaction:redaction_points` (`S-77`), `cross-workspace-owners:banned.android_manifests` (`S-77`), `cross-workspace-owners:banned.rust_workspaces` (`S-77`), `cross-workspace-owners:banned.single_client_path` (`S-77`).
