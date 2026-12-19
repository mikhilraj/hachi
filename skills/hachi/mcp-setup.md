# Installing `hachi` and registering `hachi mcp`

## 1. Install the `hachi` binary

Install the standalone Rust binary once per developer machine or CI image:

```sh
cargo install --git https://github.com/mikhilraj/hachi.git --locked hachi
```

From a local checkout of this repository:

```sh
cargo install --path cli --locked
```

Verify installation:

```sh
hachi --version
```

> **Note on Python 3.11+**: `hachi check`, `hachi upgrade` (unless `--no-check`), and `hachi mcp`'s `hachi_run_gates` (`check`/`todo`) invoke the pinned stack's `scripts/check_config.py`, auto-discovering Python 3.11+ (via `HACHI_PYTHON`, `python3.15`..`python3.11`, `/opt/homebrew/bin/python3`, `/usr/local/bin/python3`, `python3`, or `uv`). `init`, `fetch`, `module-files`, `rename`, and the ten MCP query tools run without Python. `hachi boundaries` (and `hachi_run_gates` `boundaries`) is plain shell with one exception: when the repository contains `ios/swift-sdk/Scripts/check_boundaries.py`, the gate runs that checker with the `python3` on `PATH` and reports a violation if it fails. Every gate runs with `PYTHONDONTWRITEBYTECODE=1`.

---

## 2. Register `hachi mcp` in your coding agent

Register the single stdio MCP server globally once. Repository queries and gates accept an absolute repository path — `repo_path` for the six classic query tools and `hachi_run_gates`, or `repo_dir` for the four graph tools (`hachi_task_pack`, `hachi_check_file`, `hachi_review_diff`, `hachi_impact`) — and resolves that repository's own `.code-generation-config/hachi.toml` (or legacy `.code-generation-config/stack/`). Both `repo_path` and `repo_dir` must be absolute paths and are used exactly as given (no whitespace trimming); a relative path is rejected as invalid params rather than resolved against the server's working directory.

The server speaks MCP revisions `2025-11-25`, `2025-06-18`, `2025-03-26` (including that revision's JSON-RPC batches, up to 100 messages each, whose responses are written one by one into the reply array) and `2024-11-05`. Call `initialize` once to negotiate the revision and discover the `tools`, `resources` and `prompts` capabilities. Before initialization only `ping` succeeds. Supported `tools/*`, `resources/*` and `prompts/*` requests return `-32002`. A second initialization is invalid. Omit `params` or send an object. Explicit null is invalid (`-32602`). The single-page `tools/list` and `prompts/list` reject cursors.

### Tool and prompt discovery

The server exposes 13 tools.

| Arguments | Tools |
|---|---|
| `repo_path` | `hachi_project_context` for discovery, `hachi_list_rules` and `hachi_get_rule` for rules, `hachi_get_folder_structure` and `hachi_get_template` for layouts, `hachi_get_compliance_checklist` for checks and `hachi_run_gates` for scripts |
| `repo_dir` | `hachi_task_pack` for ranked context, `hachi_check_file` for ownership, `hachi_review_diff` for changes and `hachi_impact` for dependencies |
| `workflow`, `scope`, optional `repo_dir` | `hachi_workflow_start` creates a RAM-only session. The directory defaults to the server working directory. |
| `token`, `event`, optional `inputs` | `hachi_workflow_step` handles `inspect`, `submit`, `verify`, `refresh` or `status`. Only `verify` can complete a session. |

The first 11 tools accept `guide: true` for a suggested start or a session `token` for additive `guidance`. Omit both for the original response. Workflow tools use a local stack or cached pin and never run scripts or write files. A connection retains the 64 most recently used sessions. Tokens expire on eviction or disconnect.

Parse the `hachi.agent/v1` JSON envelope from `content[0].text`. It carries the token, snapshot ID, contract fingerprint, workflow, scope, phase, status, facts with provenance, obligations, typed blanks, next step, error code and byte budget. Submit answers by blank ID. Use `refresh` on `STALE_CONTRACT` and recheck the obligations. To change the comparison for a diff workflow, supply the new `base_ref` on `refresh`. The four graph tools and both workflow tools support `max_bytes` from 1,024 to 65,536 (default 16,384). On `2025-06-18` and `2025-11-25` they also expose `outputSchema` and return matching `structuredContent`.

Choose a name from `prompts/list` and call `prompts/get` with `name` and optional string-valued `arguments`. Every prompt accepts `repo_dir`. Use `hachi_model_product` for contracts (optional `goal`), `hachi_implement_feature` for scaffolding and a task pack (required `feature`, optional `target`), `hachi_add_module` for a module (required `module` and `target`) or `hachi_review_changes` for a diff (optional `base_ref`).

### Query limits

The six classic query tools gather at most 8 MiB of text per call, including file contents, entry names, identifiers and warnings. Each file is limited to 2 MiB. The server limits each serialized response line to 16 MiB, including JSON escaping and any batch. If a query exceeds a limit, narrow it with a filter such as `category`.

Workflow starts, steps and calls with a session token check live evidence. For artifact and diff scopes, full file hashes cover up to 2 MiB per file and 8 MiB per call. Files over either limit contribute their size, modification time and Unix executable bit, plus up to 64 KiB from each end. Samples share a separate 8 MiB cap per call. If a sample exceeds the remaining budget, only metadata is used. Edits outside the sampled bytes can go undetected when metadata stays the same.

Diff checks follow changed submodules and untracked Git repositories up to eight levels deep, sharing both budgets across all paths. If a deeper checkout is encountered or nested Git inspection fails, the diff facts warn you and verification cannot complete. Resolve the issue, then refresh and verify again. Git commands have separate time and output limits.

The classic queries read regular files under the stack and `.code-generation-config/` through directory handles. Each component must be a plain file name. Symlinks and Windows reparse points are refused. On Unix, the server checks the file type before opening and again on the open descriptor. If a device or FIFO replaces a regular file between checks, the server can open it without blocking and will skip reading it. Listings omit names that fail the component check. Diff workflows retain such names and available Git index entries and flag the skipped content in the diff facts.

The ten query tools are annotated read-only. `hachi_run_gates` executes the resolved stack's gate scripts and any repository checker they call with the server's permissions, so a client may ask for approval before running it.

### Claude Code

```sh
claude mcp add -s user hachi -- hachi mcp
```

Or project-scoped (`.mcp.json`, shared with the team) inside a consumer repository:

```sh
claude mcp add -s project hachi -- hachi mcp
```

(Omitting `-s` registers `hachi` in Claude Code's local scope for the current directory only.)

### Antigravity (`agy`)

```sh
agy mcp add hachi -- hachi mcp
```

### Codex

```sh
codex mcp add hachi -- hachi mcp
```

### Cursor

Add `.cursor/mcp.json` (project-level) or `~/.cursor/mcp.json` (user-level):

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

---

## 3. Install the reusable skill (optional)

Copy or symlink `skills/hachi/` into your agent skills folder so coding agents automatically follow the scoped `hachi_*` workflow:

```sh
mkdir -p ~/.agents/skills
cp -R /path/to/hachi/skills/hachi ~/.agents/skills/hachi
```

---

## 4. Shared cache, CI, offline mode, and local stack testing

| Setting | Purpose |
|---|---|
| `XDG_CACHE_HOME` | Defaults shared cache to `$XDG_CACHE_HOME/hachi/<version>-<hash>/stack/` (fallback `~/.cache/hachi/<version>-<hash>/stack/`). |
| `HACHI_CACHE_DIR` | Overrides the cache root directly (useful for CI cache mounts). Every read, offline included, takes a shared lock in `<cache>/.locks/` and holds it until the command or tool call has finished with the cached tree. A cache mounted read-only locks through the `.locks/<key>.lock` files it was pre-warmed with (opened read-only); a cache whose lock cannot be opened or taken is an error, never read unlocked. Every file and directory of a cached entry must still be read-only: a writable one is refused offline and rebuilt online. |
| `HACHI_OFFLINE=1` or `--offline` | Fails closed if the pinned stack version is not already cached. |
| `HACHI_LOCAL_PATH=/path/to/hachi` | Bypasses the cache and points directly at a local uncommitted `hachi` checkout. |
| `HACHI_PYTHON=/path/to/python3.12` | Overrides Python 3.11+ auto-discovery for `hachi check`. A relative path such as `.venv/bin/python` is resolved against the directory `hachi` starts in. |
| `HACHI_GATE_TIMEOUT_SECS` | Overrides the timeout in seconds for mechanical gate subprocesses (default `600` for `check` and `todo`, `120` for binding queries and other gates, max `86400`). A gate that times out fails with exit code `124`. On Unix (Linux, macOS) a gate runs in its own process group, which is killed as a whole at the timeout and also when `hachi` itself receives `SIGINT`, `SIGTERM` or `SIGHUP` (`hachi` then reaps the gate and exits with that signal; a signal that arrives while `hachi` is already collecting a gate that finished or timed out takes effect as soon as that gate has been reaped, so `hachi` never ends with its gate unreaped). On other platforms only the gate's direct process is stopped, and only at the timeout: processes it started are not terminated and may keep running. Output they write within about 200 ms after the timeout (while `hachi` drains the pipes) may still be captured; later output is not. A background reader that `hachi` left blocked on a pipe such a process keeps open ends only when the pipe closes or the process next writes to it, so a quiet descendant can keep that reader, and the pipe, alive for as long as it runs. |
| `HACHI_GIT_TIMEOUT_SECS` | Overrides the timeout in seconds for `git` subprocesses: cache fetch/clone/export and the work-tree check before a shell gate (default `120`, max `86400`). |

Two rules hold in every mode:

- **No credentials in the pin**: `[hachi] repo` must not embed credentials (`https://user:token@host/...` and `file://user@host/...` are rejected and never echoed). An `http(s)://`, `ssh://` or `git://` URL, or an SCP-style remote, must not carry a query string or fragment (where signed URLs keep their tokens), nor a `?`, `#` or second `@` before the first `/` of its path, which git would read as part of a user name and password (`ssh://user:22?x@host/repo.git`). Output and diagnostics show a repository URL only with any user name, query and fragment masked, and never print the values of a malformed `hachi.toml`. Authenticate a private stack repository through a git credential helper or an SSH key.
- **Gates inspect the repository they were pointed at**: gate scripts run from the root of the repository that `--repo-dir` / `repo_path` resolves to, without the caller's `GIT_DIR`, `GIT_WORK_TREE` or `GIT_INDEX_FILE`, so running `hachi` from a git hook of another repository cannot redirect them. The shell gates (`boundaries`, `module-files`, `rename`) scan every tracked file of the git work tree, so they run only when `git rev-parse --show-toplevel` succeeds and names the project root itself: a project configured in a subdirectory of a larger repository gets a gate scope error instead of a scan of its sibling projects, and so does a project that is not in a git work tree at all (run `git init` there first).

### CI caching example (GitHub Actions)

```yaml
- name: Cache hachi stack
  uses: actions/cache@v4
  with:
    path: ~/.cache/hachi
    key: hachi-${{ hashFiles('.code-generation-config/hachi.toml') }}

- name: Fetch pinned stack and run gates
  run: |
    hachi fetch
    hachi check --offline
    hachi boundaries --offline
    hachi module-files --offline
    hachi rename --check --offline
```
