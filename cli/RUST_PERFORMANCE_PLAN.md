# Hachi validation performance plan

**Proposal for the existing Rust CLI and MCP server.** Speed up the checks people repeat on every edit. Keep the same rules, results, target layouts and repository pins. No migration has shipped.

**Start condition.** Finish the current correctness work, merge all three pending target batches, then fix and verify the integrated stack. Repeat the baseline on that merged revision before porting any code.

### First measurement

One local Python 3.14 run on macOS took 362.6 seconds for all 19 checks with the library example as the app root. The timer wrapped each check in process, including the nested runtime example. This is a single observation on a shared machine. It is not a release benchmark.

| Work | Seconds | Share |
|---|---:|---:|
| Declaration validation across targets | 214.5 | 59% |
| Product-word matching across both examples | 73.6 | 20% |
| Inventory, setup and remaining checks | 74.5 | 21% |

Measure declaration extraction, symbol indexing, cross-target resolution and diagnostics independently before choosing a kernel to port. Then examine matching each example's vocabulary against the same stack text. The nested example took 73.8 seconds in total, including 41.8 seconds of the product-word work already counted above. Optimizing declarations alone still leaves about 148 seconds of this run.

## What to move

The working tree has roughly 43,534 Rust, 13,429 Python and 7,080 shell/AWK implementation lines. This excludes tests, comments, blank lines, generated documents and rule data. The largest script, `scripts/check_config.py`, accounts for 11,901 Python lines. Line counts describe maintenance scope. Use elapsed time to choose the first port.

| Current owner | Proposed destination | Reason |
|---|---|---|
| `scripts/check_config.py` | Native Rust validation shared by `check`, `todo` and the applicable subset for `--binds` | Reuse parsing, avoid repeated scans, and preserve each command's distinct reporting. |
| `repo-scripts/check_boundaries.sh` | Rust checks of manifests, project graphs and source references | Eliminate repeated shell process startup. Keep target-specific Swift and Gradle validation where the package owns it. |
| `repo-scripts/check_module_files.sh`, `rename.sh` | Rust module and identity checks, then the existing rename workflow | Reuse source facts. Keep the write path separate until previews, rollback and edits match. |
| `cli/src/compile/scaffold/verify_contracts.py` | Retain standalone verification in exported CI | Consumers can verify pinned bundles without installing Hachi. Compare it with the Rust verifier on shared valid and invalid bundles. |
| Generators, migration utilities, local docs server and test harnesses | Keep initially | No evidence that rewriting these improves interactive feedback. |

## Flow and ownership

```text
CLI commands                 MCP requests
       \                        /
        existing gate dispatch and cancellation
                      |
         select engine for pinned stack
             /                   \
 legacy script adapter       native validation
                              |             |
                    repository view     selected rules
                              \             /
                         ordered findings
                      /         |          \
                    check      todo       MCP
```

Extend `cli/src/gates.rs` at its existing dispatch point. Keep the current process supervision in `cli/src/proc.rs`. Start with a small Rust module per migrated rule family. Keep domain policy independent of Git, paths on disk, subprocesses and JSON formatting. The application layer selects active targets and schedules checks. Infrastructure reads files and invokes external tools. Presentation formats existing diagnostics and exit codes. Keep module declarations and re-exports in `mod.rs`.

- Build one immutable inventory per validation. Reuse graph facts only where their scope and inputs match. The query graph can omit inactive targets that a full stack check must inspect.
- Parse each distinct input once per parser and version. Keep source spans for exact diagnostics. Share stack data across examples and keep each example's vocabulary, overrides and product files isolated.
- Start with serial correctness. Benchmark bounded CPU workers on independent files. Cap parallelism across simultaneous MCP requests and limit retained bytes. Propagate deadlines and cancellation into workers. Sort findings by the existing check and source order before applying output limits.
- Use async I/O for concurrent waits only where measurement justifies it. Keep CPU work off the request loop. Prefer standard Rust and existing dependencies. A C or C++ component would need a measured end-to-end gain large enough to justify its ABI, build and distribution costs.

## Migration sequence

| Phase | Deliverable | Evidence required to advance |
|---|---|---|
| 0. Measure | Time inventory, each of the 19 checks, nested examples, shell subprocesses, CPU and peak memory. Capture existing outputs in isolated fixtures. | Baselines for both worked examples, a real consumer and the boundary fixtures. Separate cold CLI runs from repeated MCP calls. |
| 1. Reduce repeated work | Share immutable reads within one run. Port the most expensive measured check first, using the same inputs as the script. | Identical pass/fail results, findings, line numbers, exclusions and nested-example behavior. Show the gain on the entire command. |
| 2. Complete configuration parity | Move remaining checks in measured order. Keep all 19 checks for both `check` and `todo`. Keep the fill list, step grouping and binding queries intact. | Compare clean and broken inputs across every registry scope, including _cross_target. Exercise missing files, stale locks and product overrides. |
| 3. Move repository gates | Start with read-only module checks. Migrate manifests, then language-specific boundary rules, then rename checks and finally approved edits. | Replay the shell self-tests, Python repository tests and every allowed and forbidden dependency edge. Verify filenames, comments, strings, barrels, platform exceptions and rollback. |
| 4. Reuse work between requests | Add bounded reuse in the running MCP process only after cold runs agree. Recompute dependent rules when inputs change. | Warm results equal a fresh uncached run after changes, deletions, renames, branch switches, pin updates and edits to reference examples. |
| 5. Switch defaults | Enable native checks for stack versions with proven parity. Document each supported version and fallback. | A release candidate passes the complete gate suite and the performance criteria below. Verify the installed binary and MCP capabilities on a disposable consumer. |

## Prevent architecture drift

Keep the four-layer dependency matrix in `scripts/tests/test_declaration_lexer.py`. It covers all 12 directed, distinct-layer pairs in seven Rust roots, the TypeScript SDK and the Wasm Worker. Application can use domain. Infrastructure can use domain and application. Presentation can use application. The TypeScript SDK calls its public layer `api`. Test composition roots, shared capabilities, SDK bindings, hosts, UI projects, and test-only code separately using their own rules. The matrix cannot substitute for those checks.

Use the same verified stack root, tracked file semantics, symlink rules, command limits and offline policy for both engines. Keep cross-repository contracts, generated artifacts and upstream compatibility checks independent of the source cache. A changed pin, invalidated snapshot, interrupted read or failed worker must never yield a cached pass.

## Proposed release criteria and rollback

1. Compare engines on identical snapshots using at least 10 alternating cold runs and 30 warm calls per workload on the same machine. Report median, p95, peak resident memory, CPU time and subprocess count. Run one-worker and bounded-worker variants. Record toolchain, revision, target set and cache state.
2. Require zero unexplained result differences. Include deliberate rule violations, cancellation, incomplete input, concurrent requests and a mid-run file change. Compare full diagnostics before truncation. Exercise changes in a disposable repository.
3. Aim for at least 2× faster median full checks and 5× faster repeated checks with unchanged inputs. Investigate any p95 latency or peak memory regression over 10%. Treat these as proposed targets until measured.
4. During development, compare both engines in CI. Once a native rule is authoritative, propagate its failures. Never retry a failed check under a different engine to obtain a pass. For unsupported stack versions use the existing sealed script path from the start.
5. Roll back by restoring the previous engine selection for the affected stack release and invalidating native caches. Preserve pins and lockfiles. Keep the scripts available for older consumers until a deliberate compatibility decision retires them.
