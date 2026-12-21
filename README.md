<p align="center">
  <img src="_blueprints/hachi-banner.svg" alt="hachi — Multi-platform Hexagonal DDD stack, scoped MCP server, and mechanical gates" width="840">
</p>

<div align="center">

# hachi

**Multi-platform Hexagonal DDD code-generation stack, target-scoped MCP server, and mechanical architecture gates.**

Created and maintained by **Rusty**.

[![Release v1.4.6](https://img.shields.io/badge/release-v1.4.6%20LTS-111827?style=flat-square)](https://github.com/mikhilraj/hachi/releases/tag/v1.4.6)
[![License Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-2563eb?style=flat-square)](LICENSE)
[![Notice Apache 2.0 §4](https://img.shields.io/badge/NOTICE-Apache%202.0%20%C2%A74-4f46e5?style=flat-square)](NOTICE)
[![Rust >= 1.89](https://img.shields.io/badge/rust-%3E%3D%201.89-dea584?style=flat-square)](cli/Cargo.toml)
[![28 Targets](https://img.shields.io/badge/targets-28-059669?style=flat-square)](#supported-targets)
[![MCP 2025-11-25](https://img.shields.io/badge/MCP-2025--11--25-7c3aed?style=flat-square)](#connect-your-coding-agent-hachi-mcp)

[Why `hachi`](#-why-hachi) · [How It Works](#-how-it-works) · [Quick Start](#-quick-start) · [MCP Setup](#connect-your-coding-agent-hachi-mcp) · [Targets](#supported-targets) · [Docs](#documentation--explorers) · [License](#license--attribution)

</div>

---

## ◆ Why `hachi`?

> [!IMPORTANT]
> **One versioned source of truth across 28 targets.** Consumer repos pin a stack release in `.hachi/hachi.toml`, query only active targets via `hachi mcp`, enforce architecture and contract gates, and export zero-trace OSS repositories with `hachi export`.

- **Versioned architectural source of truth** — Consumer repositories pin a stack release in `.hachi/hachi.toml` (backed by a shared, read-only local cache) or vendor it via `git subtree`, keeping `config/` and `product/` cleanly separated from stack upgrades.
- **Target-scoped MCP context** — Instead of loading every platform rule into an agent's context window, `hachi mcp` filters rules, templates, folder maps, and checklists strictly to `product/product.toml [targets] active` (plus `_cross_target`).
- **Unified cross-target contracts** — `_cross_target/` acts as the single arbiter for wire schemas, error codes, C ABI / UniFFI boundaries, naming, observability, security, commit guidelines, and OSS/README hygiene across [registered targets](#supported-targets).
- **Four mechanical gates** — Architecture drift is blocked before review by deterministic checks across configuration consistency (`hachi check`), dependency boundaries (`hachi boundaries`), module-file hygiene (`hachi module-files`), and project naming (`hachi rename --check`).
- **Zero-trace OSS publishing** — `hachi_scaffold(kind="oss")` previews a README, SVG banner, CI workflow, Apache-2.0 license and §4 `NOTICE`. `hachi export --git-init` strips `.hachi/` and inline markers, validates `oss_hygiene`, and initializes clean Conventional Commit releases.

---

## ◆ How It Works

### ▸ Architecture & Gate Loop

```mermaid
flowchart LR
    S["hachi Release<br/>(28 Targets incl. _cross_target)"] --> C["Shared Cache<br/>(~/.cache/hachi)"]
    C --> P["Consumer Repo<br/>(.hachi/hachi.toml + product.toml)"]
    P --> M["hachi mcp<br/>(29 Scoped Tools)"]
    M --> A["Coding Agents<br/>(Claude · Codex · Cursor · DSH · agy)"]
    A --> G["4 Mechanical Gates<br/>(check · boundaries · module-files · rename)"]
    G --> E["hachi export<br/>(Zero-Trace OSS + Hygiene)"]
```

### ▸ Agent-to-Release Workflow

```mermaid
sequenceDiagram
    autonumber
    participant Agent as Coding Agent
    participant MCP as hachi mcp (stdio)
    participant Repo as Consumer Repo
    participant OSS as Clean OSS Export

    Agent->>MCP: hachi_task_pack / hachi_get_rule (active targets only)
    MCP-->>Agent: Scoped rules, contracts, templates & checks
    Agent->>MCP: hachi_scaffold(repo_dir, kind="oss")
    MCP-->>Agent: Preview release files for review
    Agent->>MCP: hachi_apply_plan(repo_dir, plan, approve=true)
    MCP->>Repo: Write approved README, SVG banner, NOTICE & other release files
    Agent->>MCP: hachi_run_gates + hachi_check_commits
    MCP-->>Agent: 4 mechanical gates + Conventional Commits PASS
    Agent->>MCP: hachi_export_clean(repo_dir, output_dir, git_init=true, tag="v0.1.0")
    MCP-->>Agent: Preview files, removed markers & remaining traces
    Agent->>MCP: Repeat hachi_export_clean with approve=true after review
    MCP->>OSS: Strip .hachi/ & markers · verify oss_hygiene · feat: release v0.1.0
```

---

## ◆ Quick Start

### ▸ 1. Install the `hachi` CLI

Install **Git** and **Rust 1.89 or newer** to build from source. Use the same reviewed commit for the CLI and the stack. The commands below select the current main revision once. Keep its full hash if you want to reproduce the build.

```sh
repo=https://github.com/mikhilraj/hachi.git
revision=$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)
test -n "$revision" && cargo install --git "$repo" --rev "$revision" --locked hachi
hachi --version
```

### ▸ 2. Initialize and Verify a Consumer Repository

Inside a product repository:

```sh
git init
git commit --allow-empty -m "chore: start the app repository"
hachi init --version "$revision"
```

The native stack declares `hachi-native-v1` in [repo-scripts/gates.toml](repo-scripts/gates.toml). The four gates use Rust and Git. Each supported product language still needs its own build tools. Older pins, including `v1.4.6`, contain scripts and may need Python 3.11+ and Bash. Until a native release is tagged, supply the full revision explicitly. Installing the CLI alone preserves existing pins.

`hachi init` caches the pinned stack revision in `${XDG_CACHE_HOME:-~/.cache}/hachi/<version>-<hash>/stack/`, copies starter skeletons into `.hachi/config/` and `.hachi/product/`, and writes `.hachi/hachi.toml`.

Starting with CLI 1.1, existing repositories keep `.code-generation-config/` automatically. If both directories exist, `.hachi/` takes precedence. Stack rules can use either spelling for root-anchored references.

Work through the guided onboarding checklist until zero `[fill]` markers remain:

```sh
hachi check --todo
```

Stage your files and run all four mechanical gates:

```sh
git add -A
hachi check
hachi boundaries
hachi module-files
hachi rename --check
```

Manage pinned stack versions later with:

```sh
hachi fetch
hachi upgrade <tag>
```

> [!TIP]
> Ready to publish? Preview the export with `hachi export --output ../public --git-init --tag v0.1.0 --dry-run`. Review `remaining_traces` and `oss_hygiene`, then omit `--dry-run` to write the repository and tag its initial commit.

<a id="connect-your-coding-agent-hachi-mcp"></a>

### ▸ 3. Connect Your Coding Agent (`hachi mcp`)

Register `hachi mcp` once per client. Use an absolute `repo_path` for classic queries and gates. Graph queries, previews, audits, exports, commit checks and workflow starts use `repo_dir`. Pass the returned `token` for workflow steps. Check `tools/list` for the arguments each tool accepts.

```sh
# Claude Code (user scope, or use `-s project` for team .mcp.json)
claude mcp add -s user hachi -- hachi mcp

# Codex
codex mcp add hachi -- hachi mcp

# Antigravity (agy)
agy mcp add hachi -- hachi mcp
```

**After an upgrade**, check `hachi --version` for the installed CLI. Restart the Hachi
MCP server in each open client so it loads the new executable. In Antigravity, open
`/mcp` and restart `hachi`. Then call `hachi_project_context` with the consumer's
absolute `repo_path` and check `pinned_version`. Each repository keeps its own stack
version until you run `hachi upgrade <tag>` there.

Or edit your agent's MCP config file directly:

- **Cursor**: `~/.cursor/mcp.json` (user) or `.cursor/mcp.json` (project)
- **Claude Code**: `.mcp.json` (project) or `~/.claude.json` (user)
- **Antigravity (`agy`)**: `~/.gemini/config/mcp_config.json` (global)
- **Other stdio MCP clients** (Windsurf, Claude Desktop, Cline, etc.): merge the `"hachi"` entry into the client's `mcpServers` JSON config

```json
{
  "mcpServers": {
    "hachi": {
      "command": "hachi",
      "args": ["mcp"]
    }
  }
}
```

<details>
<summary><strong>File config for VS Code (<code>.vscode/mcp.json</code>) &amp; Codex (<code>~/.codex/config.toml</code>)</strong></summary>

For **VS Code**, add `.vscode/mcp.json`:

```json
{
  "servers": {
    "hachi": {
      "type": "stdio",
      "command": "hachi",
      "args": ["mcp"]
    }
  }
}
```

For **Codex**, add to `~/.codex/config.toml` (or `.codex/config.toml`):

```toml
[mcp_servers.hachi]
command = "hachi"
args = ["mcp"]
```

</details>

<details>
<summary><strong>MCP tools &amp; protocol details (29 tools)</strong></summary>

`hachi mcp` speaks stdio JSON-RPC 2.0 across MCP revisions `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05` and exposes 29 tools.

| Tool | Read-Only | Purpose |
|---|---|---|
| `hachi_project_context` | Yes | Pinned stack version, resolution mode, active targets, reading order, project identity and module manifest summaries |
| `hachi_list_rules` | Yes | Lists active rules including applicable `_cross_target` rules. Filter by target, category or text and page the results. |
| `hachi_get_rule` | Yes | Returns the selected design rule's full specification (stack or product override), precedence notes and inner-scope exclusions |
| `hachi_get_folder_structure` | Yes | Reads generated workspace folder specs |
| `hachi_get_template` | Yes | Reads code-structure and comment-structure templates |
| `hachi_get_compliance_checklist` | Yes | Reads compliance prompt checklists for active targets |
| `hachi_task_pack` | Yes | Ranks rules, templates, checks, and contracts for a task |
| `hachi_expand_sections` | Yes | Expands selected rule sections from a task pack using their section IDs and optional snapshot |
| `hachi_check_file` | Yes | Checks ownership, layer, and applicable guidance for an existing or proposed relative path |
| `hachi_review_diff` | Yes | Reviews staged, unstaged, and untracked files or compares `base_ref...HEAD` |
| `hachi_impact` | Yes | Traces declared and advisory dependencies from paths, a contract, a rule, or a target |
| `hachi_run_gates` | No | Runs `todo`, `check`, `boundaries`, `module-files`, `rename-check`, `contracts-verify`, or `contracts-drift` against `repo_path` |
| `hachi_workflow_start` | Stateful | Opens a repository, target, module, artifact or diff workflow in memory |
| `hachi_workflow_step` | Stateful | Inspects live evidence, accepts answers, verifies obligations, refreshes a stale session or reports status |
| `hachi_resolve_contract` | Yes | Resolves canonical ownership, producers/consumers, missing bindings, and conflicts across product contracts |
| `hachi_inspect_artifacts` | Yes | Inspects source symbols, signatures, and comment-schema bindings across active targets |
| `hachi_finalize_product` | Yes | Validates cross-target `product/contracts/*.toml` bindings & owners and previews TOML finalisation patches |
| `hachi_scaffold` | Yes | Previews repository release files (`kind: "oss"`), layouts, modules, features, layers and artifacts |
| `hachi_render_artifact` | Yes | Previews one `skeleton`, `stub`, or `complete` artifact. For native Goose targets, request the declared `main.build` or `sdk.build` from the same entry template in a separate preview. |
| `hachi_docs` | Yes | Runs comment-schema lookup, rendering, signature-vs-doc drift audit, and repair-preview |
| `hachi_audit` | Yes | Audits structural, contract, override, documentation, and stack-upgrade drift (`json` or `sarif`) |
| `hachi_trace` | Yes | Bidirectional source-aware traceability across contracts, rules, modules, features, files, and symbols |
| `hachi_apply_plan` | No | Applies an explicitly approved preview change plan with path containment, SHA-256 preconditions, and rollback |
| `hachi_export_clean` | No | Previews files, removed markers and remaining traces. Only `approve: true` writes to an absolute `output_dir` outside `repo_dir`. |
| `hachi_check_commits` | Yes | Shows local guidelines or validates a message or Git history with the same rules as `hachi check-commits` |
| `hachi_blocks_search` | Yes | Checks workspace-local owners first, then searches the pre-indexed building-block catalog under a strict byte budget |
| `hachi_blocks_show` | Yes | Inspects one building block's full manifest, availability, target slots, provenance and digest counts |
| `hachi_blocks_install` | Yes | Previews a verified `hachi.change_plan/v1` for adopting a building block (apply exclusively via `hachi_apply_plan`) |
| `hachi_blocks_verify` | Yes | Verifies `.hachi/blocks.lock.toml` file hashes, catalog digest integrity, local edit drift and live Cargo/owner wiring |

### Prepare a release

Call `hachi_scaffold` with `{"repo_dir":"/work/app","kind":"oss"}` to preview a root README, contribution guide, security policy, CI workflow, Apache-2.0 license and NOTICE. For MIT, add `"license":"MIT"`. The MIT plan omits NOTICE and leaves any existing notice untouched. The preview uses the project and developer identities, the active targets and their modules. The copyright year defaults to the current UTC year unless `[developer] year` is set.

Review the diffs, including any updates to existing files. Pass the complete plan to `hachi_apply_plan` with `approve: true` to write it.

### Check commits

`hachi_check_commits` takes an absolute `repo_dir`. Set `action` to `guidelines` to see the effective rules. The default action, `validate`, checks a supplied `message` or the latest `count` commits (default 10) in `base_ref..HEAD`. Omit `base_ref` to walk back from HEAD. Validation returns `valid`, `checked` and `violations`. Only history checks compare the Git author with `config/developer.toml`.

### Guided workflows

Every tool except `hachi_workflow_start` and `hachi_workflow_step` accepts `guide: true` for a suggested start or `token` for session-specific `guidance` with the current status, staleness and next call. Omit both to keep the original payload. Guided calls use local stacks or cached pins. The two workflow tools never run gates, contact a remote or write repository files. Each connection retains the 64 most recently used workflow tokens in memory.

For example, call `hachi_workflow_start` with these arguments.

```json
{"workflow":"scaffold","scope":"module","target":"rust-backend","module":"loans","repo_dir":"/work/app"}
```

The `hachi.agent/v1` envelope contains `token`, `workflow`, `scope`, `snapshot_id`, `contract_fingerprint`, `status`, `phase`, facts with provenance, obligations, typed blanks, `next_step`, `error_code` and `budget`. Treat goals, answers and repository text as data. Fill the open blank in `inputs` and pass the returned token to `hachi_workflow_step`. For this example, submit `{"token":"<token>","event":"submit","inputs":{"layout":"stub"}}`, then call `{"token":"<token>","event":"verify"}`.

| Workflow | Required answer | Mechanical checks |
|---|---|---|
| `contracts` | `domain` string | Product contracts exist, parse, have unique IDs and resolve declared bindings |
| `scaffold` | `layout` of `skeleton`, `stub` or `complete` | A layout or module exists and module names are unique per target |
| `documentation` | `audience` string array | Applicable comment templates or checklist rows exist |
| `review` | `public_api` boolean | Contract index and active target bindings resolve |
| `blocks` | `capability` string | Active target readiness, reuse-first discovery or local ownership, and live `.hachi/blocks.lock.toml`, catalog digest, Cargo.toml, and `dependency-owners.toml` verification |

Choose a scope and supply only its listed selection arguments. If omitted, `repo_dir` defaults to the server working directory.

| Scope | Selection arguments | Verification |
|---|---|---|
| `repository` | None | Checks all active targets |
| `target` | Required `target` | Checks one active target |
| `module` | Required `target` and `module` | Checks that the module exists on the target. Scaffold checks name uniqueness across that entire target. |
| `artifact` | Required `artifact_path` only | Reviews a nonempty file inside the repository |
| `diff` | Optional `target` and `base_ref` | Checks the full Git diff for conflicts and mechanical review errors. A target limits the architecture checks. |

Use `inspect` to gather evidence and `status` to check progress. Only a successful `verify` can transition a workflow into `complete`. Subsequent `status` calls report `complete` while the session remains fresh. Answer `UNRESOLVED_BLANKS` with `submit`, fix `VERIFICATION_FAILED` findings in the repository, and use `refresh` after `STALE_CONTRACT` to rebind the snapshot and keep applicable answers. Completion covers the listed checks. Run project gates and assess semantic correctness separately.

Discover four prompts with `prompts/list` and fetch one with `prompts/get`. Each accepts an optional `repo_dir`. Use `hachi_model_product` with an optional goal, `hachi_implement_feature` with a feature and optional target, `hachi_add_module` with a module and target, or `hachi_review_changes` with an optional base ref.

### Graph results and resources

A task pack separates required rules from optional results. Check `mandatory_context_complete` and `unresolved_mandatory` before relying on it. Optional results may be truncated even when every required rule fits. Pass the returned section IDs and snapshot to `hachi_expand_sections` to read the full text. A complete pack still requires the listed gates.

Repositories with an existing Trakr index can receive local symbol and impact evidence. Set `HACHI_TRAKR=0` to disable it. Trakr currently omits the indexed commit, so clean worktrees get at most medium confidence. Changes in the working tree lower confidence. Architecture decisions always come from the pinned stack.

The graph tools take an absolute `repo_dir` and use a local stack or an already cached pin. Graph and workflow results default to 16,384 bytes. `budget.used_bytes` counts the exact UTF-8 JSON bytes including any guidance. Set `max_bytes` from 1,024 to 65,536 and check `budget.truncated` for omissions. File and diff reviews also flag truncation when selection limits omit guidance. They return up to 24 rules and 10 checks, with up to 8 shared rules when product targets are present. File reviews can also return up to 10 templates.

Diff reviews include source layout findings and suggested target checks in `recommended_commands`. The server never executes those suggestions. Documentation schemas include `section_min_words`, `date_format` and an example when a date is required. Stack-upgrade audits can compare cached release tags offline when no local directory or Git ref resolves.

Working-tree status preserves Git’s two columns for staged and unstaged changes. Branch reviews use Git’s name-status codes for `base_ref...HEAD` and evaluate ownership against local configuration. A `mixed_revision` warning indicates local architecture changes, configuration files skipped by Git (including sparse checkout), or a stack outside the checkout. In that case, ownership and findings may differ from a clean checkout of `HEAD`.

Bare contract references select a declared ID first, then a unique filename stem anywhere under `product/contracts/`. Use `invoice.toml` to bypass a matching declared ID. If several files share a stem, use a path such as `billing/invoice.toml` or `product/contracts/billing/invoice.toml`.

On MCP `2025-06-18` and `2025-11-25`, check `tools/list` for an `outputSchema`. Tools advertising one return the same JSON object in `structuredContent` and as text in `content` on success. Classic queries and the gate runner return text only, as do all tools on earlier revisions.

All four revisions support read-only JSON resources. Call a graph tool, then use `resources/list` to discover concrete URIs or `resources/templates/list` to see the templates. Pass a listed URI to `resources/read` and parse `contents[0].text` as JSON.

| URI template | Contents |
|---|---|
| `hachi://snapshot/{snapshot_id}/summary` | Repository, active targets, graph counts, warnings and contract names |
| `hachi://snapshot/{snapshot_id}/target/{target}` | Modules, applicable rules and templates in `_cross_target` precedence order, compliance count and declared contracts |
| `hachi://snapshot/{snapshot_id}/contract/{contract}` | Contract ID, path, producers, consumers and binding provenance |

A session watches up to two repository and stack pairs and revalidates each graph before reuse. It also keeps the eight most recently used distinct graph snapshots available as resources. Resource reads use the saved graph even if files change. Run a graph tool again to load the current files. Identical graphs share a content-based ID, and the summary shows the most recently loaded repository.

For large inventories, pass `nextCursor` back as `cursor` to get the next page. Use the listed URIs directly. Duplicate, oversized or unsafe contract IDs can have short aliases such as `~1`. The contract resource includes the original ID and path.

- Client setup, cache locks, offline mode (`HACHI_OFFLINE=1`), and security guarantees: [`skills/hachi/mcp-setup.md`](skills/hachi/mcp-setup.md)
- Reusable coding-agent workflow skill: [`skills/hachi/SKILL.md`](skills/hachi/SKILL.md)
- Legacy `git subtree` workflow (`.code-generation-config/stack/`): [`STACK.md`](STACK.md)

</details>

---

<a id="supported-targets"></a>

## ◆ Supported Targets

The **1.x LTS** series keeps the 1.x MCP workflow contract and consumer TOML
schemas backward compatible. Changes to `hachi.agent/v1` are additive. The 1.0.x track
receives security, correctness and compatibility fixes.

All **28 stack scopes** support queries, graph tools, workflows, artifact previews, documentation,
audit, trace and approved plan application. Scaffolding ranges from Cargo and Gradle wiring
to source-only generation. Some targets need product templates for rendering. See the
[capability matrix](STACK.md#target-capability-matrix) and [LTS policy](STACK.md#1x-long-term-support).

| Group | Target | Generated Workspace | Scope |
|---|---|---|---|
| **Arbiter** | [`_cross_target`](_cross_target/) | `contracts/` | Cross-target registry, wire/error/C-ABI/UniFFI contracts, naming, security, observability, comments |
| **Backend &amp; Workers** | [`rust-backend`](rust-backend/) | `backend/` | Axum 4-layer DDD server (`domain`, `application`, `infrastructure`, `presentation`), shared capabilities, `xtask` |
| | [`python-worker`](python-worker/) | `workers/` | Backend-owned Python media worker behind the internal worker contract |
| **Runtime &amp; SDK** | [`rust-runtime`](rust-runtime/) | `runtime/` | Native Rust runtime and portable domain and application crates |
| | [`wasm-runtime`](wasm-runtime/) | `wasm/` | Rust WebAssembly exports and isolated TypeScript Worker |
| | [`typescript-sdk`](typescript-sdk/) | `ts-sdk/` | Standalone SDK with an optional versioned WebAssembly dependency |
| **Native Core, C &amp; Graphics** | [`rust-sdk`](rust-sdk/) | `sdk/` | On-device Rust core library, UniFFI + C ABI + `wasm-bindgen` exports, SQLite/HTTP/crypto, `xtask` |
| | [`c-lib`](c-lib/) | `c/` | Standalone C header (`#include`), C/C++ ABI layout verification suites, and host examples |
| | [`graphics`](graphics/) | `graphics/`, `android/graphics/` | Heavy-graphics native runtime, shaders, and Android JNI graphics bridge |
| **C++23** | [`cpp-backend`](cpp-backend/) | `cpp-backend/` | Drogon server with isolated web and database adapters |
|  | [`cpp-sdk`](cpp-sdk/) | `cpp-sdk/` | Embeddable client with a public API and private adapters |
|  | [`cpp-runtime`](cpp-runtime/) | `cpp-runtime/` | Embeddable runtime with portable domain and application layers |
| **C17/C23** | [`c-backend`](c-backend/) | `c-backend/` | libh2o server with isolated web and database adapters |
|  | [`c-sdk`](c-sdk/) | `c-sdk/` | Embeddable client with a public API and private adapters |
|  | [`c-runtime`](c-runtime/) | `c-runtime/` | Embeddable runtime with portable domain and application layers |
| **Goose** | [`goose-backend`](goose-backend/) | `goose-backend/` | Backend with native web, JSON and database adapters |
| | [`goose-sdk`](goose-sdk/) | `goose-sdk/` | Embeddable client with a shared library entry point |
| | [`goose-runtime`](goose-runtime/) | `goose-runtime/` | Portable core with native storage and clock adapters |
| **Apple Platforms** | [`swift-sdk`](swift-sdk/) | `ios/swift-sdk/` | Swift package wrapping the Rust core for Apple platforms |
| | [`swift-app`](swift-app/) | `ios/swift-app/` | SwiftUI iOS application |
| | [`macos-app`](macos-app/) | `macos/macos-app/` | SwiftUI macOS application |
| | [`watchos-app`](watchos-app/) | `ios/watchos-app/` | SwiftUI watchOS companion application |
| **Android Platforms** | [`kotlin-sdk`](kotlin-sdk/) | `android/sdk/` | Android Kotlin SDK wrapping the Rust core (`runtime`, `kernel`, modules, FFI bridge, test fixtures) |
| | [`kotlin-app`](kotlin-app/) | `android/app/`, `android/feature/`, `android/core/`, `android/baselineprofile/` | Jetpack Compose Android application |
| | [`wear-app`](wear-app/) | `android/wear/` | Compose for Wear OS companion application |
| **Web, Extension &amp; Desktop** | [`react-web`](react-web/) | `web/` | React + TypeScript web workspace |
| | [`browser-extension`](browser-extension/) | `web/extensions/browser-extension/` | Manifest V3 browser extension |
| | [`desktop`](desktop/) | `desktop/` | Tauri 2 desktop shell |

See [the shared dependency rule and module roles](STACK.md#one-dependency-rule-across-targets) for the layers allowed on each target. The [structure index](_blueprints/structures/README.md) maps those roles to directories.

From the repository root, use the Rust workspace tools to refresh the maps, check for
stale pages, or preview the explorer at <http://127.0.0.1:8765/>. The preview reads
only registered target files and the generated maps. Restart it after adding or
removing a source file.

```sh
cargo run --locked --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --stack-root .
cargo run --locked --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --stack-root . --check
cargo run --locked --manifest-path cli/Cargo.toml -p hachi-devtools -- serve --stack-root .
```

---

<a id="documentation--explorers"></a>

## ◆ Documentation & Explorers

| Resource | Link |
|---|---|
| Stack architecture, workflow & `git subtree` guide | [`STACK.md`](STACK.md) |
| Interactive Structure Explorer (UI / HTML index) | [`_blueprints/structures/explorer.html`](_blueprints/structures/explorer.html) · [`_blueprints/structures/index.html`](_blueprints/structures/index.html) |
| Architectural Decisions Ledger | [`_blueprints/DECISIONS.md`](_blueprints/DECISIONS.md) |
| Code-Generation Specification | [`_blueprints/GENERATION.md`](_blueprints/GENERATION.md) |
| Bootstrap Templates & Onboarding Order | [`templates/`](templates/) · [`templates/onboarding.toml`](templates/onboarding.toml) |
| Checked Reference Products | [Library](examples/library/), [runtime](examples/library-runtime/), [C](examples/library-c/), [C++](examples/library-cpp/), [Goose](examples/library-goose/) |
| Coding-Agent Skill & MCP Client Setup | [`skills/hachi/SKILL.md`](skills/hachi/SKILL.md) · [`skills/hachi/mcp-setup.md`](skills/hachi/mcp-setup.md) |

---

## ◆ Reference & Maintenance

<details>
<summary><strong>Repository Layout</strong></summary>

| Path | Purpose |
|---|---|
| `_cross_target/` | Arbiter rules shared across two or more targets, target registry, contract layouts, comment schemas |
| [Registered target folders](#supported-targets) | Per-target `folder-structures/`, `design-rules/`, `code-structures/`, `comment-structures/`, and `compliance-test-prompts-for-llm-agent/` |
| `cli/` | Standalone Rust CLI and scoped MCP server. Run `hachi --help` for the current command list. |
| `scripts/` | Declaration vocabulary, target data and the boundary lexer corpus |
| `repo-scripts/gates.toml` | Versioned native gate selection shared by CLI and MCP |
| `cli/crates/` | Domain rules, application logic, infrastructure and presentation grouped by capability |
| `cli/xtask/` | Rust commands for structure maps and local preview |
| `skills/` | Reusable coding-agent skill (`skills/hachi/SKILL.md`) and MCP client registration guide (`skills/hachi/mcp-setup.md`) |
| `templates/` | Starter `config/` and `product/` skeletons plus `onboarding.toml` fill order |
| `examples/` | The library, runtime, C, C++ and Goose reference products exercised by the full configuration check |
| `_blueprints/` | Generation specifications, architectural decision records (`DECISIONS.md`), and generated structure explorers |

</details>

<details>
<summary><strong>CLI Command Reference &amp; CI Caching</strong></summary>

Both `check` and `todo` run all 19 configuration checks and allow ten minutes by default. Binding queries and other gates default to two minutes. Set `HACHI_GATE_TIMEOUT_SECS` to override either timeout.

| Command | Purpose |
|---|---|
| `hachi init [--version <tag>] [--repo <url>] [--force]` | Pin stack release in `.hachi/hachi.toml` and copy starter `config/` + `product/` templates |
| `hachi fetch [--print-sha256 \| --print-root]` | Cache and verify the pinned stack release in `${XDG_CACHE_HOME:-~/.cache}/hachi/` |
| `hachi check [--example <name>] [--todo \| --all \| --binds <target>]` | Run all 19 checks, show the onboarding list or query target bindings. Select a single named product under the pinned stack’s `examples/`. |
| `hachi expand --ids <ids>` | Read selected sections returned in a task pack |
| `hachi contracts sync --strict-pin --write-lock` | Verify pinned bundles, populate `.contracts-cache/` and create or refresh the root lock. Downgrades require explicit permission. |
| `hachi contracts verify --strict-pin` | Verify lock parity, artifact identities, upstream dependencies and compatibility |
| `hachi contracts check-drift --strict-pin` | Verify generated files against the pinned bundles |
| `hachi contracts check-compat --baseline <old.json> --current <new.json>` | Compare the two release surfaces in both directions |
| `hachi contracts check-fixtures --strict-pin --receipt <receipt.json>` | Verify that the consumer passed the applicable shared fixtures |
| `hachi check-commits [--guidelines] [--message <MSG>] [--base <REF>] [--count <N>] [--format json\|text]` | Print the guidelines or validate a proposed message or local history. Violations exit with code 1. |
| `hachi boundaries` | Verify target ownership, layer placement, dependencies and contracts in the Git worktree |
| `hachi module-files` | Enforce L-148 on tracked module files |
| `hachi rename [--check]` | `--check` verifies tracked project identity references. Without it, print a plan and exit 2. Neither form writes files. |
| `hachi upgrade <version> [--sha256 <hash>] [--no-check]` | Bump `hachi.toml` to a new stack tag/commit, print `STACK.md` upgrade notes, and run `hachi check --todo` |
| `hachi audit [--scope ...] [--from ...] [--to ...] [--format text\|json\|sarif] [--fail-on ...]` | Audit repo/local/stack-upgrade drift with CI-consumable JSON/SARIF reports and exit codes |
| `hachi blocks search [QUERY] [--target <T>] [--feature <TAG>] [--installable-only] [--max-bytes <N>]` | Check local owners first, then search the pre-indexed catalog within a strict byte cap (`--feature` matches catalog search capability tags) |
| `hachi blocks show <ID>` | Show one building block's full manifest, provenance, availability, target slots and digest counts |
| `hachi blocks install <ID> --target <T> [--mode reference\|copy] [--reference-source git-rev\|version] [--feature <CARGO_FEAT>] [--coordinate-upgrades] [--plan-sha256 <SHA256>] [--approve]` | Preview a verified `hachi.change_plan/v1` (or apply via `--approve`); `--coordinate-upgrades` atomically upgrades stale retained lock rows across roots, and `--plan-sha256` binds approval to a reviewed preview digest |
| `hachi blocks verify [--cache-dir <DIR>]` | Verify `.hachi/blocks.lock.toml` file hashes, catalog digests, local edit drift and live Cargo/owner wiring |
| `hachi export --output <DIR> [--dry-run] [--git-init] [--tag <TAG>]` | Export product files outside the repository to a new or empty directory |
| `hachi mcp` | Start the target-scoped stdio MCP JSON-RPC 2.0 server |

### Building blocks catalog & cache setup

- **Search capability tags vs. Cargo optional features & flag scope:** `hachi blocks search --feature <TAG>` (and MCP `hachi_blocks_search.features`) filters catalog metadata tags declared under `entries[].features` (for example `wall-clock`, `fixed-test-clock`, `kernel-reuse`, `http`, `uds`). `hachi blocks install --feature <NAME>` (and MCP `hachi_blocks_install.features`) enables actual Cargo features declared in the union of `[reference].optional_features` and `[reference.target_gated_features]` strictly on the requested block in `reference` mode (entries in `[reference.target_gated_features]` map a Cargo feature name to a Cargo `target.<cfg>` predicate such as `uds = "cfg(unix)"` and are emitted under `[target.<cfg>.dependencies]` on the single owning crate even when not duplicated in `optional_features`; passing Cargo `--feature` in `copy` mode is rejected, and parent `--feature` / `--reference-git-url` flags never leak onto transitive dependencies or coordinated sibling rows). `--reference-source git-rev|version` applies to the requested block AND any newly installed transitive reference dependencies, while already-installed transitive dependencies and coordinated rows preserve their locked mode, source pin, git URL, and features.
- **Local distribution cache:** Installing or verifying `copy`-mode or non-kernel port files reads verified clean-export bundles from `--cache-dir <DIR>` (or MCP `cache_dirs`), `HACHI_BLOCKS_CACHE_DIR`, or `${XDG_CACHE_HOME:-~/.cache}/hachi/catalogs/` using `<block-id>-<rev>-<first16>/` (or `<block-id>-<rev>/`, `<block-id>/`, or a direct export directory passed via `--cache-dir <export-dir>`) and checks every file against the manifest's SHA-256 tree digest before emitting a plan. Retained non-closure lock rows are verified strictly against local workspace files and active catalog metadata without reading unrelated distribution exports or network resources.
- **Single-winner catalog coherence across workspace roots & coordinated upgrades:** A block ID resolves to one winning catalog manifest (`version` and `manifest_sha256`) across all workspace roots tracked in `.hachi/blocks.lock.toml`. By default (`coordinate_upgrades = false`), retained lock entries across every root are verified against the active catalog manifest and structural workspace invariants before any writes, refusing silently widened upgrades. Pass `--coordinate-upgrades` (or MCP `coordinate_upgrades: true`) to preview one atomic `hachi.change_plan/v1` (surfacing `coordinated_lock_keys` and `plan_sha256`) that upgrades every stale retained lock row across all roots whose active catalog manifest has a strictly newer SemVer (`new > locked`), preserving each coordinated row's target, workspace root, mode, features, and source pin while still refusing local edits, downgrades, same-version policy drift, missing manifests, or structurally corrupted locks. Pass `--plan-sha256 <SHA256>` alongside `--approve` to bind application to the exact reviewed preview digest.

### Contract ownership

A repository without a contract descriptor or root lock uses the local workspace.
A root `contracts.lock.json` on its own selects artifact mode. A present
`.hachi/contracts.toml` with no `mode` selects the workspace and conflicts with a lock.
Hachi reads the legacy configuration directory only when `.hachi/` is absent.

For a new artifact consumer, set `mode = "artifact"` and the bundle pins in the
descriptor. Run `hachi contracts sync --strict-pin --write-lock`, review and commit
`contracts.lock.json`, then generate release files. Strict offline verification
needs the original archives in Hachi's cache. The extracted files in
`.contracts-cache/` alone are insufficient.

The OSS scaffold includes a standalone verifier for a locked consumer. From a
fresh exported checkout without `.contracts-cache/`, run
`cargo run --locked --manifest-path .github/contract-verifier/Cargo.toml`.
It needs Rust 1.85 or newer, Cargo, curl and network access. It reads the public
lock and builds its own verified cache. Export alone does not generate the verifier.

### Commit rules and clean export

```sh
hachi check-commits --guidelines
hachi check-commits --message 'fix(api): reject empty requests'
hachi check-commits --base main --count 50 --format json
```

The default policy limits the entire Conventional Commits header to 72 characters. Start the subject with a lowercase imperative verb and omit the final period. The checker scans the full message for automated co-author credits, generation notices and round labels. Add optional settings in `.hachi/config/commits.toml` (legacy `.code-generation-config/config/commits.toml`). Custom regular expressions extend the built-in checks.

```toml
[commits]
allowed_types = ["feat", "fix", "docs", "test"]
max_subject_length = 64
require_scope = true
forbidden_patterns = ['(?i)internal only']
```

Use `hachi export --output ../public --dry-run` to preview tracked and non-ignored files.
Export keeps the committed `contracts.lock.json`. It skips `.contracts-cache/` and
`.contracts-sync.tmp/` even when tracked. It also omits both config trees, Git
metadata, `target/` directories and symbolic links.

Mark intentional protocol literals with a trailing `// hachi:identity-literal` or `# hachi:identity-literal`. The rename check skips those lines and export removes the markers. A standalone marker line is removed with its line ending. Review `remaining_traces` before sharing the result. `clean_export` covers references to Hachi and its configuration. Check for secrets separately.

Omit `--dry-run` to write the tree. With `--git-init`, the export starts a new history on `main`. Use `--author-name` and `--author-email` to override the default `Project Authors <authors@example.invalid>` identity. The optional `--tag` creates an annotated tag.

**GitHub Actions offline gate example:**

```yaml
- name: Cache hachi stack
  uses: actions/cache@v4
  with:
    path: ~/.cache/hachi
    key: hachi-${{ hashFiles('.hachi/hachi.toml', '.code-generation-config/hachi.toml') }}

- name: Fetch pinned stack and run gates
  run: |
    hachi fetch
    hachi check --offline
    hachi boundaries --offline
    hachi module-files --offline
    hachi rename --check --offline
```

</details>

<details>
<summary><strong>Local Stack Validation (Contributors)</strong></summary>

The full contributor suite uses `python3` to check repaired Python examples
against the language's own parser. Installing Node.js also enables the structure
explorer's JavaScript regression test. The native gates run without either tool.

Run these commands inside a clone of this repository.

```sh
# Build the binary being tested. Run these commands in the Hachi checkout.
cargo build --manifest-path cli/Cargo.toml --locked --release -p hachi
binary="${CARGO_TARGET_DIR:-cli/target}/release/hachi"
HACHI_LOCAL_PATH="$PWD" "$binary" --offline check --example library --all
HACHI_LOCAL_PATH="$PWD" "$binary" --offline module-files

# Include real C, C++ and Goose compiler checks when their tools are present.
cargo fmt --manifest-path cli/Cargo.toml --all -- --check
cargo clippy --manifest-path cli/Cargo.toml --workspace --all-targets --locked -- -D warnings

# The standalone verifier tests build offline with an independent lockfile.
# Fetch its dependencies once on a new machine and after lockfile changes.
(
  set -eu
  src=cli/crates/catalog/infrastructure/src/compile/scaffold/contract-verifier
  verifier=$(mktemp -d)
  trap 'rm -rf "$verifier"' EXIT
  mkdir "$verifier/src"
  cp "$src/Cargo.toml.in" "$verifier/Cargo.toml"
  cp "$src/Cargo.lock.in" "$verifier/Cargo.lock"
  cp "$src/main.rs.in" "$verifier/src/main.rs"
  cargo fetch --locked --manifest-path "$verifier/Cargo.toml"
)
cargo test --manifest-path cli/Cargo.toml --workspace --locked
cargo run --locked --manifest-path cli/Cargo.toml -p hachi-devtools -- structures --stack-root . --check
```

CI pins the [Goose v2026.6 compiler](https://github.com/aardappel/goose/releases/tag/v2026.6).
Use the same compiler locally and optionally set `GOOSE_CC` to select a C compiler.
Without `GOOSE`, the suite still checks boundary rules, ownership and mirrors.
Compiler tests use offline builds and local C doubles for the host bridges. They check both
module layouts, daemon startup and shutdown, and the SDK's generated header and shared
library. Production databases and network services are outside these tests.

The Rust repository tests build temporary consumer repositories. The [performance and compatibility report](cli/RUST_PERFORMANCE_PLAN.md) explains the replay fixtures and measurements. The plain boundary check expects a consumer's root layout. Run it in an application or SDK repository with `HACHI_LOCAL_PATH=/path/to/hachi hachi boundaries --offline` to test local stack changes without a tag (see [`skills/hachi/mcp-setup.md`](skills/hachi/mcp-setup.md)).

</details>

---

<a id="license--attribution"></a>

## ◆ License & Attribution

> [!NOTE]
> **Apache License 2.0 + NOTICE** — Forks and derivative works must carry modification notices (§4(b)), retain source attribution notices (§4(c)), and include a readable copy of [`NOTICE`](NOTICE) (§4(d)).

`hachi` is licensed under the **[Apache License, Version 2.0](LICENSE)**, accompanied by **[`NOTICE`](NOTICE)**:

- **Personal & commercial use permitted** — Free to use in personal, open-source, and commercial projects.
- **Forks & derivatives permitted with attribution** — Under Apache-2.0 §4(b), §4(c) and §4(d), each Derivative Work you distribute — a direct fork or any further downstream derivative — must carry prominent notices on the files you changed, retain in its Source form all copyright, patent, trademark, and attribution notices from the Source form of the Work, excluding those notices that do not pertain to any part of your Derivative Work (§4(c) applies to the Source form of distributed Derivative Works), and include a readable copy of the attribution notices from [`NOTICE`](NOTICE) that pertain to it, in at least one of the §4(d) places: a `NOTICE` text file distributed with the work, the Source form or documentation provided with it, or a display generated by it where such third-party notices normally appear. Notices that do not pertain to any part of your Derivative Work may be omitted; the `NOTICE` file is informational and does not modify the License.
- **Attribution & documentation for projects built with `hachi`** — Applications, tools, and services built with or generated from `hachi` should credit `hachi` by **Rusty** (`https://github.com/mikhilraj/hachi`) and document its use in their README, documentation, and third-party / About notices.

---

<p align="center"><sub>hachi · Crafted by Rusty · Apache-2.0</sub></p>
