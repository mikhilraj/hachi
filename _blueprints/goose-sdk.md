# Blueprint: `goose-sdk` (S-82)

> **Target ID:** `goose-sdk`  
> **Root:** `goose-sdk/`  
> **Languages:** `["goose"]`  
> **Builds:** `["goose_sdk"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-82` (extends `S-68`, `S-69`)

## 1. Purpose and Role

The standalone [Goose](https://aardappel.github.io/goose/) SDK has four layers
(`api -> application -> domain <- infrastructure`, S-68 and S-82).
The kernel and inner layers use pure Goose. Infrastructure owns libcurl, yyjson
and sqlite3. The composition root binds adapters and exposes the public Goose
facade and a C entry point.

## 2. Package Layout (`goose-sdk/`)

```text
goose-sdk/
├── dependency-owners.toml               # Single-owner native C dependency registry (libcurl, yyjson, sqlite3)
├── api/
│   ├── public-api.goose                 # Committed Goose signature baseline
│   └── generated_sdk.h                  # C header generated with the shared library
├── kernel/                              # Pure .goose SDK kernel types (SdkStatus, SdkError, ResourceId) OUTSIDE modules/shared/*/domain (D2, S-68, S-82)
├── sdk.goose                            # Pure composition root & sole public umbrella entry point
├── sdk.build                            # Required link sidecar for the SDK’s native bridges
├── src/
│   └── generated/                       # Drift-checked contract projections (error_codes.goose, wire_types.goose, feature_flags.goose)
├── modules/
│   ├── {module}/
│   │   ├── domain/                      # Pure .goose entities, value structs, port contracts, error enums (ZERO extern fn, ZERO *.build)
│   │   ├── application/                 # Pure .goose use-cases, DTOs, application errors (ZERO extern fn, ZERO *.build)
│   │   ├── infrastructure/              # Driven adapters implementing domain ports through shared infrastructure owners
│   │   └── api/                         # Pure .goose public facade importing application, kernel, and shared/common/api ONLY (ZERO extern fn, ZERO domain/infra)
│   └── shared/
│       ├── common/api/                  # Public shared status/error/builder envelopes (SdkStatus, SdkError)
│       ├── core/application/            # Shared application failure & orchestration contracts
│       ├── observability/{domain,application,infrastructure}/
│       ├── transport/{domain,infrastructure}/  # libcurl (multi-handle async/pooled HTTP/TLS) via extern fn + *.build
│       ├── storage/{domain,infrastructure}/    # sqlite3 local persistence via extern fn + *.build
│       └── contracts/infrastructure/           # yyjson zero-copy JSON wire codec via extern fn + *.build
└── tests/
    └── all_tests.goose                  # Standalone Goose unit + conformance fixture suite with deterministic pure-.goose fake ports
```

## 3. Strict Boundaries, Inline-Stack Discipline & C-Interop Isolation

- **Zero `api -> */domain` and `api -> */infrastructure` skips (D2, S-68, S-82):** `goose-sdk/kernel/` lives strictly outside `modules/shared/*/domain` (matching `:sdk:kernel`, `{Project}SdkKernel`, `ts-sdk/src/kernel/`, `cpp-sdk/include/{project}/kernel/`, and `c-sdk/include/{project}/kernel/`), so `api/` never imports any `*/domain` or `*/infrastructure` module and never names domain entity structs or domain error enums.
- **Pure `.goose` inner layers (ZERO `extern fn` / ZERO `*.build`):** `domain/`, `application/`, `api/`, and `kernel/` are 100% pure `.goose` inline-data-stack code with ZERO `extern fn` declarations, ZERO `*.build` sidecars, and ZERO references to `libcurl`, `yyjson`, `sqlite3`, sockets, filesystems, or OS clocks. Time, network transport, and local persistence enter strictly through injected domain port contracts.
- **Goose API.** Use bounded slices, inline buffers, growing byte builders and explicit status returns. Reserve `assert` for broken invariants. The committed `api/public-api.goose` baseline tracks changes to public signatures. Private `extern fn` adapters may append bytes to a Goose builder via `gs_rref` and `gs_bld_append`.
- **Performance-first driven adapters behind single owners:** `libcurl` (multi-handle pooled/async HTTP/TLS), `yyjson` (zero-copy JSON serialization/deserialization), and `sqlite3` (local persistence) are bound strictly inside `modules/shared/*/infrastructure/` via `extern fn ... = "c_symbol";` and root/package `.build` sidecars (`c_sources = ["..."];`, `c_libs = ["curl", "yyjson", "sqlite3"];`), registered once each in `goose-sdk/dependency-owners.toml`.
- **Workspace & artifact mode parity (`S-69`):** `goose-sdk/` passes `goose check sdk.goose`, `goose build --shared --header api/generated_sdk.h sdk.goose`, `goose run tests/all_tests.goose`, and `api/public-api.goose` drift verification standalone in both monorepo `mode = "workspace"` and polyrepo `mode = "artifact"`.

### Calling the SDK from C

Preview the `goose/composition_root/composition.toml` template once for
`goose-sdk/sdk.goose` and once for `goose-sdk/sdk.build`. The host project supplies
the private C sources and libraries named in the sidecar. The GCC/Clang flag
`-fvisibility=hidden` applies to those C sources, leaving the host entry points
in the generated code visible. Verify the resulting dynamic symbols on each platform.

Build the shared library and include `api/generated_sdk.h`. Call `goose_init(argc, argv)` once.
Call exports on that thread only. Native adapters must return to Goose before the next
host call. Finish with `goose_exit()` after all workers have stopped.

The sample export `{c_prefix}_sdk_resource_state(input, timeout_ms, out_active)` accepts a
borrowed byte slice with a readable pointer and a signed length of 1–64, a positive timeout
and a writable caller-owned `gs_i32` output. It returns a single integer and writes 0 or 1
to the output only on success. The host owns both buffers for the call. Builders, multiple
results and nonlocal returns stay inside Goose.

| Public result | Meaning |
|---|---|
| 0 | Success |
| 1 | Invalid argument |
| 2 | Buffer too small, reserved for operations with byte output |
| 3 | Resource missing |
| 4 | Conflict |
| 5 | Unavailable |

### Private transport contract

The sample resource uses the private `{c_prefix}_http_fetch_resource_state` bridge in
`http_gateway_bridge.c`. The contracts owner decodes the product response. The bridge returns
`i32` status 0 with an explicit `i32` output of 0 for inactive or 1 for active. Status 1
means missing resource and 2 means conflict. Any other status, missing output or invalid
flag maps to unavailable. On failure the caller’s view remains unchanged. These values
belong only to the native bridge and specify no HTTP route or wire format.

## 4. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider`, `banned.any_client`), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract` (joins `[clients]`), `model-opacity` (`[grep_patterns]`), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction`, `observability-correlation`, `cross-language-comments`, `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-82`), `redaction:redaction_points` (`S-82`), `cross-workspace-owners:banned.android_manifests` (`S-82`), `cross-workspace-owners:banned.rust_workspaces` (`S-82`), `cross-workspace-owners:banned.single_client_path` (`S-82`).
