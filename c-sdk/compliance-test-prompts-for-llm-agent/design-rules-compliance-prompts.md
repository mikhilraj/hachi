# Design Rules Compliance Test Prompts (`c-sdk`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `c-sdk/` against `.code-generation-config/stack/c-sdk/design-rules/`.

## Scan Roots

- `c-sdk/CMakeLists.txt`, `c-sdk/CMakePresets.json`, `c-sdk/.clang-format`, `c-sdk/.clang-tidy`, `c-sdk/dependency-owners.toml`, `c-sdk/api/public-api.h`, `c-sdk/include/**`, `c-sdk/src/**`, `c-sdk/modules/**`, `c-sdk/tests/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict S-68/S-79 4-layer DDD in c-sdk/ with zero api -> domain skips | Run `hachi boundaries` and inspect CMake `target_link_libraries` graphs. Flag any `api -> */domain`, `api -> */infrastructure`, `infrastructure -> api`, or `#include` escaping `c-sdk/`. |
| abi-stability | Opaque handles, caller-owned output buffers, and explicit status codes across public C ABI | Inspect `c-sdk/include/{project}/sdk.h` and `c-sdk/modules/*/api/**`; verify opaque `{c_prefix}_sdk_t*` handles, caller-owned output buffers with capacity/length checks, `{c_prefix}_status_t` returns, `extern "C"` guards, and zero leaked third-party headers. |
| external-dependencies | Zero third-party or OS/IO headers in domain/application and single-owner wrapping | Inspect `c-sdk/CMakeLists.txt` and `c-sdk/dependency-owners.toml`; flag any `libcurl`, `yyjson`, `sqlite3`, `<stdio.h>`, `<unistd.h>`, `<fcntl.h>`, `<sys/socket.h>`, `<winsock2.h>`, or `<pthread.h>` includes in `domain/` or `application/`. |
| public-api-baseline | Committed api/public-api.h drift check | Diff `c-sdk/api/public-api.h` against the exported public header surface of `c-sdk/include/{project}/sdk.h` and fail on unreviewed ABI drift. |
| separation-of-concerns | Logic-free composition root and headless embeddable C SDK distinct from c-lib | Inspect `c-sdk/src/composition/` for business logic and verify zero UI toolkit, server framework, or global mutable singleton coupling in `c-sdk/`. |
| error-handling | Explicit {c_prefix}_status_t returns carrying stable registry error codes | Verify all fallible public SDK functions return `{c_prefix}_status_t` and populate caller-owned `{c_prefix}_error_t` with stable registry error codes without leaking raw `libcurl`, `yyjson`, or `sqlite3` error codes. |
| testing-strategy | Standalone CTest under ASan/UBSan, Clang-Tidy, and -Wall -Wextra -Werror -std=c17 | Configure and run CMake + Ninja + CTest presets with ASan/UBSan, Clang-Tidy, and `-Wall -Wextra -Werror -std=c17` standalone without sibling checkouts or live network calls. |
| file-naming | Deterministic snake_case .h/.c naming, include guards, and umbrella header | Run `hachi module-files` over `c-sdk/` and confirm deterministic `snake_case` `.h`/`.c` filenames, include guards, `{c_prefix}_*` prefixes, and sole public entry `c-sdk/include/{project}/sdk.h`. |
| comment-conventions | Doxygen /** */ with * prefix, 100-col limit, Doxygen tags, and stakeholder lines | Verify hand-written `.h`/`.c` files follow `c-sdk/comment-structures/` with Doxygen `/** */`, ` * ` prefix, `<= 100` columns, `@brief`/`@param`/`@return`/`@retval`/`@since`, and stakeholder lines. |
| domain-layer-rules | SDK domain purity | Check `c-sdk/modules/*/domain/` for zero outer-layer, OS/IO, or third-party includes. |
| domain-models | Pure C17/C23 domain models | Check `domain/models/` for pure C value structs and entities with caller-owned storage and pure inline invariants. |
| domain-interfaces | Domain-owned port vtable structs | Check `domain/interfaces/` for pure C port vtable structs (`transport_port`, `storage_port`, `clock_port`) implemented by infrastructure. |
| domain-errors | Typed C domain error enums and structs | Check `domain/errors/` for strongly typed error enums and structs carrying stable registry error code strings. |
| application-layer-rules | SDK application boundaries | Check `application/` links strictly `domain`, `kernel`, and `shared/core/application` with zero external libraries or OS/IO headers. |
| application-orchestration | Use-case orchestration returning {c_prefix}_status_t over injected port vtables | Check `application/orchestration/` injects `clock_port`, `storage_port`, and `transport_port` vtables and returns explicit `{c_prefix}_status_t` values. |
| application-errors | Application error isolation | Check `application/errors/` wraps domain errors and shared application failures without leaking domain types to `api/`. |
| infrastructure-layer-rules | SDK infrastructure boundaries | Check `infrastructure/` has zero `api/` includes or link edges and translates adapter faults into domain errors. |
| infrastructure-transport | libcurl multi and yyjson confined to shared infrastructure | Confirm `libcurl` headers appear only under `c-sdk/modules/shared/transport/infrastructure/`, `yyjson` appears only under `c-sdk/modules/shared/contracts/infrastructure/`, and both are registered in `c-sdk/dependency-owners.toml`. |
| infrastructure-storage | sqlite3 confined to shared/storage/infrastructure | Confirm `sqlite3` headers and prepared-statement cleanup appear only under `c-sdk/modules/shared/storage/infrastructure/` and are registered in `c-sdk/dependency-owners.toml`. |
| api-layer-rules | SDK api imports application, kernel, and shared/common/api only | Verify zero `api -> */domain` or `api -> */infrastructure` includes or CMake links across `c-sdk/modules/*/api/`. |
| api-surfaces | Stable public opaque-handle C facades | Verify every public facade function in `api/surfaces/` delegates to application use-cases, uses caller-owned output buffers, and is tracked in `c-sdk/api/public-api.h`. |
| api-errors | Public {c_prefix}_status_t and {c_prefix}_error_t surface | Verify `api/errors/` preserves stable registry error codes without leaking transport, JSON codec, or storage internals. |
