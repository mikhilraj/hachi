# Design Rules Compliance Test Prompts (`c-runtime`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `c-runtime/` against `.code-generation-config/stack/c-runtime/design-rules/`.

## Scan Roots

- `c-runtime/CMakeLists.txt`, `c-runtime/CMakePresets.json`, `c-runtime/dependency-owners.toml`, `c-runtime/.clang-tidy`, `c-runtime/.clang-format`, `c-runtime/cmake/**`, `c-runtime/include/**`, `c-runtime/src/**`, `c-runtime/modules/**`, `c-runtime/tests/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict 4-layer DDD CMake targets, #include firewall, and gateway-only wire transport | Run `hachi boundaries` and `cmake --build --preset native-debug --target check-boundaries`. Verify zero presentation -> `{module}_domain` edges, zero infrastructure -> `{module}_presentation` edges, zero backend-only presentation contract imports, and wire-contract transport confined strictly to `c-runtime/modules/shared/gateway/infrastructure`. |
| external-dependencies | Single dependency owner and pure freestanding C17/C23 domain/application | Inspect `c-runtime/CMakeLists.txt` and `c-runtime/dependency-owners.toml`; confirm `libuv`, `yyjson`, and `sqlite3` are pinned once and linked strictly by single-owner `modules/shared/*/infrastructure` targets, and that `domain`/`application` link zero external libraries. |
| c-runtime-portability | Freestanding / portable pure-C17/C23 domain/application targets compile for native, embedded, and wasm32 | Run `cmake --preset wasm32 && cmake --build --preset wasm32 --target check-portability`. Verify `-std=c17 -Wall -Wextra -Werror`, zero POSIX/Win32/socket/filesystem/thread/wall-clock/`<uv.h>` includes, zero global mutable state, and zero direct `malloc`/`calloc`/`realloc`/`free` calls in portable `domain`/`application` targets. |
| separation-of-concerns | Pure umbrella header and logic-free composition root wiring | Inspect `c-runtime/include/{project}/runtime.h`, `c-runtime/src/wiring/`, and `c-runtime/src/main.c` for business rules or non-re-export definitions. |
| error-handling | Typed C status enums mapped deterministically to registry ErrorCode | Scan `c-runtime/modules/` for ignored status return values, `setjmp`/`longjmp`, `abort()`/`exit()` in production paths, unmapped domain errors, or leaked `libuv`/`yyjson`/`sqlite3` error strings. |
| testing-strategy | Deterministic CTest suites, ASan/UBSan, Clang-Tidy, and standalone conformance | Run `ctest --preset native-debug` with ASan/UBSan enabled and `check-tidy` with zero sibling checkouts; verify deterministic vtable fakes, caller-supplied scratch arenas, virtual clocks in core tests, and contract conformance receipts when `mode = "artifact"`. |
| file-naming | Deterministic snake_case `.h`/`.c` pairing, include guards, and pure umbrella headers | Inspect `c-runtime/include/**` and `c-runtime/modules/**` to verify snake_case `.h`/`.c` naming matching primary exported types, `#ifndef`/`#define`/`#endif` include guards, and logic-free umbrella headers. |
| constants-placement | Single compile-time home for runtime constants | Check `c-runtime/modules/` for duplicate status-code, route-path, buffer-capacity, or timeout constants outside owning layer `constants/` headers or generated contract constants. |
| comment-conventions | Structured C17/C23 Doxygen comments at 100-column limit | Verify hand-written `.h` and `.c` files under `c-runtime/` use Doxygen `/** ... */` with ` * ` line prefix, 100-column wrap, `@brief`/`@param`/`@return`/`@retval`/`@note`/`@since` tags, and the eight stakeholder lines. |
| domain-layer-rules | Domain layer purity and freestanding portability | Check `c-runtime/modules/*/domain/CMakeLists.txt` and headers for any outer-layer, OS, `libuv`, `malloc`/`free`, global mutable state, or third-party dependency. |
| domain-models | Pure freestanding C17/C23 value structs and deterministic state machines | Check `domain/include/**/models/` for pure caller-supplied span transitions with zero I/O, zero `malloc`/`free`, zero global mutable state, and zero ambient clock reads. |
| domain-interfaces | Domain-owned pure C vtable ports | Check `domain/include/**/interfaces/` for clean pure freestanding C vtable structs free of `libuv`, `yyjson`, `sqlite3`, or OS adapter types. |
| domain-errors | Aggregate-scoped domain status enums | Check `domain/include/**/errors/` for typed status enums returned by value with deterministic registry `ErrorCode` mapping. |
| application-layer-rules | Application layer boundaries and freestanding portability | Check `c-runtime/modules/*/application/CMakeLists.txt` links strictly to `{module}_domain` and portable shared contracts with zero infrastructure or presentation edges. |
| application-orchestration | Stateless freestanding use-case orchestration | Check `application/include/**/orchestration/` delegates persistence, clocks, and transport exclusively through injected domain vtable ports and caller-supplied arenas. |
| application-errors | Application status isolation | Check `application/include/**/errors/` wraps domain/port failures cleanly via application status enums so presentation never includes domain headers. |
| infrastructure-layer-rules | Infrastructure layer boundaries | Check `c-runtime/modules/*/infrastructure/CMakeLists.txt` links zero presentation targets and translates third-party library errors at adapter boundaries. |
| infrastructure-adapters | Driven native adapters behind shared owners | Check `infrastructure/src/adapters/` wraps `libuv`, `yyjson`, and `sqlite3` strictly behind single-owner shared capability libraries. |
| infrastructure-gateway | Sole wire-contract transport and codec owner | Confirm only `c-runtime/modules/shared/gateway/infrastructure` links wire transport (`libuv`) and JSON codec (`yyjson`) libraries in `c-runtime/`. |
| presentation-layer-rules | Presentation links application only | Check `c-runtime/modules/*/presentation/CMakeLists.txt` and headers reference zero `{module}_domain` or `{module}_infrastructure` targets. |
| presentation-exports | Thin embeddable C library and daemon RPC facades | Check `presentation/include/**/exports/` delegates all work strictly to `{module}_application` use-cases. |
| presentation-errors | Stable presentation status codes and error views | Check `presentation/include/**/errors/` preserves registry `ErrorCode` fidelity without leaking internal adapter or native library error strings. |
