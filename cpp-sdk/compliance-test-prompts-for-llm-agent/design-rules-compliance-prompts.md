# Design Rules Compliance Test Prompts (`cpp-sdk`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `cpp-sdk/` against `.code-generation-config/stack/cpp-sdk/design-rules/`.

## Scan Roots

- `cpp-sdk/CMakeLists.txt`, `cpp-sdk/CMakePresets.json`, `cpp-sdk/.clang-format`, `cpp-sdk/.clang-tidy`, `cpp-sdk/dependency-owners.toml`, `cpp-sdk/api/public-api.hpp`, `cpp-sdk/include/**`, `cpp-sdk/src/**`, `cpp-sdk/modules/**`, `cpp-sdk/tests/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict S-68/S-76 4-layer DDD in cpp-sdk/ with zero api -> domain skips | Run `hachi boundaries` and inspect CMake `target_link_libraries` graphs. Flag any `api -> */domain`, `api -> */infrastructure`, `infrastructure -> api`, or `#include` escaping `cpp-sdk/`. |
| abi-stability | RAII opaque-pImpl handles and zero uncaught exceptions across public ABI | Inspect `cpp-sdk/include/{project}/sdk.hpp` and `cpp-sdk/modules/*/api/**`; verify RAII pImpl handles, `std::expected<T, SdkError>` returns, zero uncaught exceptions, and zero leaked third-party headers. |
| external-dependencies | Zero third-party or OS/IO headers in domain/application and single-owner wrapping | Inspect `cpp-sdk/CMakeLists.txt` and `cpp-sdk/dependency-owners.toml`; flag any Boost, libcurl, simdjson, glaze, SQLite, `<fstream>`, `<filesystem>`, or socket includes in `domain/` or `application/`. |
| public-api-baseline | Committed api/public-api.hpp drift check | Diff `cpp-sdk/api/public-api.hpp` against the generated/exported public surface of `cpp-sdk/include/{project}/sdk.hpp` and fail on unreviewed drift. |
| separation-of-concerns | Logic-free composition root and headless embeddable SDK | Inspect `cpp-sdk/src/composition/` for business logic and verify zero UI toolkit, server framework, or global mutable singleton coupling in `cpp-sdk/`. |
| error-handling | Modern C++23 std::expected<T, SdkError> with stable ErrorCode | Verify all fallible public SDK methods return `std::expected<T, SdkError>` preserving stable registry `ErrorCode` values without throwing raw exceptions. |
| testing-strategy | Standalone CTest under ASan/UBSan, Clang-Tidy, and -Wall -Wextra -Werror | Configure and run CMake + Ninja + CTest presets with ASan/UBSan, Clang-Tidy, and `-Wall -Wextra -Werror` standalone without sibling checkouts or live network calls. |
| file-naming | Deterministic snake_case .hpp/.cpp naming and umbrella header | Run `hachi module-files` over `cpp-sdk/` and confirm deterministic snake_case headers/sources, `#pragma once`, and sole public entry `cpp-sdk/include/{project}/sdk.hpp`. |
| comment-conventions | Doxygen /** */ with * prefix, 100-col limit, plain labelled sections, and stakeholders | Verify hand-written `.hpp`/`.cpp` files follow `cpp-sdk/comment-structures/` with Doxygen `/** */`, ` * ` prefix, `<= 100` columns, `Parameters:`/`Returns:`/`Errors:`, and stakeholder lines. |
| domain-layer-rules | SDK domain purity | Check `cpp-sdk/modules/*/domain/` for zero outer-layer, OS/IO, or third-party includes. |
| domain-models | Immutable C++23 domain models | Check `domain/models/` for pure value objects and entities with `noexcept`/`constexpr` invariants. |
| domain-interfaces | Domain-owned port interfaces | Check `domain/interfaces/` for pure-virtual `TransportPort`, `StoragePort`, and `ClockPort` interfaces. |
| domain-errors | Typed domain error enums and structs | Check `domain/errors/` for strongly typed error types carrying stable registry `ErrorCode` values. |
| application-layer-rules | SDK application boundaries | Check `application/` links strictly `domain`, `kernel`, and `shared/core/application` with zero external libraries. |
| application-orchestration | Use-case orchestration returning std::expected over injected ports | Check `application/orchestration/` injects `ClockPort`, `StoragePort`, and `TransportPort` and returns `std::expected`. |
| application-errors | Application error isolation | Check `application/errors/` wraps domain errors and `CoreFailure` without leaking domain types to `api/`. |
| infrastructure-layer-rules | SDK infrastructure boundaries | Check `infrastructure/` has zero `api/` includes or link edges and translates adapter faults into domain errors. |
| infrastructure-transport | Boost.Asio/Boost.Beast (or libcurl multi) and simdjson/glaze confined to shared infrastructure | Confirm Boost.Asio/Boost.Beast, libcurl, simdjson, and glaze appear only under `cpp-sdk/modules/shared/{transport,contracts}/infrastructure/` and are registered in `cpp-sdk/dependency-owners.toml`. |
| infrastructure-storage | SQLiteCpp / sqlite3 confined to shared/storage/infrastructure | Confirm SQLiteCpp/sqlite3 headers and RAII statement wrappers appear only under `cpp-sdk/modules/shared/storage/infrastructure/` and are registered in `cpp-sdk/dependency-owners.toml`. |
| api-layer-rules | SDK api imports application, kernel, and shared/common/api only | Verify zero `api -> */domain` or `api -> */infrastructure` includes or CMake links across `cpp-sdk/modules/*/api/`. |
| api-surfaces | Stable public RAII pImpl facades | Verify every public facade method in `api/surfaces/` delegates to application use-cases and is tracked in `cpp-sdk/api/public-api.hpp`. |
| api-errors | Public SdkError surface | Verify `api/errors/` preserves registry `ErrorCode` via `std::expected<T, SdkError>` without leaking transport or storage internals. |
