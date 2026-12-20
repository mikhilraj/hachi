# Blueprint: `cpp-sdk` (S-76)

> **Target ID:** `cpp-sdk`  
> **Root:** `cpp-sdk/`  
> **Languages:** `["cpp"]`  
> **Builds:** `["cpp_sdk"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-76` (extends `S-68`, `S-69`, `S-71`)

## 1. Purpose and Role

`cpp-sdk` is Hachi's generic standalone, performance-first C++23 embeddable client SDK target (`lib{project}_sdk` / `{project}::sdk`). Built with CMake, Ninja, CTest, Clang-Tidy, ASan/UBSan, and `-Wall -Wextra -Werror`, it delivers strict zero-exception 4-layer Hexagonal DDD parity (`api -> application -> domain <- infrastructure`, matching `kotlin-sdk`, `swift-sdk`, and `typescript-sdk` under `S-68` and `S-71`) with modern C++23 `std::expected<T, SdkError>` return envelopes, RAII opaque-pImpl handles, and zero uncaught exceptions across the public ABI boundary.

## 2. Package Layout (`cpp-sdk/`)

```text
cpp-sdk/
├── CMakeLists.txt                       # C++23 CMake + Ninja build, strict layer link graph, -Wall -Wextra -Werror
├── CMakePresets.json                    # lint, test, dev, release, asan-ubsan and clang-tidy
├── .clang-format                        # 100-column C++23 formatting standard
├── .clang-tidy                          # Static analysis and C++23 modernization checks
├── dependency-owners.toml               # Single-owner third-party C++ dependency registry
├── api/
│   └── public-api.hpp                   # Committed public surface baseline (drift-checked in CI)
├── include/
│   └── {project}/
│       ├── sdk.hpp                      # Public umbrella header exporting public API + composition factory only
│       └── kernel/                      # Public SDK kernel value types & error codes OUTSIDE shared/*/domain (S-68, S-76)
├── src/
│   ├── composition/                     # Pure composition root (wires infrastructure adapters into application/api)
│   └── generated/                       # Drift-checked contract projections (error_codes.hpp, wire_types.hpp, feature_flags.hpp)
├── modules/
│   ├── {module}/
│   │   ├── domain/                      # Pure entities, value objects, ports, errors (zero third-party/IO/OS headers)
│   │   ├── application/                 # Use-cases, DTOs, application errors (zero third-party/IO/OS headers)
│   │   ├── infrastructure/              # Driven adapters implementing domain ports
│   │   └── api/                         # Public module facade (imports application, kernel, shared/common/api ONLY)
│   └── shared/
│       ├── common/api/                  # Public shared error/result envelopes (SdkError, Expected aliases)
│       ├── core/application/            # CoreFailure & shared application coordinator contracts
│       ├── observability/{domain,application,infrastructure}/
│       ├── transport/{domain,infrastructure}/  # Boost.Asio / Boost.Beast (or libcurl multi) behind TransportPort
│       ├── storage/{domain,infrastructure}/    # SQLiteCpp / sqlite3 behind StoragePort
│       └── contracts/infrastructure/           # simdjson / glaze wire codec & schema boundary adapter
└── tests/                               # Standalone CTest unit + conformance fixture tests with deterministic fakes
```

The shared workspace commands and standalone CI use named presets in this package.
Define both configure and build presets for `lint` and `test`, and a CTest preset
named `test` with the same configure preset. The lint build runs Clang-Tidy.
The test configuration can inherit `dev` with tests enabled. Ensure that
`cmake --preset test`, `cmake --build --preset test` and
`ctest --preset test --output-on-failure` run in sequence from the package root.

For the example, stage the headers listed under `[install].module_headers` in
`folder-structures/composition_root.toml` from the selected module's layer include roots
into `include/`, preserving their relative paths. Install the project umbrella and kernel.
A consumer includes only `<{project}/sdk.hpp>` with the installed `include/` directory.
Keep concrete handlers, adapters, domain types and implementation headers private.

## 3. Strict Boundaries, ABI Stability & Performance Discipline

- **Zero `api -> */domain` and `api -> */infrastructure` skips:** `cpp-sdk/include/{project}/kernel/` sits outside `modules/shared/*/domain` (matching `:sdk:kernel`, `{Project}SdkKernel`, and `ts-sdk/src/kernel/` under `S-68` and `S-71`), so `api` never includes any `*/domain` or `*/infrastructure` header.
- **Zero third-party or OS/IO headers in `domain` and `application`:** CMake `target_link_libraries` enforces pure C++23 standard library compilation in `domain` and `application` targets; `<boost/*>`, `<curl/*>`, `<sqlite3.h>`, `<simdjson.h>`, `<glaze/*>`, `<fstream>`, `<filesystem>`, and `<sys/socket.h>` are forbidden there. Time, network transport, and persistence enter strictly through injected `ClockPort`, `TransportPort`, and `StoragePort` interfaces.
- **Public ABI discipline (`std::expected` + RAII pImpl):** Every public API method returns `std::expected<T, SdkError>` (or `noexcept` value) and wraps internal state in RAII opaque-pImpl handles. Zero uncaught C++ exceptions may cross the public ABI boundary; `cpp-sdk/api/public-api.hpp` tracks the committed public surface and fails CI on unreviewed drift.
- **Performance-first driven adapters behind single owners:** `Boost.Asio` / `Boost.Beast` (or `libcurl` multi) for async HTTP/WS transport, `simdjson` / `glaze` for zero-copy JSON serialization, and `SQLiteCpp` / `sqlite3` for local storage live strictly inside `modules/shared/*/infrastructure` and are registered once each in `cpp-sdk/dependency-owners.toml`.
- **Workspace & artifact mode parity (`S-69`):** `cpp-sdk/` builds, runs Clang-Tidy, verifies `api/public-api.hpp` drift, and passes ASan/UBSan CTest unit + contract conformance fixture suites standalone in both monorepo `mode = "workspace"` and polyrepo `mode = "artifact"`.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients]`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-76`), `redaction:redaction_points` (`S-76`), `cross-workspace-owners:banned.android_manifests` (`S-76`), `cross-workspace-owners:banned.rust_workspaces` (`S-76`), `cross-workspace-owners:banned.single_client_path` (`S-76`).
