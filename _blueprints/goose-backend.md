# Blueprint: `goose-backend` (S-81)

> **Target ID:** `goose-backend`  
> **Root:** `goose-backend/`  
> **Languages:** `["goose"]`  
> **Builds:** `["goose_backend"]`  
> **Mirror:** `true` (`shared/_template` mirrors `modules/_template`)  
> **Ledger Row:** `S-81` (extends `S-65`, `S-66`, `S-69`)

## 1. Purpose and Role

`goose-backend` is Hachi's generic **Goose** (`https://aardappel.github.io/goose/`) zero-GC high-performance systems server target for services that need:
1. **Pure inline-data-stack `.goose` business core (`domain` & `application`)**: compiled with `goose check` and `goose build`, using compiler-managed virtual-memory bump-pointer data stacks (ZERO heap/GC, ZERO `malloc`/`free`), fixed-capacity buffers (`u8[..64]`, `u8[..128]`), read-only slices (`const u8[:]`), builders (`u8[>..]`, `u8[>..]&`), algebraic data types (`enum`), tuple returns `-> Out, ErrEnum`, structured error propagation (`return ... from`), `assert(...)` strictly for broken invariants, and ZERO `extern fn` or `*.build` sidecars;
2. **`extern fn` + `*.build` C-interop isolation at the outer edges**: **`libh2o`** async HTTP/1.1+2+3 event-loop server confined strictly to `goose-backend/modules/shared/web/presentation/`, **`yyjson`** confined strictly to `goose-backend/modules/shared/json/{infrastructure,presentation}/`, and non-blocking parameterized **`libpq`** PostgreSQL confined strictly to `goose-backend/modules/shared/db/infrastructure/`, bridging C cleanly via `goose.h` (`gs_rref` + `gs_bld_append`) without leaking raw heap allocations or framework headers into `domain` or `application`; and
3. **Strict 4-layer Hexagonal DDD** (`presentation -> application -> domain <- infrastructure`) mechanically enforced through module directory boundaries, `goose check main.goose`, `goose build main.goose`, `hachi boundaries`, and `goose-backend/dependency-owners.toml`.

No `infrastructure -> presentation`, `presentation -> domain`, or `presentation -> infrastructure` exception is permitted anywhere in `goose-backend/`.

## 2. Workspace Layout (`goose-backend/`, `goose check` / `goose build` / `goose run`)

```text
goose-backend/
├── dependency-owners.toml           # Single-owner external C library registry (libh2o, yyjson, libpq)
├── main.goose                       # Thin native server entrypoint delegating exclusively to src/bootstrap/
├── main.build                       # Top-level c_libs = ["h2o", "pq", "yyjson"] & bootstrap c_sources
├── src/
│   └── bootstrap/                   # Pure composition root wiring adapters, libpq pools, use-cases, and libh2o handlers
├── modules/
│   ├── {module}/
│   │   ├── domain/                  # Pure .goose entities, value objects, driven ports, error enums (ZERO extern fn / .build)
│   │   ├── application/             # Pure .goose stateless use-cases, DTOs, application error enums (ZERO extern fn / .build)
│   │   ├── infrastructure/          # Async libpq repositories, driven adapters (extern fn + *.build C-interop via goose.h)
│   │   └── presentation/            # libh2o HTTP handlers, yyjson wire mappers, exhaustive HTTP error mapping (extern fn + *.build)
│   └── shared/
│       ├── web/presentation/        # Sole owner of libh2o HTTP/1.1+2+3 C shim (extern fn + *.build + *_shim.c)
│       ├── json/
│       │   ├── infrastructure/      # Single owner of yyjson for outbound & persistence JSON codecs (extern fn + *.build)
│       │   └── presentation/        # Single owner of yyjson for HTTP request/response JSON codecs (extern fn + *.build)
│       ├── db/infrastructure/       # Single owner of async libpq PostgreSQL connections & parameterized queries (extern fn + *.build)
│       ├── observability/{domain,application,infrastructure}/
│       └── clock/{domain,infrastructure}/
└── tests/
    └── all_tests.goose              # Deterministic Goose unit, integration, and contract conformance suites
```

## 3. Build, Toolchain, Inline Data Stack & Event-Loop Discipline

- **Toolchain & Verification Commands:**
  - `lint` runs `cd goose-backend && goose format --check . && goose check main.goose`. Apply formatting with `goose format .` from that folder.
  - `test`: `cd goose-backend && goose build main.goose && goose run tests/all_tests.goose` — builds the native binary with sidecar C compilation (`c_sources`, `c_libs`) and executes deterministic unit, integration, and conformance suites.
  - `audit`: `hachi boundaries` + `goose-backend/dependency-owners.toml` verification confirming zero `extern fn` or `*.build` files in `domain/` or `application/`, zero `presentation -> domain` references, and zero unowned C library links.
- **Zero-GC Inline Data-Stack Core:** `{module}/domain/` and `{module}/application/` are 100% pure `.goose` code with ZERO `extern fn` declarations, ZERO `*.build` sidecars, ZERO heap allocations, and ZERO mutable global state. Bounded identifiers and value objects use fixed inline buffers (`u8[..64]`, `u8[..128]`) and read-only slices (`const u8[:]`); variable-length outputs use Goose builders (`u8[>..]` / `u8[>..]&`) reclaimed automatically on scope exit. Fallible operations return explicit tuples `-> Out, ErrEnum` and propagate errors structurally via `return ... from`, reserving `assert(...)` strictly for broken internal invariants (never untrusted inputs).
- **C-Interop & Non-Blocking Event-Loop Discipline:** `extern fn` declarations and `*.build` sidecars (`c_sources = ["..."];`, `c_libs = ["..."];`) exist ONLY in `infrastructure/`, `presentation/`, and `composition_root/`. C shims accept `const u8[:]` slices and append bytes into Goose-owned `u8[>..]&` builders via `goose.h` (`gs_rref` + `gs_bld_append`), never transferring raw `malloc` ownership across the FFI boundary. `libh2o` event-loop threads execute zero blocking filesystem, DNS, `sleep`/`usleep`, or synchronous `PQexec` calls; PostgreSQL queries run non-blocking (`PQsendQueryParams` / `PQsendQueryPrepared`) with explicit timeouts, freeing every `PGresult` (`PQclear`) and `yyjson_doc` / `yyjson_mut_doc` (`yyjson_doc_free` / `yyjson_mut_doc_free`) deterministically on every exit path.

### Native entry point

The sample executable takes one decimal listen port from 1 to 65535. An invalid
argument exits with code 2 before opening the pool or listener. The host project
supplies the private C sources listed in `main.build` and the libraries they link.
The bootstrap opens the database pool, then the HTTP host. It closes both in
reverse order on shutdown or failure. Each owner releases any partial allocation
before reporting an unsuccessful open.

`gs_h2o_next_archive` returns one decoded request, a clean stop or a failure.
The native host bounds the body and borrows the request handle for the response.
Goose calls the application after the native poll returns. Native handlers must
never re-enter Goose. A failed encode can send a fixed error envelope. A failed
send terminates the sample with code 1 to avoid repeating a partial response.

## 4. Contract Consumption & Boundaries

- **Workspace mode (`mode = "workspace"`):** Consumes generated wire schemas, error-code registries, and contract fixtures from `../contracts/` (no direct imports into sibling workspace private sources).
- **Polyrepo mode (`mode = "artifact"`, `S-69`):** Consumes pinned contract artefacts from `.contracts-cache/contract/` verified against `contracts.lock.json` and matched to `.hachi/contracts.toml` when present, with zero canonicalized paths escaping the repository root.
- **Unconditional Layer & Library Firewalls:**
  - `modules/{module}/presentation/` imports `modules/{module}/application/` and `modules/shared/{web,json}/presentation/` ONLY (NEVER `*/domain/` or `*/infrastructure/`, and NEVER any domain entity struct or domain error enum).
  - `modules/{module}/infrastructure/` imports `modules/{module}/domain/` and `modules/shared/*/infrastructure/` ONLY (NEVER `*/presentation/` or `libh2o`).
  - `modules/{module}/application/` imports `modules/{module}/domain/` and `modules/shared/*/{domain,application}/` ONLY (ZERO `extern fn`, ZERO `*.build`, ZERO `libh2o`, `yyjson`, or `libpq`).
  - `modules/{module}/domain/` imports ZERO outer-layer modules, ZERO `extern fn`, ZERO `*.build`, and ZERO third-party libraries.
  - **`libh2o`** is gated strictly in `goose-backend/modules/shared/web/presentation/`.
  - **`yyjson`** is gated strictly in `goose-backend/modules/shared/json/{infrastructure,presentation}/`.
  - **`libpq`** is gated strictly in `goose-backend/modules/shared/db/infrastructure/`.

## 5. Cross-Target Scope Verdicts

- **Bound to:** `_cross_target_rules`, `monorepo-layout`, `contracts-workspace`, `cross-repo-contracts`, `cross-workspace-owners` (including `banned.model_provider` where applicable), `generated-artefacts`, `project-identity`, `naming-translation`, `principle-matrix` (P1–P13), `wire-contract`, `model-opacity` (client-facing HTTP responses enforce opacity; vendor adapters remain backend-internal), `versioning-compatibility`, `shared-vocabularies`, `error-code-registry`, `security-privacy`, `redaction` (including `redaction:redaction_points`), `observability-correlation`, `cross-language-comments` (`[languages.goose]` in `_rendering.toml`), `feature-scope`, `readme-oss-hygiene`, `commit-guidelines`.
- **Excluded from:** `uniffi-contract`, `c-abi-contract`, `monorepo-layout:android_build`, `security-privacy:play_policy` (`S-81`), `cross-workspace-owners:banned.android_manifests` (`S-81`), `cross-workspace-owners:banned.rust_workspaces` (`S-81`), `cross-workspace-owners:banned.any_client` (`S-81`), `cross-workspace-owners:banned.single_client_path` (`S-81`), `model-opacity:grep_patterns` (`S-81`: backend infrastructure may wrap external providers behind driven ports while keeping client responses strictly opaque).
