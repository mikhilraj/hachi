# Native validation and performance

The current stack runs its four repository gates in the Rust CLI and MCP server. A consumer needs Git and a compatible Hachi binary. The stack's TOML rules and worked examples stay readable and versioned independently of the binary.

On the frozen library example, the median warm full check fell from **352.54 s to 4.60 s** with the first four-worker Rust build. A later paired comparison between two Rust builds reduced that workload from **3.86 s to 1.80 s**. These are separate measurements of the worker. A complete CLI or MCP request also verifies the pin.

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
| [Layer directions](crates/boundaries/infrastructure/tests/layer_directions.rs) | Twelve distinct directions through 17 language and workspace routes across 16 layered targets, on both current and historical policies |

The migration also replayed 5,443 declaration snippets. The original 4,931-line report matched byte for byte. The contributor commands in the [README](../README.md) run the suite and the release binary against the current checkout. Language-specific compilers remain necessary to test generated projects. The browser regression exercises real JavaScript. The exported contract verifier is a standalone locked Rust project. Its CI uses Cargo and curl without installing Hachi.

The implementation spans 52 Cargo packages. Domain, application, infrastructure and presentation own 14, 12, 20 and 4 respectively. The CLI and developer tools wire them together. The repository's C, C++ and Goose source files are compiler fixtures. The native engine uses RustPython to parse examples. Two contributor checks use Python's own parser as an independent reference. Consumer build instructions, generated JavaScript and compatibility with earlier pins remain separate from the gate implementation.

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
| `--all`, fresh | 10 | 508.845 / 683.886 s | 5.584 / 7.050 s | 489.020 / 9.697 s | 472.9 / 450.2 MiB |
| `--all`, warm | 30 | 352.543 / 557.074 s | 4.599 / 7.357 s | 350.334 / 8.255 s | 472.1 / 448.8 MiB |
| `--todo`, fresh | 10 | 494.290 / 708.742 s | 5.760 / 6.830 s | 481.412 / 9.692 s | 473.6 / 452.6 MiB |
| `--todo`, warm | 30 | 362.470 / 575.753 s | 4.644 / 6.382 s | 357.091 / 8.355 s | 471.7 / 447.9 MiB |
| `--binds rust-backend`, fresh | 10 | 22.287 / 24.386 s | 0.024 / 0.031 s | 21.588 / 0.021 s | 213.9 / 11.7 MiB |
| `--binds rust-backend`, warm | 30 | 18.047 / 23.640 s | 0.026 / 0.089 s | 17.686 / 0.019 s | 214.2 / 11.7 MiB |

The full and onboarding runs included a one-worker Rust control. Its warm medians were 7.068 s and 6.303 s. Four workers finished sooner but consumed more CPU. For example, the warm full check used 6.981 CPU seconds with one worker and 8.255 with four. The binding path skips most of that work.

Python and both Rust worker settings produced identical bytes for each full and onboarding query. This includes 120 full reports of 800,128 bytes and 120 onboarding reports of 443 bytes. The two engines tested on bindings produced 80 matching reports of 6,015 bytes.

### Repeat on the same input with later Rust changes

The same machine later ran release builds `883e9bce` and `c0d8f292` in 40 pairs per query. The earlier binary also ran faster in this period, so compare builds within each row. Every one of the 80 full and onboarding pairs improved in elapsed time, CPU and peak memory. Binding times were essentially unchanged.

| Query | Median wall time | p95 wall time | Median CPU time | Median peak RSS |
|---|---:|---:|---:|---:|
| `--all`, fresh | 3.713 → 1.734 s | 3.982 → 2.227 s | 6.844 → 2.330 s | 450.6 → 436.1 MiB |
| `--all`, warm | 3.864 → 1.803 s | 4.796 → 2.300 s | 7.050 → 2.405 s | 445.3 → 436.1 MiB |
| `--todo`, fresh | 3.784 → 1.781 s | 3.962 → 2.132 s | 6.889 → 2.395 s | 444.3 → 435.6 MiB |
| `--todo`, warm | 3.941 → 1.768 s | 5.159 → 2.449 s | 7.160 → 2.361 s | 448.5 → 436.5 MiB |
| `--binds rust-backend`, warm | 15.0 → 14.9 ms | 18.4 → 18.0 ms | 13.8 → 13.7 ms | 11.7 → 11.6 MiB |

All 240 later outputs matched within pairs. Across the two periods the only difference was the absolute path of the copied fixture in the headers. An independent comparison replaced only that path and matched all 560 results to the original reference. The benchmark uses the frozen historical stack. A current stack has updated rules and diagnostics.

## Native configuration and declaration checks

An intermediate comparison used the same archive of `2468932c` for both release binaries. It contained 6,569 files including 5,988 TOML inputs. Each mode ran in 20 alternating pairs, with a new process per sample. These timings cover the native worker and exclude supervisor startup. The default run took place later under a lighter host load. Compare each row with its own baseline.

| Library example | Median wall time | p95 wall time | Median CPU time | Median peak RSS |
|---|---:|---:|---:|---:|
| Default | 4.33 → 2.13 s | 5.35 → 3.31 s | 7.74 → 3.01 s | 470 → 419 MiB |
| `--todo` | 5.57 → 2.56 s | 7.30 → 4.29 s | 9.37 → 3.47 s | 472 → 419 MiB |
| `--all` | 5.27 → 2.89 s | 6.69 → 3.34 s | 8.91 → 3.85 s | 472 → 420 MiB |

The optimized worker reuses one buffer to walk TOML paths and skips expensive searches when a required literal is absent. It stores compact token positions for snippets shorter than 65,535 bytes and uses native-width positions for larger inputs. Two exploratory probes showed higher CPU use during declaration resolution with compact positions. Faster extraction and configuration checks offset this cost across each full run.

All 60 pairs had identical stdout, stderr and exit status. The alternate application and failing cases also matched. A separate supervised CLI check with only Git on the executable search path compared the integrated change on `1d3959f8` and the final script-era archive `56b5e3b3`. The full, onboarding and binding reports matched their respective baselines. Module, boundary and identity checks passed on both archives.

### Further changes and tradeoffs

These experiments used separate baselines. Their effects overlap.

| Change | Evidence |
|---|---|
| Compact directory keys and TypeScript provider index, `7cf34827` to `9dd87de8` | Lower CPU in 47 of 60 pairs and lower wall time in 40. Default and onboarding p95 increased. |
| Drop temporary declaration lookups after each snippet, `07d67dc6` to `720a1e33` | Median peak memory fell from 434.86 to 417.75 MiB across 12 rounds. All 1,962 ordered declaration reports and 45 output comparisons matched. |
| Skip capture scans on files without code forms, `720a1e33` to `e8c61eeb` | Lower CPU in 62 of 72 pairs and lower elapsed time in 47. Median paired CPU savings ranged from 5.6% to 8.9%. Median paired peak memory rose by 10–12 MiB. |
| Read Rust source paths without retaining all source bodies | In 24 pairs on a 1,503-source fixture, median peak memory fell from 55.95 to 8.57 MiB and elapsed time from 181 to 174 ms. The 259-source SDK fixture used 9.14 → 8.33 MiB with similar wall time. The failing control was essentially unchanged. |

Extra inventory threads saved less than 1% in median wall time and cost 7.8% more CPU. The optional TOML string representation added 29.92 MiB of peak memory in the median pair. Thin LTO saved 3.7% in aggregate elapsed time and 3.0% in CPU but increased peak memory in 34 of 36 comparisons. The ordinary release profile and bounded worker pool remain the defaults.

## End-to-end CLI and MCP with a verified pin

Twenty alternating pairs used one offline consumer with a cached `5fc8eb3e` stack of 6,565 files and 75,661,506 bytes. The candidate `e54f91e1` uses the shared Rust SHA-256 implementation with platform acceleration where available. Both builds reread and verify the tree. Each pair ran five CLI commands and six MCP operations per build. All 440 measured results matched, including the CLI and MCP gate output. Session startup was timed separately.

| Request | Median, ms | p95, ms |
|---|---:|---:|
| CLI `fetch --print-sha256` | 619 → 409 | 857 → 576 |
| CLI `check --binds rust-backend` | 617 → 399 | 981 → 553 |
| CLI `module-files` | 618 → 434 | 995 → 620 |
| CLI `check` | 3,141 → 2,982 | 4,222 → 3,520 |
| CLI `check --todo` | 3,184 → 2,895 | 4,319 → 3,712 |
| MCP project context | 672 → 415 | 968 → 578 |
| MCP first task pack | 1,569 → 1,245 | 2,086 → 1,603 |
| MCP repeat task pack | 605 → 392 | 826 → 525 |
| MCP `module-files` | 637 → 445 | 847 → 563 |
| MCP `check` | 3,294 → 3,170 | 4,202 → 3,730 |
| MCP `check --todo` | 3,272 → 3,065 | 4,232 → 4,266 |

The slowest requests varied. MCP startup p95 rose from 6.07 to 8.64 ms. Even a cached task pack pays the pinned tree check. A separate 20-pair test of `ee4f821a` cancelled 25 ms after observing the lease and polled for release every 0.25 ms. Median time from cancellation to release fell from 351.49 to 0.435 ms, with p95 falling from 411.60 to 0.449 ms. This measures when another request can acquire the lease.

### Two projects in one MCP session

A single live watch made alternating projects rebuild their graphs on every switch.
A session now keeps up to two live repository and stack pairs, including builds in
progress. Calls for the same key wait for one validation. An independent key can
proceed. At capacity a new key replaces the least recently used idle pair or waits
if both are busy. Waiters check cancellation at least once per 10 ms timeout.
A failed rebuild discards its old watch. The eight immutable resource snapshots
have separate storage. Each pinned request still obtains and releases its own
lease and verifies the stack.

Eight alternating pairs compared this change with `70b3e8e8` on the same Mac
using Rust 1.97.1 release builds, an offline pin of that revision and two copies
of the same consumer. Each run used a fresh MCP process. The 4 KiB Rust backend
task packs matched across runs after excluding the cache-hit flag and the two
size counters. Each reply's actual size and estimated token count were checked
separately. Times include pin validation and transport. They exclude startup.

| Task pack requests | One live project, median | Two live projects, median |
|---|---:|---:|
| One warm request before loading a second project | 202 ms | 209 ms |
| Four switches A, B, A, B after warming both | 2,465 ms | 765 ms |
| Concurrent first requests for A and B, first reply | 726 ms | 934 ms |
| Concurrent first requests for A and B, both replies | 1,138 ms | 934 ms |
| Same concurrent pair repeated, both replies | 1,142 ms | 386 ms |

All eight switching comparisons improved, as did all eight simultaneous repeat
comparisons. The first reply on two cold projects took longer. Concurrent
compilation competes for CPU and file handles. On macOS the median descriptor
count after the switching workload rose from 2,889 to 3,894 with a soft limit
of 4,096. The watcher falls back to metadata checks as it approaches the limit.
At a limit of 1,024, five further pairs took 2,344 → 761 ms for the switches
with 822 → 825 descriptors open afterward. Peak counts may be higher.

A separate check changed the active targets in B without changing the file size.
A remained a hit throughout. B rejected the removed target and rebuilt on both
the edit and its reversal. In three fresh sessions with four requests, each
repository built once and served its other request from the current graph.

Eight additional pairs compared sending eight identical project-context requests
together with sending two waves of four. The waves finished sooner in all eight
pairs, with a median of 791 ms versus 870 ms. All responses matched. This
measures contention during pin verification on this machine. It leaves the
server limit at eight concurrent requests so callers can choose a smaller batch
for their own workload.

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

### Task packs and section lookup

The packer preserves mandatory rules and spends space on distinct previews first. On the seven [labeled retrieval cases](tests/retrieval_bench.rs), mean recall at five rose from 0.714 to 0.762, recall at ten from 0.810 to 0.857 and mean reciprocal rank from 0.857 to 0.886. This small suite exposes individual misses. For example, the 4 KiB Wasm task gained the host bridge at rank five but still needed more space for error handling and worker isolation.

In `46e0f767`, the section index records which sections contain each term. The JSON writer also counts the exact encoded bytes without building intermediate strings. Separate comparisons matched 944 section cases and 2,056 output budgets, including Unicode and escaped text.

| Experiment | Median result |
|---|---|
| 10,301 sections from 1,256 rule files, ten process pairs per mode | Index build 170.11 → 124.32 ms, first query 2.844 → 0.391 ms and warm query 0.591 → 0.111 ms. Peak memory for the process running 200 warm queries fell from 86.06 to 51.02 MiB. Filtering to one or zero eligible rules cost about 9 µs extra per query. |
| JSON response budget, standalone workload | CPU time for 3,000 small responses fell from 65.32 to 43.85 ms. For 40 large responses it fell from 78.42 to 49.80 ms. |
| Local task packs, `07d67dc6` to `46e0f767`, 24 pairs | Each session made 12 pack requests and 12 expansions. Median CPU fell from 194.53 to 177.30 ms, elapsed time from 203.59 to 185.85 ms and peak memory from 18.45 to 16.48 MiB. Responses matched byte for byte. |

The local session used a small fixture. Its 264 repeat requests per build took 4.29 → 3.42 ms at the median and 5.23 → 4.16 ms at p95. First pack median improved from 137.22 to 131.00 ms, while p95 increased from 144.08 to 157.57 ms. Use the verified-pin measurements above for the cost of a complete stack.

### Bounded traversal and response publication

The TypeScript template renderer now tracks one parenthesized span at a time.
It indexes opening brackets, skips empty elements without recording each comma
and walks nested patterns in source order. Up to 64 group records use 2 KiB of
fixed scratch space on a 64-bit host. Larger spans use a heap buffer sized to
the number of opening brackets. The inline threshold belongs to the renderer.
It is independent of the file size limit and the maximum accepted syntax depth.

The comparison used Rust 1.97.1 on Apple silicon, 83 TypeScript template bodies
and nine interleaved release timing rounds. The table covers binding discovery
alone. Memory is the sum of the individual bodies’ peak live Rust allocations,
including result sets. It is not a process memory measurement.

| Scanner | Median time per corpus | Allocation calls | Sum of individual peaks |
|---|---:|---:|---:|
| Recursive baseline at `9beed7f9` | 439 µs | 103 | 7,136 bytes |
| Iterative with a file-wide group index | 773 µs | 362 | 155,455 bytes |
| Iterative with span-local storage | 564 µs | 25 | 6,784 bytes |

The recursive baseline was faster on ordinary inputs. The iterative scanner
handles 16,384 levels of destructuring on a 128 KiB test thread. The binding
sets matched the baseline across the corpus and one million generated cases.
Retest ordinary work and the threshold boundaries together when changing the
representation. Run `cargo test --locked --manifest-path cli/Cargo.toml -p catalog-infrastructure typescript_`
to check aliases, elisions, defaults, small stacks and the heap transition.

Cache hashing, read-only publication and removal use explicit worklists.
New Git exports accept up to 128 directory components before the filename.
Existing entries remain eligible for cleanup. The walk keeps the current
chain of directory handles open, subject to OS descriptor limits. Tests compare
the digest in full path order, exercise both cleanup implementations and check
that cancellation can still remove a partially published tree.

An MCP request keeps its ID and cancellation flag while waiting for the output
lock. The worker retires its ID when it owns the writer and begins publishing
its final frame. The queued-output test holds that lock and checks individual
and batch replies, duplicate IDs and cancellation without depending on timing.

## Repeating the checks

Build a release binary for each candidate in a separate checkout. Use one fixed, compatible stack as the input to both. For a quick supervised comparison run these commands at the root of that input checkout, with `binary` set to the absolute path of the binary under test.

```sh
export HACHI_LOCAL_PATH="$PWD"
"$binary" --offline check --example library --all
"$binary" --offline check --example library --todo
"$binary" --offline check --example library --binds rust-backend
```

Keep the output files outside the checkout. Alternate the builds, capture both streams and status, and compare the reports before timing more runs. Measure wall time, user plus system CPU and peak resident memory separately. For the pinned workflow, unset `HACHI_LOCAL_PATH`, select the same reviewed revision in a disposable consumer, fetch once and run the offline commands there. Keep a separate record of first and repeated MCP requests. Recheck cancellations and changed inputs alongside successful requests.
