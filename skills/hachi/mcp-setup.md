# Installing `hachi` and registering `hachi mcp`

## 1. Install the `hachi` binary

Use Git and Rust 1.89 or newer. Resolve a single revision for the CLI and the stack, then save the full hash with your build instructions.

```sh
repo=https://github.com/mikhilraj/hachi.git
revision=$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)
test -n "$revision" && cargo install --git "$repo" --rev "$revision" --locked hachi
```

For a local build, run these commands from a clean checkout of the same published revision.

```sh
revision=$(git rev-parse HEAD)
cargo install --path cli --locked
```

Check the installed version.

```sh
hachi --version
```

For a new consumer, run `hachi init --version "$revision"` inside its Git repository. Until a native release is tagged, plain `hachi init` selects a script-era tag. Installing the CLI leaves existing pins in place.

> **Gate prerequisites** — For a stack with the `hachi-native-v1` descriptor, the current CLI and Git run all four gates. No interpreter is needed. Released script-based pins such as `v1.4.6` can require Python 3.11+, Bash and target-specific tools. The CLI chooses the engine before launching a gate and never retries a failure with another engine. Only use a trusted stack. Reinstall the CLI and restart the MCP process when changing the server binary.

---

## 2. Register `hachi mcp` in your coding agent

Register the stdio server once per client. Pass an absolute repository path with the argument the tool advertises. Classic and graph queries reject relative repository paths and preserve whitespace. Hachi uses `.hachi/hachi.toml` by default. If `.hachi/` is absent, Hachi recognizes an existing `.code-generation-config/` directory. A vendored `stack/` in the selected directory supplies the legacy fallback when its pin is absent.

The server speaks MCP revisions `2025-11-25`, `2025-06-18`, `2025-03-26` (including that revision's JSON-RPC batches, up to 100 messages each, whose responses are written one by one into the reply array) and `2024-11-05`. Call `initialize` once to negotiate the revision and discover the `tools`, `resources` and `prompts` capabilities. Before initialization only `ping` succeeds. Supported `tools/*`, `resources/*` and `prompts/*` requests return `-32002`. A second initialization is invalid. Omit `params` or send an object. Explicit null is invalid (`-32602`). The single-page `tools/list` and `prompts/list` reject cursors.

### Tool and prompt discovery

Call `tools/list` after initialization for the installed tool names, argument schemas and annotations. Use the following guide to choose the repository argument.

| Arguments | Tools |
|---|---|
| `repo_path` | `hachi_project_context` for discovery, `hachi_list_rules` and `hachi_get_rule` for rules, `hachi_get_folder_structure` and `hachi_get_template` for layouts, `hachi_get_compliance_checklist` for checks and `hachi_run_gates` for supervised checks |
| `repo_dir` | Graph queries such as `hachi_task_pack` and `hachi_expand_sections`, plus audits, trace, previews, plan application, export and commit checks. Supply the absolute root explicitly when the server runs elsewhere. |
| `workflow`, `scope`, optional `repo_dir` | `hachi_workflow_start` creates a RAM-only session. The directory defaults to the server working directory. |
| `token`, `event`, optional `inputs` | `hachi_workflow_step` handles `inspect`, `submit`, `verify`, `refresh` or `status`. Only `verify` can complete a session. |

Every tool except `hachi_workflow_start` and `hachi_workflow_step` accepts `guide: true` for a suggested start or a session `token` for additive `guidance`. Omit both for the original response. Workflow tools use a local stack or cached pin and never run scripts or write files. A connection retains the 64 most recently used sessions. Tokens expire on eviction or disconnect.

For workflow calls, parse the `hachi.agent/v1` JSON envelope from `content[0].text`. It carries the token, snapshot ID, contract fingerprint, workflow, scope, phase, status, facts with provenance, obligations, typed blanks, next step, error code and byte budget. Submit answers by blank ID. Use `refresh` on `STALE_CONTRACT` and recheck the obligations. To change the comparison for a diff workflow, supply the new `base_ref` on `refresh`. Graph queries and workflow calls support `max_bytes` from 1,024 to 65,536 (default 16,384). On `2025-06-18` and `2025-11-25`, successful calls to tools advertising `outputSchema` also return matching `structuredContent`.

Choose a name from `prompts/list` and call `prompts/get` with `name` and optional string-valued `arguments`. Every prompt accepts `repo_dir`. Use `hachi_model_product` for contracts (optional `goal`), `hachi_implement_feature` for scaffolding and a task pack (required `feature`, optional `target`), `hachi_add_module` for a module (required `module` and `target`) or `hachi_review_changes` for a diff (optional `base_ref`).

### Query limits

The six classic query tools gather at most 8 MiB of text per call, including file contents, entry names, identifiers and warnings. Each file is limited to 2 MiB. The server limits each serialized response line to 16 MiB, including JSON escaping and any batch. If a query exceeds a limit, narrow it with a filter such as `category`.

Workflow starts, steps and calls with a session token check live evidence. For artifact and diff scopes, full file hashes cover up to 2 MiB per file and 8 MiB per call. Files over either limit contribute their size, modification time and Unix executable bit, plus up to 64 KiB from each end. Samples share a separate 8 MiB cap per call. If a sample exceeds the remaining budget, only metadata is used. Edits outside the sampled bytes can go undetected when metadata stays the same.

Diff checks follow changed submodules and untracked Git repositories up to eight levels deep, sharing both budgets across all paths. If a deeper checkout is encountered or nested Git inspection fails, the diff facts warn you and verification cannot complete. Resolve the issue, then refresh and verify again. Git commands have separate time and output limits.

The classic queries read regular files under the stack and the selected configuration directory through directory handles. Each component must be a plain file name. Symlinks and Windows reparse points are refused. On Unix, the server checks the file type before opening and again on the open descriptor. If a device or FIFO replaces a regular file between checks, the server can open it without blocking and will skip reading it. Listings omit names that fail the component check. Diff workflows retain such names and available Git index entries and flag the skipped content in the diff facts.

Check `annotations.readOnlyHint` in `tools/list`. Preview changes before granting `approve: true` to `hachi_apply_plan` or `hachi_export_clean`. `hachi_run_gates` launches supervised checks with the server's permissions. On script-era pins this can include repository code. An MCP client may ask for approval before running it.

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
| `HACHI_PYTHON=/path/to/python3.12` | Selects Python 3.11+ for a script-based configuration check. Native checks ignore it. A relative path such as `.venv/bin/python` is resolved against the directory `hachi` starts in. |
| `HACHI_GATE_TIMEOUT_SECS` | Overrides the timeout in seconds for mechanical gate subprocesses (default `600` for `check` and `todo`, `120` for binding queries and other gates, max `86400`). A gate that times out fails with exit code `124`. On Unix (Linux, macOS) a gate runs in its own process group, which is killed as a whole at the timeout and also when `hachi` itself receives `SIGINT`, `SIGTERM` or `SIGHUP` (`hachi` then reaps the gate and exits with that signal; a signal that arrives while `hachi` is already collecting a gate that finished or timed out takes effect as soon as that gate has been reaped, so `hachi` never ends with its gate unreaped). On other platforms only the gate's direct process is stopped, and only at the timeout: processes it started are not terminated and may keep running. Output they write within about 200 ms after the timeout (while `hachi` drains the pipes) may still be captured; later output is not. A background reader that `hachi` left blocked on a pipe such a process keeps open ends only when the pipe closes or the process next writes to it, so a quiet descendant can keep that reader, and the pipe, alive for as long as it runs. |
| `HACHI_GIT_TIMEOUT_SECS` | Overrides the timeout in seconds for `git` subprocesses: cache fetch/clone/export and work-tree scope validation default to `120`. The native file listing defaults to `30` and also respects the remaining gate time. The maximum is `86400`. |

Two rules hold in every mode:

- **No credentials in the pin**: `[hachi] repo` must not embed credentials (`https://user:token@host/...` and `file://user@host/...` are rejected and never echoed). An `http(s)://`, `ssh://` or `git://` URL, or an SCP-style remote, must not carry a query string or fragment (where signed URLs keep their tokens), nor a `?`, `#` or second `@` before the first `/` of its path, which git would read as part of a user name and password (`ssh://user:22?x@host/repo.git`). Output and diagnostics show a repository URL only with any user name, query and fragment masked, and never print the values of a malformed `hachi.toml`. Authenticate a private stack repository through a git credential helper or an SSH key.
- **Gates inspect the repository they were pointed at**: gates run from the root of the repository that `--repo-dir` / `repo_path` resolves to, without the caller's `GIT_DIR`, `GIT_WORK_TREE` or `GIT_INDEX_FILE`, so running `hachi` from a git hook of another repository cannot redirect them. The repository gates (`boundaries`, `module-files`, `rename --check`) scan every tracked file of the git work tree, so they run only when `git rev-parse --show-toplevel` succeeds and names the project root itself: a project configured in a subdirectory of a larger repository gets a gate scope error instead of a scan of its sibling projects, and so does a project that is not in a git work tree at all (run `git init` there first).

### CI caching example (GitHub Actions)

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
