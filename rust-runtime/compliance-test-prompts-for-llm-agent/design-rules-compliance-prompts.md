# Design Rules Compliance Test Prompts (`rust-runtime`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `runtime/` against `.code-generation-config/stack/rust-runtime/design-rules/`.

## Scan Roots

- `runtime/Cargo.toml`, `runtime/dependency-owners.toml`, `runtime/src/**`, `runtime/crates/**`, `runtime/xtask/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict 4-layer DDD edges and gateway-only wire crate imports | Run `hachi boundaries` and `cd runtime && cargo xtask check`. Verify zero presentation -> *-domain edges, zero infrastructure -> *-presentation edges, zero shared-api-presentation imports, and shared-api-infrastructure confined to runtime/crates/shared/gateway/infrastructure. |
| external-crates | Single dependency owner and pure domain/application | Inspect runtime/Cargo.toml and runtime/dependency-owners.toml; flag any external crate outside thiserror in domain/application or any unwrapped crate. |
| runtime-portability | Portable domain/application crates compile for wasm32-unknown-unknown | Run `cd runtime && cargo xtask check-portability` and confirm zero std::fs, std::net, std::thread, or wall-clock calls in portable domain/application crates. |
| separation-of-concerns | Pure L-148 lib.rs and logic-free wiring/ | Inspect runtime/src/lib.rs, runtime/src/wiring/, and runtime/src/main.rs for business rules or non-re-export code. |
| error-handling | Aggregate thiserror enums mapped to ErrorCode | Scan runtime/crates/ for anyhow, panic!, unwrap(), or unmapped domain errors. |
| testing-strategy | Deterministic fakes and standalone conformance tests | Run `cd runtime && cargo test --workspace` with no sibling checkouts and verify conformance fixture receipts when mode = "artifact". |
| file-naming | L-148 module files and snake_case naming | Run `hachi module-files` over runtime/ and verify every mod.rs and lib.rs obeys L-148. |
| constants-placement | Single home for runtime constants | Check for duplicate ERR_*, PATH_*, or timeout constants across runtime/crates/. |
| comment-conventions | Structured Rust comments at 100-col limit | Verify hand-written runtime Rust files follow _rendering.toml [languages.rust]. |
| domain-layer-rules | Domain layer purity | Check runtime/crates/*/domain/Cargo.toml for any outer-layer or external runtime dependency. |
| domain-models | Pure value objects and deterministic state machines | Check domain/src/models/ for pure transitions with no I/O. |
| domain-interfaces | Domain-owned port traits | Check domain/src/interfaces/ for clean trait ports free of adapter types. |
| domain-errors | Aggregate-scoped domain error enums | Check domain/src/errors/ for thiserror enums with ErrorCode mapping. |
| application-layer-rules | Application layer boundaries | Check runtime/crates/*/application/Cargo.toml imports only domain and shared-api-application. |
| application-orchestration | Stateless use-case orchestration | Check application/src/orchestration/ delegates persistence and I/O exclusively through domain ports. |
| application-errors | ApplicationError isolation | Check application/src/errors/ wraps domain errors cleanly for presentation. |
| infrastructure-layer-rules | Infrastructure layer boundaries | Check runtime/crates/*/infrastructure/Cargo.toml imports zero presentation crates. |
| infrastructure-adapters | Driven adapters behind shared owners | Check infrastructure/src/adapters/ wraps external crates strictly in shared capability crates. |
| infrastructure-gateway | Sole shared-api-infrastructure importer | Confirm only runtime/crates/shared/gateway/infrastructure imports shared-api-infrastructure. |
| presentation-layer-rules | Presentation imports application only | Check runtime/crates/*/presentation/Cargo.toml imports zero *-domain or *-infrastructure crates. |
| presentation-exports | Thin driving facades | Check presentation/src/exports/ delegates all work to application use-cases. |
| presentation-errors | Stable presentation error views | Check presentation/src/errors/ preserves registry ErrorCode without leaking internals. |
