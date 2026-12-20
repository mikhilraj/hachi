# Blueprint: `c-sdk` (S-79)

> **Target ID:** `c-sdk`  
> **Root:** `c-sdk/`  
> **Languages:** `["c"]`  
> **Builds:** `["c_sdk"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-79` (extends `S-68`, `S-69`)

## 1. Purpose and Role

`c-sdk` is Hachi's generic standalone, performance-first C17/C23 embeddable client SDK target (`lib{project}_sdk` / `{c_prefix}_sdk`), distinct from the pure zero-I/O compute helper and C-ABI consumer `c-lib`. Built with CMake, Ninja, CTest, Clang-Tidy, ASan/UBSan, and `-Wall -Wextra -Werror -std=c17`, it delivers strict zero-exception 4-layer Hexagonal DDD parity (`api -> application -> domain <- infrastructure`, matching `rust-sdk`, `kotlin-sdk`, `swift-sdk`, `typescript-sdk`, and `cpp-sdk` under `S-68` and `S-79`) with opaque-handle C ABI (`{c_prefix}_sdk_t*`), caller-owned output buffers, explicit `{c_prefix}_status_t` status codes, and zero third-party types leaking across the public header boundary.

## 2. Package Layout (`c-sdk/`)

```text
c-sdk/
├── CMakeLists.txt                       # C17/C23 CMake + Ninja build, strict layer link graph, -Wall -Wextra -Werror
├── CMakePresets.json                    # Presets for dev, release, lint (clang-tidy), test, and audit (asan-ubsan)
├── .clang-format                        # 100-column C17/C23 formatting standard
├── .clang-tidy                          # Static analysis and C17/C23 safety checks
├── dependency-owners.toml               # Single-owner third-party C dependency registry (libcurl, yyjson, sqlite3)
├── api/
│   └── public-api.h                     # Committed public header surface baseline (drift-checked in CI)
├── include/
│   └── {project}/
│       ├── sdk.h                        # Public umbrella header exporting opaque handles, status codes & composition entry points
│       ├── sdk_factory.h                # SDK lifetime, configuration and factory declarations
│       └── kernel/                      # Public SDK kernel value types & status/error codes OUTSIDE modules/shared/*/domain (S-68, S-79)
├── src/
│   ├── composition/                     # Pure composition root (wires infrastructure adapter vtables into application/api)
│   └── generated/                       # Drift-checked contract projections (error_codes.h, wire_types.h, feature_flags.h)
├── modules/
│   ├── {module}/
│   │   ├── domain/                      # Pure entities, value objects, port vtables, error codes (zero third-party/OS/IO headers)
│   │   ├── application/                 # Use-cases, DTOs, application errors (zero third-party/OS/IO headers)
│   │   ├── infrastructure/              # Driven adapters implementing domain port vtables
│   │   └── api/                         # Public opaque-handle C facade (imports application, kernel, shared/common/api ONLY)
│   └── shared/
│       ├── common/api/                  # Public shared status/error/buffer envelopes ({c_prefix}_status_t, {c_prefix}_error_t)
│       ├── core/application/            # Shared application failure & coordinator contracts
│       ├── observability/{domain,application,infrastructure}/
│       ├── transport/{domain,infrastructure}/  # libcurl (multi-handle async/pooled HTTP/TLS) behind transport port vtable
│       ├── storage/{domain,infrastructure}/    # sqlite3 behind storage port vtable
│       └── contracts/infrastructure/           # yyjson zero-copy JSON wire codec & schema boundary adapter
└── tests/                               # Standalone CTest unit + conformance fixture tests with deterministic fake port vtables
```

Define configure and build presets for `lint` and `test`, and a matching CTest
preset for `test`. Run `cmake --preset test`, `cmake --build --preset test` and
`ctest --preset test --output-on-failure` from this package root.

For the example, stage the headers listed under `[install].module_headers` in
`folder-structures/composition_root.toml` from the selected module's layer include roots
into `include/`, preserving their relative paths. Install the project umbrella and kernel
alongside the public `{project}/sdk_factory.h` declarations.
A consumer includes only `<{project}/sdk.h>` with the installed `include/` directory.
Keep concrete handlers, adapters, domain types and implementation headers private.

## 3. Strict Boundaries, ABI Stability & Performance Discipline

- **Zero `api -> */domain` and `api -> */infrastructure` skips:** `c-sdk/include/{project}/kernel/` sits outside `modules/shared/*/domain` (matching `:sdk:kernel`, `{Project}SdkKernel`, `ts-sdk/src/kernel/`, and `cpp-sdk/include/{project}/kernel/` under `S-68` and `S-79`), so `api` never includes any `*/domain` or `*/infrastructure` header.
- **Zero third-party or OS/IO headers in `domain` and `application`:** CMake `target_link_libraries` enforces pure C17/C23 standard-value compilation in `domain` and `application` targets; `<curl/curl.h>`, `<yyjson.h>`, `<sqlite3.h>`, `<stdio.h>`, `<unistd.h>`, `<fcntl.h>`, `<sys/socket.h>`, `<winsock2.h>`, and `<pthread.h>` are forbidden there. Time, network transport, and persistence enter strictly through injected `clock_port`, `transport_port`, and `storage_port` vtable structs.
- **Public C ABI discipline (opaque handles + caller-owned buffers + explicit status codes):** Every public API entry point operates on opaque handles (`{c_prefix}_sdk_t*`), writes variable-length output into caller-owned buffers with explicit capacity/length out-parameters, returns `{c_prefix}_status_t` paired with stable registry error codes, and exposes `extern "C"` guards for C++ callers. `c-sdk/api/public-api.h` tracks the committed public surface and fails CI on unreviewed drift.
- **Performance-first driven adapters behind single owners:** `libcurl` (multi-handle pooled/async HTTP/TLS) for network transport, `yyjson` for zero-copy JSON serialization/deserialization, and `sqlite3` for local persistence live strictly inside `modules/shared/*/infrastructure` and are registered once each in `c-sdk/dependency-owners.toml`.
- **Workspace & artifact mode parity (`S-69`):** `c-sdk/` builds, runs Clang-Tidy, verifies `api/public-api.h` drift, and passes ASan/UBSan CTest unit + contract conformance fixture suites standalone in both monorepo `mode = "workspace"` and polyrepo `mode = "artifact"`.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients]`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-79`), `redaction:redaction_points` (`S-79`), `cross-workspace-owners:banned.android_manifests` (`S-79`), `cross-workspace-owners:banned.rust_workspaces` (`S-79`), `cross-workspace-owners:banned.single_client_path` (`S-79`).
