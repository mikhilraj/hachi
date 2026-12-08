# hachi

**Multi-platform Hexagonal DDD code-generation stack, mechanical validators, CLI, and scoped MCP server (`v0.10.0`).**

Created and maintained by **Rusty**.

`hachi` is a single versioned architectural source of truth for multi-target software products. It unifies cross-target wire/security/error contracts, per-platform design rules, folder/code/comment structures, compliance checklists, mechanical boundary and naming gates, a standalone Rust CLI (`hachi`), a target-scoped stdio MCP server (`hachi mcp`), reusable coding-agent instructions, starter templates, and a checked reference product ([`examples/library/`](examples/library/)).

Consumer repositories pin a release via `.code-generation-config/hachi.toml` (backed by a shared read-only versioned local cache) or vendor the stack as a pinned `git subtree`. Every target rule, code skeleton, and comment template reads the product's own configuration (`config/` and `product/`) and is gated mechanically before review.

---

## Target Coverage

**16 generated target folders** (`_cross_target` arbiter + 15 target platforms) totaling **4,606** files across the stack targets and **4,649** TOML files repository-wide:

| Target | Files | Generated Workspace | Scope |
|---|---:|---|---|
| [`_cross_target`](_cross_target/) | 34 | `contracts/` | Cross-target arbiter: target registry, wire/error-code/C-ABI/UniFFI contracts, naming, observability, security, comment rendering |
| [`rust-backend`](rust-backend/) | 782 | `backend/` | Axum 4-layer DDD server (`domain`, `application`, `infrastructure`, `presentation`), layered shared capabilities, `xtask` |
| [`rust-sdk`](rust-sdk/) | 614 | `sdk/` | On-device Rust core library, UniFFI + C ABI + `wasm-bindgen` exports, SQLite/HTTP/crypto capabilities, `xtask` |
| [`kotlin-sdk`](kotlin-sdk/) | 493 | `android/sdk/` | Android Kotlin library wrapping the Rust core (`runtime`, `kernel`, layered modules, FFI bridge, test fixtures) |
| [`kotlin-app`](kotlin-app/) | 254 | `android/app/`, `android/feature/`, `android/core/`, `android/baselineprofile/` | Jetpack Compose Android application |
| [`c-lib`](c-lib/) | 176 | `c/` | C header (`#include`), C/C++ ABI verification suites, and examples |
| [`python-worker`](python-worker/) | 72 | `workers/` | Backend-owned Python media worker behind the internal worker contract |
| [`react-web`](react-web/) | 296 | `web/` | React + TypeScript web workspace |
| [`graphics`](graphics/) | 144 | `graphics/`, `android/graphics/` | Optional heavy-graphics native runtime, shaders, and Android graphics bridge |
| [`swift-sdk`](swift-sdk/) | 451 | `ios/swift-sdk/` | Swift package wrapping the Rust core for Apple platforms |
| [`swift-app`](swift-app/) | 302 | `ios/swift-app/` | SwiftUI iOS application |
| [`browser-extension`](browser-extension/) | 149 | `web/extensions/browser-extension/` | Manifest V3 browser extension |
| [`desktop`](desktop/) | 137 | `desktop/` | Tauri 2 desktop shell |
| [`macos-app`](macos-app/) | 287 | `macos/macos-app/` | SwiftUI macOS application |
| [`watchos-app`](watchos-app/) | 198 | `ios/watchos-app/` | SwiftUI watchOS companion application |
| [`wear-app`](wear-app/) | 217 | `android/wear/` | Compose for Wear OS companion application |

See [`_blueprints/structures/README.md`](_blueprints/structures/README.md) for the complete per-target breakdown and monorepo layout map.

---

## Quick Start

### 1. Install the `hachi` CLI

Requires **Rust >= 1.89** (`cargo` 2024 edition) and **Python >= 3.11** (only needed for `hachi check`, `hachi upgrade`, and `hachi_run_gates` `check`/`todo`):

```sh
cargo install --git https://github.com/mikhilraj/hachi.git --locked hachi
```

Verify the binary:

```sh
hachi --version
```

### 2. Initialize and Fill a Consumer Repository

Inside an application repository:

```sh
git init
git commit --allow-empty -m "chore: start the app repository"
hachi init --version v0.10.0
```

This caches the pinned stack release in `${XDG_CACHE_HOME:-~/.cache}/hachi/<version>-<hash>/stack/`, copies starter templates into `.code-generation-config/config/` and `.code-generation-config/product/`, and writes `.code-generation-config/hachi.toml`.

Work through the guided onboarding checklist until zero `[fill]` markers remain:

```sh
hachi check --todo
```

Stage all changes and run all four mechanical gates:

```sh
git add -A
hachi check
hachi module-files
hachi boundaries
hachi rename --check
```

To fetch, verify offline, or upgrade pins later:

```sh
hachi fetch
hachi upgrade --version <tag>
```

### 3. Register the Scoped MCP Server & Agent Skill

`hachi mcp` exposes a scoped stdio Model Context Protocol server (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`) that restricts queries to a project's `product/product.toml [targets] active` (plus `_cross_target`) rather than pulling unrelated platforms into context:

- **MCP tools**: `hachi_project_context`, `hachi_list_rules`, `hachi_get_rule`, `hachi_get_folder_structure`, `hachi_get_template`, `hachi_get_compliance_checklist`, and `hachi_run_gates`.
- **Client setup guides** (Claude Code, Antigravity `agy`, Codex, Cursor): [`skills/hachi/mcp-setup.md`](skills/hachi/mcp-setup.md)
- **Reusable coding-agent skill**: [`skills/hachi/SKILL.md`](skills/hachi/SKILL.md)

Legacy `git subtree` setups under `.code-generation-config/stack/` remain supported alongside `hachi.toml`; see [`STACK.md`](STACK.md) for both workflows.

---

## Interactive Structure Explorer & Documentation

- **Stack Architecture & Rules**: [`STACK.md`](STACK.md)
- **Interactive Structure Explorer**: [`_blueprints/structures/explorer.html`](_blueprints/structures/explorer.html) and [`_blueprints/structures/index.html`](_blueprints/structures/index.html) (generated maps: [`_blueprints/structures/README.md`](_blueprints/structures/README.md))
- **Design Decisions Ledger**: [`_blueprints/DECISIONS.md`](_blueprints/DECISIONS.md)
- **Generation Overview**: [`_blueprints/GENERATION.md`](_blueprints/GENERATION.md)
- **Bootstrap Templates & Onboarding Order**: [`templates/`](templates/) (`templates/onboarding.toml`)
- **Checked Example Product**: [`examples/library/`](examples/library/)

---

## Repository Layout

| Path | Purpose |
|---|---|
| `_cross_target/` | Arbiter rules shared across two or more targets, target registry, contract layouts, comment schemas |
| `rust-backend/`, `rust-sdk/`, `kotlin-sdk/`, `kotlin-app/`, `c-lib/`, `python-worker/`, `react-web/`, `graphics/`, `swift-sdk/`, `swift-app/`, `browser-extension/`, `desktop/`, `macos-app/`, `watchos-app/`, `wear-app/` | Per-target `folder-structures/`, `design-rules/`, `code-structures/`, `comment-structures/`, and `compliance-test-prompts-for-llm-agent/` |
| `cli/` | Standalone Rust `hachi` binary (`init`, `fetch`, `check`, `boundaries`, `module-files`, `rename`, `upgrade`, `mcp`) |
| `scripts/` | `check_config.py` (19 stack/product consistency & declaration checks), structure map generators, migration utilities, `declarations_allow.toml` |
| `repo-scripts/` | Mechanical shell gates (`check_boundaries.sh`, `check_module_files.sh`, `rename.sh`) invoked directly or via `hachi` |
| `skills/` | Reusable coding-agent skill (`skills/hachi/SKILL.md`) and MCP client registration guide (`skills/hachi/mcp-setup.md`) |
| `templates/` | Starter `config/` and `product/` skeletons plus `onboarding.toml` fill order |
| `examples/` | Checked example product (`examples/library/`) validated on every `check_config.py` run |
| `_blueprints/` | Generation specifications, architectural decision records (`DECISIONS.md`), and generated structure explorers |

---

## Local Stack Validation

When working inside a clone of this repository:

```sh
# 1. Run all 19 stack, template, cross-reference, mirror, and declaration checks
PYTHONDONTWRITEBYTECODE=1 python3 scripts/check_config.py --stack-root . --app-root examples/library

# 2. Run the boundary-checker self-test suite (HACHI_STACK_ROOT=. points it at this clone's
#    stack tables) and the module-file check
HACHI_STACK_ROOT=. bash repo-scripts/check_boundaries.sh --self-test
bash repo-scripts/check_module_files.sh

# 3. Run the hachi CLI & scoped MCP server unit/integration test suite
cargo test --manifest-path cli/Cargo.toml
```

For testing uncommitted local stack changes against a separate consumer repository without creating a tag, set `HACHI_LOCAL_PATH=/path/to/hachi` (see [`skills/hachi/mcp-setup.md`](skills/hachi/mcp-setup.md)).

---

## License & Attribution

`hachi` is licensed under the **Apache License, Version 2.0** ([`LICENSE`](LICENSE)), accompanied by [`NOTICE`](NOTICE):

- **Personal & commercial use permitted**: Free to use in personal, open-source, and commercial projects.
- **Forks & derivatives permitted with multi-level attribution**: Under Apache-2.0 §4(b) and §4(d), every fork and every downstream level of derivative work (direct forks, forks of forks, and further derivatives) must retain [`NOTICE`](NOTICE) intact and carry prominent notices on any modified files.
- **Attribution & documentation for projects built with `hachi`**: Applications, tools, and services built with or generated from `hachi` should credit `hachi` by **Rusty** (`https://github.com/mikhilraj/hachi`) and document its use in their README, documentation, and third-party / About notices.
