# Native validation and performance

The current stack runs its four repository gates in the Rust CLI and MCP server. A consumer needs Git and a compatible Hachi binary. The stack's TOML rules and worked examples stay readable and versioned independently of the binary.

## What runs where

```text
CLI or MCP
   └── resolve stack and hold its lease
       └── choose the engine from that stack
           ├── current descriptor → supervised Rust worker
           └── legacy script → known fingerprint or sealed interpreter copy
                    ↓
                one result, in rule order
```

| Owner under `cli/crates` | Responsibility |
|---|---|
| `shared/architecture/domain` | Recognized operations, engine format, layer directions and target roles |
| `gates` | Validate requests, choose one engine and report status, timeouts and truncation |
| `shared/platform`, `shared/repository`, `shared/stack` | Hold directory handles, supervise children, read tracked paths and verify the pin |
| `configuration`, `declarations` | Run the 19 checks, prepare onboarding steps, inspect bindings and resolve declarations |
| `boundaries`, `module-files`, `rename` | Enforce ownership, module contents and project identity |
| `structures` | Generate the structure maps and serve the local preview through `hachi-devtools` |

Each full check parses one inventory. Up to four example products at a time share immutable stack inputs. Each sees its own application configuration. Output stays in inventory order. Declaration checking retains the source snippets it needs and releases the rest of the inventory before resolving uses. A binding query reads the cross-target data first and opens the full inventory when its rules need other layers.

A new gate request reads its inputs again. There is no cross-request cache of passing gate results. For tracked-file gates the host supervises Git directly and passes the worker a private, bounded listing with an explicit status. Both share the gate deadline. A missing status, failed Git process, incomplete listing or cancellation cannot produce a pass. Bare `hachi rename` prints a plan, returns 2 and makes no edits.

## Architecture and parity

The registry includes 27 platform targets and the common `_cross_target` arbiter. A domain module owns policy. Application depends on domain. Infrastructure may depend on application and domain. Presentation depends on application. Several SDKs spell their public surface `api`. Thin platform hosts, contract bundles and composition roots have specific roles. The target matrix checks these roles and the workspace test checks Hachi's own package edges, including aliases and optional, build, test and target-specific dependencies.

| Evidence in the Rust suite | Coverage |
|---|---|
| [Configuration fixtures](tests/configuration_parity.rs) | 295 archived scenarios including broken inputs, registry reports, bindings and onboarding |
| [Repository fixtures](tests/repository_parity.rs) | 745 original boundary fixtures, 88 additional repositories, 22 additional lexer inputs, 62 module cases and 92 rename cases |
| [Declaration fixtures](crates/declarations/infrastructure/tests/parity) | Language parsing, masking, type uses, locations and reported findings |
| [Compiler checks](tests/compiler_fixtures.rs) | C, C++ and Goose templates, runtime behavior, public headers and bridges with local test doubles |
| [Dispatch checks](tests/gates/native/dispatch.rs) | Native stacks, malformed descriptors, example selection, Git supervision and cancellation |
| [Workspace ownership](tests/workspace_ownership.rs) | Physical Cargo ownership and direct dependency direction |

The migration also replayed 5,443 declaration snippets. The original 4,931-line report matched byte for byte. The contributor commands in the [README](../README.md) run the suite and the release binary against the current checkout. Language-specific compilers remain necessary to test generated projects. The browser regression exercises real JavaScript. The exported contract verifier is a standalone locked Rust project. Its CI uses Cargo and curl without installing Hachi.

## Compatibility and recovery

- Current stacks declare exactly `engine = "hachi-native-v1"` in `repo-scripts/gates.toml` and use `dependency_flow.module_policy = "ddd-v1"`. The descriptor selects built-ins. An unsupported format, symlink or competing script is rejected.
- Script-era pins retain their dispatch rules. An exact match for a supported script can use Rust. Other pinned scripts require their original interpreter and run from the previously checked, sealed bytes. A failed gate never retries under a different engine.
- Install the CLI and pin the stack at the same reviewed commit. The existing `v1.4.6` tag predates the native descriptor. To roll back, restore the previous reviewed CLI and stack pin together, keep the consumer's product files and verify the previous checks. A recovered old pin may require Python or Bash again.
- Historical scripts, including the completed one-time `migrate_paths.py` and `add_target_verdicts.py` migrations, are available at `56b5e3b3`. No current gate, map generator or preview depends on them.

## Measurement method

The baseline uses the same frozen `d2b7bfc4` stack, its library example and its Python 3.14.7 checker for both sides of each comparison. The first Rust release build measured here is `883e9bce` with a four-worker limit. The machine was a 10-core Apple M5 with 32 GB of memory running macOS 26.6. Other work shared the machine.

Each run starts one process directly at the gate. This excludes pin resolution, CLI supervision and MCP transport. Runs rotate execution order and check the entire output, exit status and empty error stream before recording a sample. Fresh runs get separate home directories. Warm runs reuse a home directory. Neither group flushes the OS file cache. CPU is user plus system time. Peak resident memory is measured per process. The p95 uses the nearest rank.

| Query | Runs per engine | Python median / p95 | Rust median / p95 | Median CPU, Python / Rust | Median peak RSS, Python / Rust |
|---|---:|---:|---:|---:|---:|
| `--binds rust-backend`, fresh | 10 | 22.287 / 24.386 s | 0.024 / 0.031 s | 21.588 / 0.021 s | 213.9 / 11.7 MiB |
| `--binds rust-backend`, warm | 30 | 18.047 / 23.640 s | 0.026 / 0.089 s | 17.686 / 0.019 s | 214.3 / 11.7 MiB |

All 80 binding outputs matched at 6,015 bytes each. The binding path skips most of the work in a full check. Its timing applies only to that query.

## Native configuration and declaration checks

A second comparison used the same archive of `2468932c` for both release binaries. It contained 6,569 files including 5,988 TOML inputs. Each mode ran in 20 alternating pairs, with a new process per sample. These timings cover the native worker and exclude supervisor startup. The default run took place later under a lighter host load. Compare each row with its own baseline.

| Library example | Median wall time | p95 wall time | Median CPU time | Median peak RSS |
|---|---:|---:|---:|---:|
| Default | 4.33 → 2.13 s | 5.35 → 3.31 s | 7.74 → 3.01 s | 470 → 419 MiB |
| `--todo` | 5.57 → 2.56 s | 7.30 → 4.29 s | 9.37 → 3.47 s | 472 → 419 MiB |
| `--all` | 5.27 → 2.89 s | 6.69 → 3.34 s | 8.91 → 3.85 s | 472 → 420 MiB |

The optimized worker reuses one buffer to walk TOML paths and skips expensive searches when a required literal is absent. It stores compact token positions for snippets shorter than 65,535 bytes and uses native-width positions for larger inputs. Two exploratory probes showed higher CPU use during declaration resolution with compact positions. Faster extraction and configuration checks offset this cost across each full run.

All 60 pairs had identical stdout, stderr and exit status. The alternate application and failing cases also matched. A separate supervised CLI check with only Git on the executable search path compared the integrated change on `1d3959f8` and the final script-era archive `56b5e3b3`. The full, onboarding and binding reports matched their respective baselines. Module, boundary and identity checks passed on both archives.

## Scoped MCP search

Full Unicode case folding now uses the standard ASCII lowercase operation for ASCII text and for ASCII characters inside mixed text. A direct comparison covered every Unicode scalar individually and all of them concatenated. The change leaves the graph, ranking and cache keys unchanged.

The reference was `1d3959f8`. Both release binaries used a disposable offline consumer with two active targets, an inactive target, 90 rules and 90 templates per active target, and 22 applicable cross-target rules. Half the active rule documents included mixed scripts. Twenty alternating pairs per workload produced 280 server launches and 1,680 byte-matched responses. Fresh timings include the handshake. Repeated timings start at the request write and end at the last response byte.

| Operation | Samples per build | Median wall time | p95 wall time |
|---|---:|---:|---:|
| Fresh search, one target | 20 | 26.34 → 18.11 ms | 38.24 → 24.19 ms |
| Fresh search, both active targets | 20 | 53.59 → 34.28 ms | 74.15 → 47.84 ms |
| Repeated search, one target | 80 | 20.63 → 13.39 ms | 31.62 → 17.70 ms |
| Repeated search, mixed scripts | 80 | 20.55 → 13.40 ms | 32.62 → 17.20 ms |
| Repeated search, both active targets | 80 | 44.92 → 29.93 ms | 72.00 → 38.71 ms |
| First task pack in a mixed session | 20 | 89.20 → 96.64 ms | 116.82 → 117.68 ms |
| Warm task pack | 60 | 3.05 → 3.05 ms | 4.71 → 4.71 ms |

Across 36 requests in one process, median server CPU fell from 648 to 502 ms and median peak RSS rose from 19.02 to 19.13 MiB. The gain was concentrated in search. Rule detail and unfiltered listing were slightly slower. Same-length edits, additions, removals, renames, scope changes and local overrides still invalidated the affected results.
