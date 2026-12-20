# Design Rules Compliance Test Prompts (`wasm-runtime`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `wasm/` against `.code-generation-config/stack/wasm-runtime/design-rules/`.

## Scan Roots

- `wasm/Cargo.toml`, `wasm/dependency-owners.toml`, `wasm/crates/**`, `wasm/cdylib/**`, `wasm/xtask/**`, `wasm/worker/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict 4-layer DDD, portable runtime edges only, zero ts-sdk imports | Run `hachi boundaries` and `cd wasm && cargo xtask check`. Verify wasm/Cargo.toml references only ../runtime/crates/*/{domain,application}, zero imports from ts-sdk/, and wasm-bindgen confined to shared/wasm/presentation and cdylib. |
| external-crates | wasm32-unknown-unknown clean crate closure | Inspect wasm/Cargo.toml and wasm/dependency-owners.toml; flag any OS, thread, or HTTP/WS client crate. |
| worker-isolation | Zero DOM lib and zero DOM globals in wasm/worker/ | Verify wasm/worker/tsconfig.worker.json omits "DOM" and grep wasm/worker/src/ for window, document, localStorage, sessionStorage, cookieStore. |
| host-bridge | Bounded async bridge, AbortSignal cancellation, and version handshake | Verify Worker init checks wasm_runtime_api_version() == EXPECTED_WASM_RUNTIME_API_VERSION and enforces max in-flight requests and transferable byte caps. |
| size-budgets | wasm-opt -Oz gzip size gate and git-ignored pkg/ | Run `cd wasm && cargo xtask build-wasm` and verify artefacts.toml [wasm_runtime] budgets pass and wasm/worker/pkg/ is git-ignored. |
| error-handling | SDK_API_MISMATCH and local storage/overload codes | Verify version mismatch reports SDK_API_MISMATCH and storage/backpressure map to STORAGE_QUOTA_EXCEEDED and HOST_BRIDGE_OVERLOADED. |
| testing-strategy | Deterministic VirtualClock and InMemoryStorage coverage | Run `cd wasm && cargo test --workspace && (cd worker && pnpm test)` standalone. |
| file-naming | L-148 module files across Rust and Worker TS | Run `hachi module-files` over wasm/. |
| comment-conventions | Dual-language comment conventions at 100 columns | Verify Rust and TypeScript files under wasm/ follow _rendering.toml. |
| domain-layer-rules | WASM domain purity | Check wasm/crates/*/domain/Cargo.toml for zero wasm-bindgen/web-sys/outer-layer deps. |
| domain-models | Pure transition snapshots | Check wasm/crates/*/domain/src/models/ for JS-free pure domain models. |
| domain-ports | Domain-owned StoragePort and TimerPort | Check wasm/crates/shared/{storage,timers}/domain/ defines pure ports. |
| application-layer-rules | WASM application boundaries | Check wasm/crates/*/application/Cargo.toml imports strictly domain and shared-api-application. |
| application-orchestration | Stateless use-case coordination | Check application/orchestration/ coordinates ports without direct host globals. |
| infrastructure-layer-rules | WASM infrastructure boundaries | Check wasm/crates/*/infrastructure/Cargo.toml imports zero presentation crates. |
| infrastructure-host-storage | Isolated OPFS/IndexedDB storage adapter | Check host-storage maps quota errors to STORAGE_QUOTA_EXCEEDED. |
| infrastructure-host-timers | Isolated Worker timer adapter | Check host-timers uses Worker timers and has VirtualClock parity. |
| presentation-layer-rules | WASM presentation imports application only | Check wasm/crates/*/presentation/Cargo.toml imports zero *-domain or *-infrastructure crates. |
| presentation-wasm-bridge | Sole wasm-bindgen export boundary | Verify wasm_runtime_api_version() lives in wasm/crates/shared/wasm/presentation/. |
| presentation-worker-rpc | Worker handler and main-thread RPC client | Verify presentation/worker/ and presentation/client/ enforce transferable byte limits and cancellation. |
