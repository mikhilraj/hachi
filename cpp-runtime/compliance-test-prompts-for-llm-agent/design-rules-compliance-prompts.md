# Design Rules Compliance Test Prompts (`cpp-runtime`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `cpp-runtime/` against `.code-generation-config/stack/cpp-runtime/design-rules/`.

## Scan Roots

- `cpp-runtime/CMakeLists.txt`, `cpp-runtime/CMakePresets.json`, `cpp-runtime/dependency-owners.toml`, `cpp-runtime/.clang-tidy`, `cpp-runtime/.clang-format`, `cpp-runtime/cmake/**`, `cpp-runtime/include/**`, `cpp-runtime/src/**`, `cpp-runtime/modules/**`, `cpp-runtime/tests/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict 4-layer DDD CMake targets, #include firewall, and gateway-only wire transport | Run `hachi boundaries` and `cmake --build --preset native-debug --target check-boundaries`. Verify zero presentation -> `{module}_domain` edges, zero infrastructure -> `{module}_presentation` edges, zero backend-only presentation contract imports, and wire-contract transport confined strictly to `cpp-runtime/modules/shared/gateway/infrastructure`. |
| external-dependencies | Single dependency owner and pure C++23 domain/application | Inspect `cpp-runtime/CMakeLists.txt` and `cpp-runtime/dependency-owners.toml`; confirm Boost.Asio (with optional Linux `io_uring`), simdjson/glaze, and sqlite3/SQLiteCpp are pinned once and linked strictly by single-owner `modules/shared/*/infrastructure` targets, and that `domain`/`application` link zero external libraries. |
| cpp-runtime-portability | Portable pure C++23 domain/application targets compile for native and Emscripten wasm32 | Run `cmake --preset wasm32-emscripten && cmake --build --preset wasm32-emscripten --target check-portability`. Verify `-fno-rtti` compatibility, `-Wall -Wextra -Werror`, and zero POSIX, Win32, socket, `<filesystem>`, `<thread>`, `<mutex>`, ambient wall-clock, or `<boost/...>` includes in portable domain/application targets. |
| separation-of-concerns | Pure umbrella header and logic-free composition root wiring | Inspect `cpp-runtime/include/{project}/runtime.hpp`, `cpp-runtime/src/wiring/`, and `cpp-runtime/src/main.cpp` for business rules or non-re-export definitions. |
| error-handling | Typed `enum class` + `std::expected` errors mapped to registry ErrorCode | Scan `cpp-runtime/modules/` for unhandled exceptions crossing layer boundaries, unchecked `std::expected::value()`, `std::terminate`/`std::abort` in production paths, or unmapped domain errors. |
| testing-strategy | Deterministic CTest suites, ASan/UBSan, Clang-Tidy, and standalone conformance | Run `ctest --preset native-debug` with ASan/UBSan enabled and `check-tidy` with zero sibling checkouts; verify deterministic fakes/virtual clocks in core tests and contract conformance receipts when `mode = "artifact"`. |
| file-naming | Deterministic snake_case `.hpp`/`.cpp` pairing and pure umbrella headers | Inspect `cpp-runtime/include/**` and `cpp-runtime/modules/**` to verify snake_case `.hpp`/`.cpp` naming matching primary exported types and logic-free umbrella headers. |
| constants-placement | Single `inline constexpr` home for runtime constants | Check `cpp-runtime/modules/` for duplicate error-code, route-path, buffer-cap, or timeout constants outside owning layer `constants/` headers or generated contract constants. |
| comment-conventions | Structured C++23 Doxygen comments at 100-column limit | Verify hand-written `.hpp` and `.cpp` files under `cpp-runtime/` use Doxygen `/** ... */` with ` * ` line prefix, 100-column wrap, plain labelled `Parameters:`, `Returns:`, `Errors:` sections, and stakeholder lines. |
| domain-layer-rules | Domain layer purity and portability | Check `cpp-runtime/modules/*/domain/CMakeLists.txt` and headers for any outer-layer, OS, or third-party dependency. |
| domain-models | Pure C++23 value objects and deterministic state machines | Check `domain/include/**/models/` for pure `-fno-rtti` transitions with zero I/O or ambient clock reads. |
| domain-interfaces | Domain-owned pure abstract or concept ports | Check `domain/include/**/interfaces/` for clean pure C++23 ports free of Boost, SQLite, or OS adapter types. |
| domain-errors | Aggregate-scoped domain error enums | Check `domain/include/**/errors/` for `enum class` errors returned via `std::expected` with deterministic registry `ErrorCode` mapping. |
| application-layer-rules | Application layer boundaries and portability | Check `cpp-runtime/modules/*/application/CMakeLists.txt` links strictly to `{module}_domain` and portable shared contracts with zero infrastructure or presentation edges. |
| application-orchestration | Stateless use-case orchestration | Check `application/include/**/orchestration/` delegates persistence, clocks, and transport exclusively through injected domain ports. |
| application-errors | ApplicationError isolation | Check `application/include/**/errors/` wraps domain/port failures cleanly via `std::expected` so presentation never includes domain headers. |
| infrastructure-layer-rules | Infrastructure layer boundaries | Check `cpp-runtime/modules/*/infrastructure/CMakeLists.txt` links zero presentation targets and catches third-party exceptions at adapter boundaries. |
| infrastructure-adapters | Driven native adapters behind shared owners | Check `infrastructure/src/adapters/` wraps Boost.Asio/`io_uring`, simdjson/glaze, and sqlite3/SQLiteCpp strictly behind single-owner shared capability libraries. |
| infrastructure-gateway | Sole wire-contract transport and codec owner | Confirm only `cpp-runtime/modules/shared/gateway/infrastructure` links wire transport and JSON codec libraries in `cpp-runtime/`. |
| presentation-layer-rules | Presentation links application only | Check `cpp-runtime/modules/*/presentation/CMakeLists.txt` and headers reference zero `{module}_domain` or `{module}_infrastructure` targets. |
| presentation-exports | Thin embeddable C++/C-ABI and daemon RPC facades | Check `presentation/include/**/exports/` delegates all work strictly to `{module}_application` use-cases. |
| presentation-errors | Stable presentation error views and status translations | Check `presentation/include/**/errors/` preserves registry `ErrorCode` fidelity without leaking internal adapter or exception strings. |
