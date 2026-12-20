# Design Rules Compliance Test Prompts (`typescript-sdk`)

For a cached stack, resolve `.code-generation-config/stack/` to the directory printed by `hachi fetch --print-root`.

Scan `ts-sdk/` against `.code-generation-config/stack/typescript-sdk/design-rules/`.

## Scan Roots

- `ts-sdk/package.json`, `ts-sdk/tsconfig.json`, `ts-sdk/dependency-owners.toml`, `ts-sdk/src/**`, `ts-sdk/api/public-api.d.ts`, `ts-sdk/tooling/**`

| Rule ID | Description | Compliance Scan Prompt |
|---------|-------------|------------------------|
| layer-dependencies | Strict S-68 4-layer DDD in ts-sdk/ with zero api -> domain skips | Run `hachi boundaries` and `cd ts-sdk && node tooling/check_boundaries.mjs`. Flag any api -> */domain, api -> */infrastructure, infrastructure -> api, or source import escaping ts-sdk/. |
| external-dependencies | Zero external runtime deps in domain/application and standard fetch only | Inspect ts-sdk/package.json and ts-sdk/dependency-owners.toml; flag third-party HTTP/gRPC/UI libraries or external imports in domain/application. |
| ambient-globals | Zero ambient globals in domain/application | Run `cd ts-sdk && pnpm run lint` and verify window, document, process, fetch, WebSocket, setTimeout, and Date.now are rejected in domain/application. |
| public-api-baseline | Committed api/public-api.d.ts drift check | Run `cd ts-sdk && pnpm run api:check` and confirm ts-sdk/api/public-api.d.ts matches ts-sdk/src/index.ts. |
| separation-of-concerns | Logic-free composition root and headless SDK | Inspect ts-sdk/src/composition/ for business logic and verify zero React/DOM coupling. |
| error-handling | Typed discriminated SDK errors with ErrorCode | Verify all public errors carry stable ErrorCode values and never throw raw untyped strings. |
| testing-strategy | Standalone tests with deterministic fakes and conformance vectors | Run `cd ts-sdk && pnpm test` with no sibling checkouts. |
| file-naming | Barrel-only index.ts (L-148) and named exports | Run `hachi module-files` over ts-sdk/ and flag non-export logic in any index.ts or default exports. |
| comment-conventions | TSDoc without block tags at 100-col limit | Verify hand-written .ts files follow _rendering.toml [languages.typescript]. |
| domain-layer-rules | SDK domain purity | Check ts-sdk/src/modules/*/domain for zero outer-layer imports. |
| domain-models | Immutable domain types | Check domain/models/ for pure value objects and entities. |
| domain-interfaces | Domain-owned port interfaces | Check domain/interfaces/ for clean injected port definitions. |
| domain-errors | Discriminated domain error unions | Check domain/errors/ for typed error unions carrying ErrorCode. |
| application-layer-rules | SDK application boundaries | Check application/ imports strictly domain, kernel, and shared/core/application. |
| application-orchestration | Use-case orchestration over injected ports | Check application/orchestration/ injects ClockPort, StoragePort, and TransportPort. |
| application-errors | Application error isolation | Check application/errors/ maps domain errors without leaking domain types to api. |
| infrastructure-layer-rules | SDK infrastructure boundaries | Check infrastructure/ imports zero api modules. |
| infrastructure-transport | Standard fetch/WebSocket confined to shared/transport/infrastructure | Confirm fetch and WebSocket appear only under ts-sdk/src/shared/transport/infrastructure/. |
| infrastructure-wasm-bridge | Optional artefact-only wasm-runtime consumption | Verify wasm-bridge imports only the built wasm-runtime package and never wasm/ Rust sources. |
| api-layer-rules | SDK api imports application, kernel, and shared/common/api only | Verify zero api -> */domain or api -> */infrastructure imports across ts-sdk/src/modules/*/api/. |
| api-surfaces | Stable public surfaces | Verify every public facade method delegates to application use-cases. |
| api-errors | Public SDK error surface | Verify api/errors/ preserves ErrorCode without leaking transport internals. |
