# The reusable stack

The registry has 28 active targets, including the shared `_cross_target` rules and
27 platform folders. Consumers keep their own `config/` and `product/` under `.hachi/`.
Hachi also recognizes an existing `.code-generation-config/` directory. If both exist,
`.hachi/` wins. Paths below that use the older name refer to the selected directory.
The shared stack comes from a pinned manifest or a vendored Git subtree.

## 1.x long-term support

The 1.0.x maintenance track receives security, correctness and compatibility fixes. New
capabilities belong in compatible minor releases. A breaking change requires a new major
version and migration notes. Pin a specific release and test upgrades against your product.

- **MCP.** The original 22 tools and four prompts keep their names, arguments and effects. The
  `hachi.agent/v1` workflow envelope is additive only. Existing fields keep their types and
  meanings. Clients should ignore unknown response fields and send only advertised arguments.
  Calls without `guide` or a workflow token retain their unguided response. Each MCP connection
  retains up to 64 workflow tokens. Starting another workflow at capacity evicts the least
  recently used token (LRU). Start a new workflow after eviction or reconnection. Refresh a
  retained token when its snapshot or contract becomes stale.
- **Negotiation.** All tools return text on `2024-11-05` and `2025-03-26`. On `2025-06-18` and
  `2025-11-25`, the five graph tools, compiler tools and two workflow tools also advertise
  `outputSchema` and return matching `structuredContent` on success. The six original queries
  and gate runner remain text-only. Progress requires a string or integer `_meta.progressToken`.
  Form-capable clients on the newer revisions can use the elicitation schema. Other clients,
  including URL-only clients, can read `next_questions`.
- **Consumer files.** Existing `hachi.toml` pins, `config/project.toml` identities,
  `product/product.toml` target and module declarations, and `product/contracts/*.toml`
  bindings keep their meaning. New optional fields require no migration. Unknown fields
  do not relax validation of known keys, paths, digests or ownership. Upgrades leave the
  app's identity and product files in place.

## Target capability matrix

Each row is an active registry scope. **Yes** means the operation is available for that
scope. Query includes context, rules and checklists. Graph includes task packs and impact.
Workflow includes guided target sessions. Audit covers repository, target and path selection.
Trace follows a contract across the repository, a target or a path. The longest declared
root wins, including the extension inside the web workspace.

Goose imports resolve from the entry point. The feature template imports
`modules.{module}.*` and its shared twin imports `modules.shared.{module}.*`.
Run the Goose fixtures with `GOOSE` set to the Aardappel Goose compiler (tested with
v2026.6) to check the generated code offline. Without it the repository can still
check layer boundaries and template mirrors.

| Scope | Query | Graph | Workflow | Scaffold | Render | Docs | Audit | Trace | Apply |
|---|---|---|---|---|---|---|---|---|---|
| `_cross_target` | Yes | Yes | Yes | Contracts crate | — | Generic | Yes | Yes | Yes |
| `rust-backend` | Yes | Yes | Yes | Cargo | Yes | Rust | Yes | Yes | Yes |
| `rust-sdk` | Yes | Yes | Yes | Cargo | Yes | Rust | Yes | Yes | Yes |
| `rust-runtime` | Yes | Yes | Yes | Cargo | Yes | Rust | Yes | Yes | Yes |
| `typescript-sdk` | Yes | Yes | Yes | Layer sources and barrels | Yes | TypeScript | Yes | Yes | Yes |
| `wasm-runtime` | Yes | Yes | Yes | Cargo | Yes | Rust, TypeScript | Yes | Yes | Yes |
| `kotlin-sdk` | Yes | Yes | Yes | Gradle | Yes | Kotlin | Yes | Yes | Yes |
| `kotlin-app` | Yes | Yes | Yes | Gradle | Yes | Kotlin | Yes | Yes | Yes |
| `c-lib` | Yes | Yes | Yes | — | Overlay | C/C++ | Yes | Yes | Yes |
| `cpp-backend` | Yes | Yes | Yes | — | Yes | C++ | Yes | Yes | Yes |
| `cpp-sdk` | Yes | Yes | Yes | — | Yes | C++ | Yes | Yes | Yes |
| `cpp-runtime` | Yes | Yes | Yes | — | Yes | C++ | Yes | Yes | Yes |
| `c-backend` | Yes | Yes | Yes | — | Yes | C | Yes | Yes | Yes |
| `c-sdk` | Yes | Yes | Yes | — | Yes | C | Yes | Yes | Yes |
| `c-runtime` | Yes | Yes | Yes | — | Yes | C | Yes | Yes | Yes |
| `goose-backend` | Yes | Yes | Yes | — | Yes | Goose | Yes | Yes | Yes |
| `goose-sdk` | Yes | Yes | Yes | — | Yes | Goose | Yes | Yes | Yes |
| `goose-runtime` | Yes | Yes | Yes | — | Yes | Goose | Yes | Yes | Yes |
| `python-worker` | Yes | Yes | Yes | — | Overlay | Python | Yes | Yes | Yes |
| `react-web` | Yes | Yes | Yes | — | Yes | TypeScript | Yes | Yes | Yes |
| `graphics` | Yes | Yes | Yes | — | Overlay | Rust, Kotlin, WGSL | Yes | Yes | Yes |
| `swift-sdk` | Yes | Yes | Yes | Layer sources | Yes | Swift | Yes | Yes | Yes |
| `swift-app` | Yes | Yes | Yes | Feature sources | Yes | Swift | Yes | Yes | Yes |
| `browser-extension` | Yes | Yes | Yes | — | Yes | TypeScript | Yes | Yes | Yes |
| `desktop` | Yes | Yes | Yes | — | Yes | Rust | Yes | Yes | Yes |
| `macos-app` | Yes | Yes | Yes | Feature sources | Yes | Swift | Yes | Yes | Yes |
| `watchos-app` | Yes | Yes | Yes | Watch UI sources | Yes | Swift | Yes | Yes | Yes |
| `wear-app` | Yes | Yes | Yes | Feature sources | Yes | Kotlin | Yes | Yes | Yes |

- **Scaffold** previews Cargo workspace and module registration or Android Gradle wiring
  where indicated. The Swift SDK uses one source target per declared layer. Apple apps and
  Wear OS seed presentation files only. The watch uses its shared UI target. Package, Xcode
  and Wear OS build registration remain with the app. A dash means no built-in module generator.
- **Render** supports `skeleton`, `stub` and `complete` for compatible templates. Some shipped
  specifications describe an artifact without supplying renderable code. **Overlay** means
  supply a literal template under `product/overrides/<target>/code-structures/` for a target
  that ships that directory. `_cross_target` ships no `code-structures/` templates, so Check 15
  rejects rendering overrides for that scope. Unresolved substitutions appear as questions.
- **Docs** covers inspection, schema lookup, audit and repair previews. Without an element
  schema the tool uses generic comment checks. WGSL uses its module header. Explicit TOML
  paths use leading `#` comments and are excluded from automatic source scans.
- **Apply** runs a dry run by default. Writing requires `approve=true`. Pass the complete plan
  emitted by hachi to `hachi_apply_plan`. It checks supplied file hashes (`pre_sha256`) before
  edits and rejects stale plans using the supplied `snapshot_id` and `contract_fingerprint`.
  Omitting a precondition from a custom plan skips that check. A successful preview does not
  certify a platform build.

## Layout

One line per folder under `stack/`:

- `_cross_target/` — the arbiter: rules two or more targets must agree on, the target registry,
  the contract and folder-structure rules, and the comment structures.
- `rust-backend/` — the axum server: rules, templates and folder structures for `backend/`.
- `rust-runtime/` — native runtime under `runtime/` with portable inner layers.
- `typescript-sdk/` — independent package under `ts-sdk/` with public API barrels.
- `wasm-runtime/` — WebAssembly crates and Web Worker host under `wasm/`.
- `rust-sdk/` — the on-device core library: rules, templates and folder structures for `sdk/`.
- `kotlin-sdk/` — the Android library around the core: rules for `android/sdk/`.
- `kotlin-app/` — the Jetpack Compose app: rules for `android/app/`, `android/feature/`,
  `android/core/` and `android/baselineprofile/`.
- `c-lib/` — the C header, C tests and examples for `c/`.
- `cpp-backend/`, `cpp-sdk/` and `cpp-runtime/` — independent C++23 workspaces with CMake presets.
- `c-backend/`, `c-sdk/` and `c-runtime/` — independent C17/C23 workspaces with CMake presets.
- `goose-backend/`, `goose-sdk/` and `goose-runtime/` — Goose server, client library and portable runtime.
- `python-worker/` — the backend-owned Python media worker for `workers/`.
- `react-web/` — the web workspace for `web/`.
- `graphics/` — the optional heavy-graphics stack for `graphics/` and `android/graphics/`.
- `swift-sdk/` — the Swift package over the core: rules for `ios/swift-sdk/` (S-2).
- `swift-app/` — the SwiftUI app: rules for `ios/swift-app/` (S-3).
- `browser-extension/` — the Manifest V3 extension: rules for `web/extensions/browser-extension/`
  (S-17).
- `desktop/` — the Tauri 2 shell: rules for `desktop/` (S-18).
- `macos-app/` — the SwiftUI macOS app: rules for `macos/macos-app/` (S-19).
- `watchos-app/` — the watchOS companion: rules for `ios/watchos-app/` (S-20).
- `wear-app/` — the Wear OS app: rules for `android/wear/` (S-21).
- `scripts/` — data used by the checker and regression tests. This includes
  `clean_targets.txt`, `declarations_allow.toml` and the boundary lexer corpus.
- `repo-scripts/gates.toml` — selects the built-in Rust operations. See **Gate selection**.
- `cli/` — the standalone Rust CLI and scoped stdio MCP server backed by the shared versioned
  cache (S-67). See `hachi --help` for commands and `tools/list` for the installed MCP schemas.
- `skills/` — reusable coding-agent skill (`skills/hachi/SKILL.md`) and MCP registration guide
  (`skills/hachi/mcp-setup.md`) for supported MCP clients (S-67).
- `_blueprints/` — the generation inputs and the stack decisions ledger. History, not generated
  config.
- `templates/` — the `config/` and `product/` skeletons a new app copies, plus
  `onboarding.toml`, the fill order the checker follows.
- `examples/` — worked example products. The checker runs every other check against each one on
  every run (check 18), so a broken example fails the main build.

The two per-app layers live beside `stack/`, not inside it (a worked example keeps its own pair
under `stack/examples/<name>/`, selected by `--example <name>`):

- `config/` — identity (`project.toml`) and stakeholders (`mode.toml`, `developer.toml`,
  `reviewer.toml`).
- `product/` — the manifest, vocabulary, product ledger, feature scope, contract data, overrides
  and compliance rows.

A registry row with `status = "active"` means the stack can generate that target; it does not
mean every app must use it. The product's own `product/product.toml [targets] active` is the
authoritative list for one app. `stack/` never names *this* app's modules, routes, words,
domain error codes or provider names. Check 11 requires `product/vocabulary.toml` for every app.
It checks module names and error codes even if that file is missing or malformed.
Check 11 fails the build when a stack file names one of the
app's current `product/contracts/error-codes.toml [[registry]]` codes, in the bare, `ERR_<code>`,
`{C_PREFIX}_<code>`, `{C_PREFIX}_NATIVE_STATUS_<code>` or expanded upper-case C-prefix form; when a
code-shaped literal there (`ERR_<CODE>`, `ErrorCodes.<CODE>`, a JSON or TOML `code` value in
double or single quotes, `error.<CODE>`, Rust `ErrorCode::new("<CODE>")`, Swift/Kotlin
`ErrorCode("<CODE>")` or `{C_PREFIX}_NATIVE_STATUS_<CODE>`) is neither a stack rule `[[registry]]`
code nor a code a `stack/examples/*/product/contracts/error-codes.toml` defines; or when a target
folder contains a word of the app's `product/vocabulary.toml` list, one of its `[forms]`
SCREAMING_SNAKE/snake_case spellings, or a manifest module name in a module-name position. A word
whose snake or SCREAMING form is also a stack identifier (`send_message`, `request_approval`,
`reply_notification`, `call_screening`, `usage_access`) is
scanned in CamelCase only, because renaming the stack's own identifier would break it. The
single `[unknown_code_fixture]` code of the error-code registry is the one documented exception,
for a test that shows an unknown code kept verbatim. Check 11 excludes `stack/examples/` (each
worked example is validated by Check 18 with its own vocabulary, while Check 6 scans
`stack/examples/` for literal identity, provider, and forbidden names), and it notes the
app/stack/example code counts, the literal counts and the hits. The stack examples' codes are always exempt, whatever the app root, so an
app's own code can only enter the stack by being added to an example registry, which a review
sees. The worked example has its own neutral vocabulary and its own library codes
(`stack/examples/library/`); those are stack illustration, not yours, and an app must not reuse the
example's identity or words.

## Markers: `[fill]` and `[confirm]`

The templates under `stack/templates/` mark every value a new app must answer with `[fill]`.
The rule is one marker per answer, on the answer's own line:

- a string carries the marker in its text:
  `policy = "[fill] state the storage and inference regions"`;
- a number or boolean carries it as a trailing comment, so a sample such as
  `breach_notification_hours = 72` cannot pass unread: `breach_notification_hours = 72  # [fill] ...`;
- each array element that is a sample answer carries its own `[fill]` on its own line, not just
  the array's line;
- each key of an uncommented sample row carries its own `[fill]`, and a sample key name in a
  keyed table (`[feature_ids]`, `[module_boundaries]`, `[capabilities.*]`,
  `[vocabulary.enums]`) carries a trailing `[fill]` on the key line;
- `REQUIRED: ...`, `required_flag` and `example` style sample values are replaced by a `[fill]`
  value.

An optional value the app may leave empty also carries `[fill]`: leaving it empty is a decision
the app records by removing the marker. Only values that are pending information rather than a
decision carry none: the two base URLs and `chrome_extension_key` in `config/project.toml`.
Every `[[registry]]` row of `product/contracts/error-codes.toml` is an answer: the app lists its
own domain codes, and the stack's generic codes are the error-code-registry rule's `[[registry]]`
rows, never repeated there (X-3). The stack names an app code by its role, so no code spelling is
a stack default (S-59). Likewise, each `[values.*]` table of
`product/contracts/vocabularies.toml` is optional app data: fill it when the app has that
vocabulary, write `"not used"` in every cell when it does not, or delete the table. The template
shows those tables commented, so a new app's `--todo` does not ask for a vocabulary it has not
got; uncomment and fill the ones it has. The one exception to the marker rule is those nine
`[values.*]` sample tables: they stay commented and carry no `[fill]`, because a vocabulary the app
does not have is not an answer.

Prose documentation carries no `[fill]`: delete the `_comments` block in
`product/contracts/watch-relay.json` (check 17 does not require it) and delete
`product/_blueprints/_template.md` after copying it.

`[fill]` is no answer at all. It is distinct from `[confirm]`: a `[confirm]` value is a chosen
value waiting for the owner's confirmation, and it cites a ledger row (check 16). Check 17
`fill-markers` fails for every `[fill]` left in the app's `config/**` and `product/**`, naming the
file and line, including a file whose step is skipped because its target is not listed; the marker
match is case-insensitive, so `[FILL]` and `[ fill ]` count too. A non-UTF-8 app file fails the
check as unscannable. The check reads no path whose real path leaves the app root: a linked parent
directory that points outside is a failure, never a read. It never scans the templates' text for
`[fill]`: the templates and the example are excluded, and check 18 runs the example as an app
root instead. It does scan the template list for coverage, below.

`product/product.toml` and `product/features/feature-scope.toml` carry per-target sample
blocks, each opened by `# [sample target=<registry id>]` and closed by `# [end sample]`. A block
holds the sample rows and comments only an app that lists that target needs. When the target is
not in `[targets] active`, `--todo` skips every line of the block and prints one
`delete: <file>:<first line>-<last line> sample for unlisted target <id>` item instead, last block
of a file first so the printed ranges stay valid as you delete them in order; delete the whole
block, marker lines included. Check 17 still fails a `[fill]` inside such a block until
the block is deleted or filled, so the sample is never mistaken for an answer.

## `templates/onboarding.toml` and `--todo`

`stack/templates/onboarding.toml` is the fill order. One `[[steps]]` row per step records:

- `step` — the number; the rows are ascending in the file, which is the order `--todo` prints;
- `title` — the step's short title;
- `files` — canonical template paths relative to `stack/templates/`; the app copy has the same
  path under `config/` or `product/`. An absolute path or a raw `..` or `.` segment is a check-17
  failure;
- `why` — one line on what the files decide;
- `needs_targets` — the registry ids that make the step required; empty means always. A step
  whose ids are all absent from `product/product.toml [targets] active` is skipped in the fill
  list, and each existing app copy it owns is one `delete: <file> (its target <id> is not
  listed)` item;
- `after` — the earlier step numbers it depends on; every one must be a step in the plan.

Every file under `stack/templates/`, `onboarding.toml` aside, is listed in exactly one step.
Check 17 fails a template file missing from the plan, listed twice, listed but absent, or listed
through an absolute, `..` or `.` segment or a path whose real path leaves its root.
`product/_blueprints/_template.md` is a scaffold the app copies to one companion per listed
target whose stack rules cite one and then deletes; the `.gitkeep` files are folder skeleton.
`--todo` does not report either one missing.

`hachi check --todo` prints, in step order, the ordered fill list: each missing app copy, each
`[fill]` left as `file:line`, and the delete items an unlisted target makes necessary, for the
targets the app lists. It then runs every check 1–19 (check 18 included) and prints each failure
under the step of the app file it names; failures that name no file of this app's plan, check
18's included, go under a final "other checks" group. A `[fill]` line already shown in the fill
list, or covered by a delete item, is not printed twice. It ends with one summary line that counts the steps that
actually ran and says how many of the 19 checks passed. It exits 0 only when no fill is left
**and** the full run passes; 1 when anything is left, including a TOML parse error in the app
(that is check-1 content, not a usage error); 2 only for a usage error (bad flags, missing config
or app root, missing or malformed plan). It resolves the same repository, stack and application as `hachi check`.

## The worked example

`stack/examples/library/` is a small, complete, neutral backend-and-Android library-lending
product: members search the catalogue, borrow and return items, and are reminded before an item
is due. It lists only `_cross_target`, rust-backend, rust-sdk, kotlin-sdk and kotlin-app. That is
enough: `_cross_target` is mandatory and takes an exemption, the four other targets have module
rows, and every stack rule that requires a product file or a companion for those targets is
satisfied. It lists no target it does not ship, so it owes no data, module or exemption for
swift-app, macos-app, react-web, c-lib, python-worker, graphics, browser-extension, desktop,
watchos-app or wear-app, and its `[[modules]]` rows, feature cells and contract files for those
targets are gone. It has no `[fill]` and no `[confirm]` marker; every answer is a real one.

To check a reference product, run `HACHI_LOCAL_PATH="$PWD" hachi --offline check --example library --all`
in the stack checkout. Select an immediate, real directory under `examples/` by name.
A consumer uses `hachi check` in its own repository or `hachi --repo-dir PATH check`.
The application and stack each have their own roots. Paths declared by onboarding or
product data cannot escape them through a linked parent. Checks 11, 13 and 16 exclude
the other examples' product layers. Check 6 also scans example material for identity,
provider and forbidden names.

Check 18 `examples` runs checks 1–17 against each folder under `stack/examples/`, failing with
the example's name, the check and the message on any failure. Each example is checked only
against itself: the other examples' app layers are dropped from the scan. The check fails when
`stack/examples/` is missing, empty, holds a file or a symlink instead of a real example folder,
or a folder has no `config/project.toml`. It never recurses into itself; when the app root is
already an example, that one is checked by the parent run and the other examples are still
checked.

## What check 19 verifies

Check 19 (`declarations`) uses static syntax and AST analysis to check the consistency of the
declaration inventory across stack documentation snippets. It reads decoded TOML code fields
and fenced samples and reports their physical file lines. It skips marked wrong examples and
placeholders. Excerpts still get name and member checks, but skip conformance. Inline descriptions
in example notes and detail lists are prose.

The check compares names and declaration shapes. It uses RustPython's syntax tree for imports,
scopes and calls when a sample parses on its own, and a lexical scan for fragments. For
TypeScript it follows lexical bindings, explicit exports, simple aliases and declared object
and static members. It matches an imported module to a template by file stem when possible.
When generated paths differ, callable evidence must agree across the candidate exports.

### Static scope of check 19

The scan checks declarations, imports, static receivers and direct template conformance. It
follows lexical bindings and the single-pass effects exercised by its tests. It does not
interpret Python or compile TypeScript. The following cases fall outside its scope.

- **Implicit Python type aliases.** For unannotated assignments such as `Record = Box[int]`,
  the scan uses a lightweight lexical heuristic for directly declared or imported PascalCase
  classes and core `builtins` and `typing` generics. It does not perform full type inference
  or enumerate lowercase standard-library classes, constructors and mapping subclasses such as
  `functools.partial`, `itertools.chain`, `contextlib.nullcontext`, `datetime.date`, `enumerate`,
  `collections.UserDict`, `collections.defaultdict` and `collections.Counter`. It cannot reliably
  classify arbitrary value expressions (`not`, `len()`, inline comprehensions or chained bitwise
  and unary operations on imported constants), namespaces imported in class bodies or extracted static
  generic members (`seq = Registry.make`). For reliable cross-file export outside this core,
  declare `type Record = ...` or `Record: TypeAlias = ...` in the template and check the generated
  code with `mypy` or `pyright`.
- **Python execution and control flow.** Interleaved consumption of nested generators across
  statements, mutation of a collection during comprehension iteration, self-modifying global
  bindings over more than two iterations, constant comparisons and dead-code elimination
  (`if 2 < 1`, `while False`, `for x in []`, `try: return`), and other dynamic control flow beyond
  the tested binding effects. This also excludes stepping generator coroutines, observing
  side effects between yields in `for` or comprehension bodies, and short-circuiting `any()`
  or `all()` on yielded values. The scan does not simulate collection contents, set membership
  across `add`/`discard`/`remove`, dictionary insertion order across `popitem()` and `update()`,
  or mutation through aliases with `*=` or `+=`. Starred unpacking (`*gen`), iteration counts
  through `tuple`, `set`, `frozenset`, `sorted`, `bytes` or `bytearray`, first-class callable aliases
  (`run = fn; run()`) and alias chains wrapped in assignment expressions
  (`(Other := Record).__value__()`) are also outside scope.
- **Python attributes and method calls.** The scan does not follow class attribute changes
  through instances (`Cls.attr = value; inst.attr`) or recompute a function's effects when
  class or instance attributes change between calls. It does not model unbound or alternate
  builtin calls such as `list.append(xs, x)`, `list.clear(xs)`, `list.pop(xs)`, `dict.copy(d)`
  or `{}.fromkeys(keys)`.
- **Python collection sizes.** The scan does not track exact sizes or distinct key counts
  across mutations or comprehensions. This includes counting keys after `del` on a dictionary
  built with `dict.fromkeys()` and testing whether `.keys()`, `.values()` or `.items()` views
  are empty. Do not rely on the scan to prove that a comprehension or generator binds a name
  with `:=` or deletes a global through a call.
- **TypeScript compiler analysis.** Angle-bracket assertions (`<T>x`, `[<const>"k"]`), type-level
  assertions or constraints (`as typeof X.y`, `satisfies T`), type applications in default exports
  (`export default Foo<T>`), and arbitrary chains of parenthesized or assertion-wrapped receivers.

Run the target checks on the generated project as well. Check Python runtime effects with
unit tests and Python types with `mypy` or `pyright`. The target compilers (`tsc`, `kotlinc`,
`rustc`, `swiftc`) and type checkers resolve dependencies and check type compatibility, generic
constraints and signatures. A green snippet scan alone cannot establish those properties.

## What the stack expects of `product/`

The configuration gate reads the files below. The check number is the one that
fails when the file or a required key is missing. A target the app does not list is skipped: it
owes no product data, module, exemption or companion.

| File | Required keys | Checks |
|---|---|---|
| `product.toml` | `[targets] active` (only active registry ids, always `_cross_target`); at least one `[[modules]]` row with `name`, `target` (a listed target), `phase`, `features` and `layers`; for every listed target a module row or a `[[targets.exemptions]]` row with a reason; boolean `exports` (required on `rust-sdk` rows, matching `"presentation"` in `layers`; optional on other targets) and optional `roles` | 12 |
| `vocabulary.toml` | `[words] list` and `[patterns] list`, both arrays | 11 |
| `DECISIONS.md` | a Markdown table with a header and separator. Each decision starts with a unique `P-n` or a moved `L-n`. The table may be empty before the first decision. | 13 |
| `features/feature-scope.toml` | Each `[[features]]` row needs an `id`. The file also requires `phases.phase_1`, `phases.phase_2_task_kinds`, `module_ownership` and `platform_constraints`. | 12, 14 |
| `contracts/wire-routes.toml` | one `[paths.PATH_*]` table per client route | 14 |
| `contracts/vocabularies.toml` | the `[data] values` path; `vocabulary.enums`, `vocabulary.enums.PiiClass`, `vocabulary.value_objects`, `vocabulary.task_transitions`, `vocabulary.pii_class_groups`, `vocabulary.pii_class_groups.is_secret`, `vocabulary.pii_class_groups.is_task_identifier`; `dto_enums`. The `[values.*]` vocabulary tables are optional app data: the app fills the ones it has, writes `"not used"` in every cell, or deletes a table (S-59) | 14 |
| `contracts/contract-inventory.toml` | `holds.shared_kernel_domain`, `holds.kernel_ids`, `holds.shared_serialization_presentation`, `holds.shared_serialization_infrastructure`, `holds.shared_api_domain`, `holds.shared_api_application`, `holds.shared_api_infrastructure`, `holds.shared_api_presentation`; `api_domain.{enums,primitives,value_objects,specifications,constants,errors}.files`; `api_application.{dtos,mappers,validators,errors,constants}.files`; `action_fields.Tap`, `action_fields.Done`; `api_infrastructure.{requests,responses,websocket,constants,dtos,errors}.files`; `api_presentation.{requests,responses,websocket,dtos,errors}.files`; `api_presentation.constants.files`, `.path_constant_names`, `.feature_constant_values`; `api_presentation.handoff.rail_field`, `api_presentation.handoff.rail_scheme`, `api_presentation.handoff.invariant`. The kernel id roster matches `contracts/kotlin-sdk-kernel.toml` and `vocabulary.value_objects` | 14 |
| `contracts/error-codes.toml` | the app's own `[[registry]]` rows (`code`, `http_status`, `c_status`, `origin`, `retired`, `since`, `meaning`); the stack's generic codes are not repeated here (X-3), and the stack names a domain code by role (S-59) | 14 |
| `contracts/privacy.toml` | `data_protection`, `data_protection.rights`, `breach_notification`, `residency`, `retention`, `play_policy`, `pii_patterns`, `speech_to_text`, `passive_inbox`, `pii_allowlist.per_task_kind` | 14 |
| `contracts/market.toml` | `market.locales`, `market.default_locale`, `market.time_zone`, `market.currency_variants`, `market.currency_iso_code`, `market.example_amount_minor_units`, `market.formatting_locale`, `market.currency_minor_unit_name`, `market.data_protection_law`, `market.payment_rail`, `market.payment_handoff_field`, `market.payment_handoff_scheme`; `login.channel`. With no payment rail the documented neutral trio is `payment_rail = "none"`, `payment_handoff_field = "handoff_uri"`, `payment_handoff_scheme = "none://"` | 14 |
| `contracts/providers.toml` | `grep_patterns.provider_words` (non-empty, and a word a real feature uses); `secret_patterns.patterns`; `staff_console_carve_out` | 6, 14 |
| `contracts/observability.toml` | `log_field_allowlist.fields`, `.amount_bucket_values`, `.amount_bucket_ranges`, `.device_class_values` | 14 |
| `contracts/callback-interfaces.toml` | `device_controller.methods`; `device_controller.errors.type` | 14 |
| `contracts/rust-backend-routes.toml` | none; the file must exist when rust-backend is listed | 14 |
| `contracts/rust-sdk-consent.toml`, `contracts/rust-sdk-modules.toml` | none; the rust-sdk prompts name them | 5 |
| `contracts/kotlin-app-modules.toml` | One `[[feature_modules]]` row per feature module. When both Kotlin targets are active, each row needs a `surfaces` array of names published in `kotlin-sdk-surfaces.toml`. | 12, 14 |
| `contracts/kotlin-sdk-surfaces.toml` | `surfaces.list` is the array of published names when both Kotlin targets are active. | 14 |
| `contracts/kotlin-sdk-kernel.toml` | `kernel.identifiers` matches `holds.kernel_ids` in `contract-inventory.toml`. The `kernel.value_names` string includes every identifier. | 14 |
| `contracts/kotlin-sdk-modules.toml` | `[module_boundaries]` describes what each business module owns. | 12 (file) |
| `contracts/swift-app-modules.toml`, `contracts/macos-app-modules.toml` | The target module rows. | 12 |
| `contracts/watch-relay.json` | the snapshot fixture; delete its `_comments` block when filled | 14 |
| `overrides/<target>/...` | optional; a `.toml` with `[metadata] rule_id` and a row in `compliance/<target>.md` | 15 |

Empty `overrides/` and `compliance/` folders are valid. A product override is optional, so a
stack citation to one is optional too.

Checks 2 `citations`, 3 `comment-refs`, 4 `rule-ids`, 5 `compliance-rows`, 8 `mirrors` and 14
`data-refs` follow `product.toml [targets] active`: an unlisted target's own files are skipped, a
reference from a listed target into its folder still resolves, and check 14 requires a product
data file or key only when a listed target's rule references it. The `_cross_target` arbiter is
always listed and always checked. Check 12's prose product paths follow the same list: an
unlisted target's companion blueprint is not the app's debt.

## Gate selection

`repo-scripts/gates.toml` contains the single line `engine = "hachi-native-v1"`.
The CLI and stdio MCP use the same Rust operations. Each current stack declares
`module_policy = "ddd-v1"` in the layout's `[dependency_flow]` table. Every feature
keeps the same direction of dependencies, with language-specific directory spellings
and documented composition roots. A missing or unknown policy fails validation.
See [the Rust implementation and measurements](cli/RUST_PERFORMANCE_PLAN.md).

### One dependency rule across targets

Arrows show which code may import which layer. The composition root wires the
concrete adapters into the application. The domain owns business rules. A port
belongs with the code that needs it. Infrastructure implements the port.

```text
presentation / api ──→ application ──→ domain
                           ↑              ↑
                       infrastructure ────┘
```

Presentation calls application services for business operations. It cannot
depend directly on domain or infrastructure. Target rules allow the host
interfaces that drive a particular adapter, such as JNI. A thin UI forwards
operations through its SDK or relay. A same-layer import between features
still needs explicit permission, such as access to a named shared capability.

The [module policy](cli/crates/shared/architecture/domain/src/layers.rs) maps all
28 registry entries to the roles below. The configuration gate and planner
share that policy. The boundary gate also checks physical paths, manifests and
the imports supported by each language reader.

| Target IDs | What belongs in a product module's `layers` |
|---|---|
| `rust-backend`, `rust-runtime`, `rust-sdk`, `wasm-runtime`, `c-backend`, `c-runtime`, `cpp-backend`, `cpp-runtime`, `goose-backend`, `goose-runtime` | Start with `domain`. Add `application`, `infrastructure` and `presentation` as needed. A public surface requires `application`. For `rust-sdk`, set `exports` to true exactly when `presentation` is present. |
| `kotlin-sdk`, `swift-sdk`, `typescript-sdk`, `c-sdk`, `cpp-sdk`, `goose-sdk` | Use the same dependency rule and spell the public surface `api`. |
| `kotlin-app`, `wear-app`, `swift-app`, `macos-app`, `watchos-app` | Declare only `presentation`. The host displays state and forwards user actions. |
| `desktop` | Use `commands` for a product module. The command handlers live in the desktop shell's presentation layer. |
| `react-web` | Select one slice per row from `app`, `features` or `entities`. Shared packages have their own dependency rules. |
| `python-worker` | Select from `api`, `application` and `infrastructure`. Application owns worker policy and ports. |
| `graphics` | Use the owner directory as the name. `graphics` owns domain and application, `android` owns presentation, `vulkan` and the reserved `metal` owner use infrastructure, and `webgpu` can own infrastructure and presentation. |
| `_cross_target`, `c-lib`, `browser-extension` | These have fixed owners. Use a reasoned target exemption in place of a product module. The boundary checks still run. |

For example, a quotes API in `typescript-sdk` can declare
`["domain", "application", "api"]`. Its Android screen declares
`["presentation"]` in `kotlin-app`. A `rust-sdk` facade declares
`["domain", "application", "presentation"]` and `exports = true`.
Add `infrastructure` where that feature implements an adapter.

### Physical ownership and tooling

For Rust products, a library, binary or build script with an explicit source path
must compile from its own package. A permitted dependency on another layer gives
access to that crate's API. Put shared code in a named shared capability and
depend on it through Cargo. Hachi checks these paths, including local symlinks,
without running a product's build or package resolver.

The Rust reader checks literal `#[path]` modules and `include!` code in tracked
`src/` trees and conventional `build.rs` files. It reads conditional attributes
across platforms and resolves links before `..`. It leaves data includes,
generated paths, conditional inline module bases and custom target bodies
outside these trees to the product build. The manifest check still verifies
explicit target paths.

The Rust SDK defaults to the `{project}-core` FFI library. For a native Rust
library with one CLI, put this in `product/contracts/rust-sdk-modules.toml`
under the active configuration directory.

```toml
[packaging]
native_cli = true
```

In `sdk/Cargo.toml`, set `package.name` to `{project}-sdk` and
`package.autobins` to `false`. Set `lib.path` to `src/lib.rs`. Omit
`crate-type` or choose only `lib` or `rlib`. Declare exactly one `[[bin]]`
named `{project}-cli` at `src/main.rs`.
Track both files and keep both entry points thin. Put command parsing and
output formatting in `crates/{module}/presentation/`. The same layer and
dependency owner checks apply. Use the modules the product declares.
Omit the FFI scaffolding, generated bindings and FFI artefact jobs. This
profile forbids `src/bin/`, `cabi` and `cli` features, direct UniFFI dependencies,
FFI exports and binding generators.

An SDK can keep optional host dependencies in a separate Cargo workspace at
`sdk/host/`. For example, `sdk/host/crates/orders/infrastructure/` can implement
a port in `sdk/crates/orders/domain/`. The host uses the same module declarations,
folder patterns and dependency directions. It cannot satisfy a missing primary
module or layer under `sdk/crates/`. A product-specific external library has one
shared infrastructure owner across both trees. Fixed exceptions stay with their
declared packages. Only `sdk/crates/shared/cabi/presentation/` may front the
other features' application facades through the C ABI.

The Rust SDK's standalone WebAssembly redactor has a narrower role.
`sdk/crates/shared/wasm/presentation/` may call the primary
`sdk/crates/rules/application/` facade. Its other direct production dependencies
are `shared-api-application`, `thiserror` and `wasm-bindgen`. Build it separately
from the SDK root package. The SDK's own `xtask` verifies its transitive closure.

[Contract mode](cli/crates/shared/architecture/domain/src/contracts.rs) also
determines ownership. The `.hachi/` directory takes precedence over the entire
legacy `.code-generation-config/` directory. A present `contracts.toml` in
the selected directory defaults to `workspace` when it omits `mode`.
An absent descriptor defers to `contracts.lock.json` at the repository root.
The lock selects `artifact` mode and conflicts with a workspace descriptor.
With neither file, use the workspace. Artifact consumers use versioned
contracts and cannot import sibling contract sources by path. Before generating
release files, [sync and commit the neutral lock](README.md#contract-ownership).
The exported verifier reads that lock in a fresh checkout.

Android has two ways to see public SDK types. A feature can import a
kernel type via `:sdk:runtime` without declaring a direct kernel dependency.
On `ddd-v1`, Hachi checks the Gradle owner and the Kotlin import separately.

| Direct SDK dependency | Phone owners | Wear owners |
|---|---|---|
| `:sdk:runtime` | App, features, core UI and core testing | App, features, core UI and core testing |
| `:sdk:kernel` | Core common | Core common, core data and tile |
| Feature API or shared common API | None. Use the runtime's exports. | None. Use the runtime's exports. |

Mobile test support has explicit owners. Phone tests use `:core:testing`.
Wear app and feature tests can declare Android SDK fakes in their approved
test configurations. Only the Wear app can use them for instrumented tests.
Hachi checks resolved project edges. The Android build checks plugin wiring.

Keep build tools out of the app's runtime dependencies. Only the phone app
uses `baselineProfile(project(":baselineprofile"))`. The profile generator
selects the app with `targetProjectPath`. Wear Android modules install
`:wear:lint` through `lintChecks`. Neither tool depends on product projects.
The lint tool and both hosts' common modules run on the JVM. Hachi flags
Android and AndroidX imports, AndroidX dependencies and the Android
coroutines dispatcher in these modules.

In SwiftPM, iOS and macOS app tests use `CoreTesting` for SDK fakes. The watch
uses its own helpers and has no SDK dependency. Hachi checks same-project
SDK references in conventional host test targets and their `Tests/` imports.
An iOS test file can use public types visible through its dependencies.
macOS also permits direct facade dependencies for selected shell, UI and
feature tests. The product checks the exact feature list.

The Swift SDK still pairs `ios/swift-sdk/Package.swift` with the tracked
`ios/swift-sdk/Scripts/check_boundaries.py`. Hachi statically inspects the
manifest and Swift imports in Rust. The product's separate SwiftPM check
uses Python to inspect the evaluated package graph.

### Engine selection and upgrades

The descriptor cannot supply commands. A malformed or mixed descriptor fails.
For a script-era pin, Hachi checks the exact bytes first. Known compatible copies use
the built-in operation. Older or customized scripts run as private sealed copies
and can require Bash or Python 3.11+. Use only trusted pins. A failed, timed-out
or cancelled gate is final. There is no fallback after a gate starts.

For migration, install a matching CLI, then pin a reviewed native revision. Change
Justfile and CI commands to the four gates below. Check 9 compares any retained
copies of the three former root scripts against the final supported script bytes.
Review local edits before removing stale copies. The native engine never runs them.
Keep the previous pin and CLI together for rollback. Older upgrade entries below
describe their own releases, including any then-required copy steps.

## Bootstrap for a new app

### A pinned CLI and `.hachi/hachi.toml` (S-67)

1. Install the standalone `hachi` Rust binary once per machine or CI image:

```sh
repo=https://github.com/mikhilraj/hachi.git
revision=$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)
test -n "$revision" && cargo install --git "$repo" --rev "$revision" --locked hachi
```

2. Initialize a new app repository. `hachi init` fetches the pinned stack once into the shared
   read-only cache (`${XDG_CACHE_HOME:-~/.cache}/hachi/<version>-<hash>/stack/`), copies the
   starter `config/` and `product/` templates, and then writes
   `.hachi/hachi.toml` (recording the version and deterministic tree `sha256`).
   The pin is written last, so an `init` that fails can be rerun as it is. Concurrent `init` runs
   on one directory take turns, whatever cache directory each uses: the first publishes its pin,
   and the others stop without copying anything. On Unix the directory itself is locked; on
   Windows the turns are taken on a lock file, `.hachi/.hachi-init.lock`, which
   stays in place. Templates are read only from regular files of the stack, and written through
   directory handles held on the destination, never through a symlink. `init --force` gives every
   file it replaces the access control of the file it replaces, or stops with that file
   unchanged: on Unix its owner, group and permission bits, plus its ACL on macOS (extended ACL)
   and Linux (POSIX access ACL), but on other Unix systems no ACL; on Windows its owner, primary
   group and DACL (a read-only file is not replaced). The new content is written into a private
   staging directory beside the file first, so nobody else can read it before that access control
   is in place, and each replacement is one atomic rename, so the old file is never missing:

```sh
git init
git commit --allow-empty -m "chore: start the app repository"
hachi init --version "$revision"
```

No `git subtree` and no copied `scripts/` files are required; only `.hachi/hachi.toml`,
`.hachi/config/` and `.hachi/product/` are committed to the app
repository.

3. Work down `hachi check --todo` step by step until it prints `todo: nothing left`:

```sh
hachi check --todo
```

   In `product/**`, write `{project}`, `{display_name}`, `{PROJECT}` and `{c_prefix}` tokens, never
   the literal identity values: `hachi rename --check` fails a bare identity value in tracked
   product text.

4. Stage the files and run all four mechanical gates (each must exit 0). Repository checks scan
   every tracked file of the git work tree, so they run only when git names the app's root as
   the work tree's top level; a directory that is not a git work tree is refused:

```sh
git add -A
hachi check
hachi module-files
hachi boundaries
hachi rename --check
```

5. Register `hachi mcp` once in your coding agent (see `skills/hachi/mcp-setup.md`) so agents query
   only the rules, folder structures, templates and compliance checklists of
   `product/product.toml [targets] active`.

6. Generate the `Justfile` from `_cross_target/folder-structures/repo.toml [justfile_recipes]`
   (calling `hachi boundaries`, `hachi module-files` and `hachi rename --check`) and generate code
   target by target.

### Vendored `git subtree` mode

1. Add the reviewed stack at the fixed `stack/` path. For a new subtree, copy only
   the two product templates. Keep the Hachi CLI on PATH for both checkout modes.

```sh
git init
git commit --allow-empty -m "chore: start the app repository"
git subtree add --prefix=.code-generation-config/stack <stack-repo-url> <ref>
mkdir -p .code-generation-config/config .code-generation-config/product
cp -R .code-generation-config/stack/templates/config/. .code-generation-config/config/
cp -R .code-generation-config/stack/templates/product/. .code-generation-config/product/
```

2. Run `--todo` from the new repository root:

```sh
hachi check --todo
```

It prints the fill order and then every check failure under the step that owns the app file.
Work down the list, one step at a time, and rerun `--todo` after each step. Follow it until it
prints `todo: nothing left`. The steps begin with the product decisions ledger and the identity,
then the app's own target list and market, its features and words, the module contracts, the
product companions, the routes and vocabularies, the per-target contracts, privacy and
observability, and the optional folders. A step whose `needs_targets` are all absent from
`product/product.toml [targets] active` is skipped in the fill list, and its existing app copies
are `delete:` items. In `product/**`, write `{project}`, `{display_name}`, `{PROJECT}` and
`{c_prefix}` tokens, never the literal identity values: `hachi rename --check` fails a bare identity
value in tracked product text.

3. Stage the files and run the four gates. Each must exit 0.

```sh
git add -A
hachi check
hachi module-files
hachi boundaries
hachi rename --check
```

`hachi rename --check` reads the tracked files, so stage or commit first. Check 17 must report no
`[fill]`, check 18 runs the worked example, and every later check reads the answers the steps
wrote. A native stack uses the same Rust checker in both distribution modes.

4. Generate the `Justfile` from `stack/_cross_target/` (`repo.toml [justfile_recipes]`), then run
   the Justfile recipes. They need the generated Justfile, so they come after it exists:

```sh
just rename-check
just check-boundaries
```

5. Generate code target by target from `stack/<target>/`, with `product/` as the data input.

## Distribution

The stack lives in its own repository, so every app pins the same reviewed tree.

### Pinned manifest + shared versioned cache (`hachi.toml`, recommended, S-67)

The selected config directory holds `hachi.toml`. For a native checkout, use the full reviewed commit ID until a native tag is available. The historical `v1.0.0` example below selects a script-era release.

```toml
[hachi]
repo = "https://github.com/mikhilraj/hachi.git"
version = "v1.0.0"
sha256 = "<optional 64-hex deterministic tree digest>"
```

- **Pin fields**: `version` is a tag, a branch or a full commit ID. Any other version resolves
  only as the branch or tag of exactly that name, never as an abbreviated commit ID. A full commit
  ID (40 hex digits, or 64 in a SHA-256 repository) is fetched by object ID into a repository of
  the matching object format, whatever the machine's git default, and the fetched commit must
  equal it, so a remote branch or tag with the same spelling cannot redirect the pin. `repo` must
  not embed credentials (`https://user:token@host/...` and `file://user@host/...` are rejected,
  as is a query string or fragment on an `http(s)://`, `ssh://` or `git://` URL or an SCP-style
  remote, and a `?`, `#` or second `@` before the first `/` of such a URL, which git would read
  as part of a user name and password, as in `ssh://user:22?x@host/repo.git`); authenticate
  through a git credential helper or an SSH key. Output and diagnostics show a repository URL
  only with any user name, query and fragment masked. `sha256` may be left out; when it is
  present it must be a 64-hex digest
  (`sha256 = ""` is an error, never "no digest"), and so must `hachi upgrade --sha256`.
  Diagnostics never print a malformed manifest's values.
- **Shared cache**: `hachi` exports each pinned version once (without `.git/`) into a read-only
  tree at `${XDG_CACHE_HOME:-~/.cache}/hachi/<version>-<hash>/stack/` (override with
  `HACHI_CACHE_DIR`). Every file is written exactly as committed: no checkout runs, so no smudge
  filter (Git LFS included), end-of-line conversion or `ident` expansion configured on a machine
  changes the export, and a commit always yields the same tree digest. A version is refused
  before anything is published when its tree holds a symlink, a submodule, a file name that is
  not valid UTF-8, a path component that is not one portable file name (one holding `\`, `:`,
  `*`, `?`, `"`, `<`, `>`, `|` or a control character, ending in a dot or space, or naming a
  Windows device such as `CON`, `nul.txt` or `COM1`), or two paths equal under Unicode full case
  folding (`Docs/A.md` and `docs/B.md`, or `ß.md`, `ẞ.md` and `SS.md`): such a tree would export
  differently, or not at all, on another operating system or file system. Multiple repos pinned
  to the same version share one cached copy, and the cached tree's digest is verified again on
  every use, under a shared lock that is held until the command or MCP tool call has finished
  with the tree; an entry holding anything the export never writes (`.git/`, `__pycache__/`,
  `.DS_Store`, a special file, an empty directory, or anything beside `stack/`), or any file or
  directory that is no longer read-only, fails that check. Cache entries record the format they
  were exported in: an entry written by an earlier release (possibly from a filtered checkout) is
  rebuilt when online and refused offline, and when a pin's `sha256` was recorded from such an
  entry and the rebuilt tree digests differently, `hachi` names both digests and the command that
  records the new one, for every repository sharing the cache, whichever of them rebuilt it.
- **Online auto-fetch & offline mode**: missing versions auto-fetch when online. Pass `--offline`
  or set `HACHI_OFFLINE=1` on air-gapped build boxes to fail closed on any cache miss; pre-warm CI
  or build boxes with `hachi fetch`. Every cache read takes the entry's shared lock in
  `<cache>/.locks/`, offline too: a cache mounted read-only locks through the `.locks/<key>.lock`
  file it was pre-warmed with (opened read-only), and a cache whose lock cannot be opened or taken
  is an error, never read unlocked, because a read-only mount does not keep another mount of the
  same cache from changing it.
- **Local uncommitted stack development**: set `HACHI_LOCAL_PATH=/path/to/hachi` to test local
  stack changes against any consumer repo without pushing a tag or editing `hachi.toml`.
- **Backward compatibility**: Hachi selects `.hachi/` first and recognizes an existing
  `.code-generation-config/` when `.hachi/` is absent. If the selected directory contains
  `stack/` but no `hachi.toml`, `hachi fetch`, the gate commands (`hachi check`,
  `hachi boundaries`, `hachi module-files`, `hachi rename`) and `hachi mcp` automatically fall
  back to the legacy subtree. `hachi upgrade` needs a `hachi.toml`, and `hachi init` creates one.
  A `hachi.toml` entry that is not a regular file is an error, never a fallback.

### Legacy `git subtree` distribution

Add the stack once at `.code-generation-config/stack`:

```sh
git subtree add --prefix=.code-generation-config/stack <stack-repo-url> <tag>
```

`<stack-repo-url>` is the stack repository's URL; `<tag>` is the release to pin, starting at
`v0.1.0`. Upgrade to another release with:

```sh
git subtree pull --prefix=.code-generation-config/stack <stack-repo-url> <tag>
```

A fix made inside an app's copy goes back to a branch of the stack repository; a maintainer
reviews and releases it there, and the app pulls the new tag:

```sh
git subtree push --prefix=.code-generation-config/stack <stack-repo-url> <branch>
```

Keep the same subtree prefix for each operation. The app's `config/` and `product/` stay
outside the subtree and are never pushed to the stack.

## Upgrading

In `hachi.toml` mode, run:

```sh
hachi upgrade <tag>
```

`hachi upgrade` fetches and verifies the new version into the shared cache first, bumps
the selected `hachi.toml` (updating `sha256` when pinned), prints every `STACK.md`
`## Upgrading from ...` section between the old and new versions, and runs `hachi check --todo`.
A previous release tag of the exact form `vMAJOR.MINOR.PATCH` (for example, `v0.14.0`, without
leading zeros) takes precedence over the cached `STACK.md` header. For a commit ID, hachi reads
the cached copy or fetches the commit unless `--offline` is set. For a branch such as
`2026.12-maintenance` or `2026.12.07`, only a cached copy can establish the previous version.
If the old version still cannot be determined,
`hachi upgrade` says so, even when no section applies, and prints every section that may apply.
The new version is the one its `STACK.md` declares (or, failing that, its release tag); when it
cannot be determined either, every section from the old version on is listed, including the
section of the latest earlier patch release when the old one has none (`0.8.0` for `0.8.1`).

In legacy `git subtree` mode, pull the newer release into the subtree (see "Distribution") and rerun
`hachi check --todo`. `config/` and `product/` are not touched in either mode. A new template
file or a new required product key appears in its step, and the checks report the rest. A new
required product key fails check 14 with its file and key named, and a new manifest rule fails
check 12. New stack rows use `S-n` and new product rows use `P-n`. Moved rows keep their `L-n`
in exactly one ledger. Check 13 allows reusable stack files, including `_blueprints/DECISIONS.md`
and the templates, to cite only stack rows. An app may cite either ledger in its product files.

## Upgrading from 0.1.0

0.1.0 required twelve product error codes and nine product vocabularies. 0.2.0 moves both to the
app layer: an app that copied them keeps them as its own data, and nothing has to be deleted
unless the app does not use a code or a vocabulary. `product/contracts/error-codes.toml` may hold
only the app's own codes (the stack's generic codes stay in the error-code-registry rule, X-3);
each `[values.*]` table of `product/contracts/vocabularies.toml` is optional, and `"not used"` in
every cell or deleting the table are both valid. The stack now names a domain code by role, and
check 11 fails a stack file that names one of the app's registry codes (S-59).

## Upgrading from 0.2.0

0.3.0 changes no required product key and no check number. Every example in the stack (rules,
templates, blueprints) now uses only the library example's market, language and feature words, the
rules and templates of each target name a type's members the same way, and check 11 scans the
whole published stack (target folders, `_blueprints/`, `STACK.md`, `templates/`) for the app's
words, not the target folders alone (S-60). After the pull, check 11 reads two optional tables of
the app's `product/vocabulary.toml`: `[phrases] hard` (a hit fails) and `[phrases] weak` (a hit is
counted and never fails). An app that has no such table loses nothing. An app that generated code
from a 0.2.0 template keeps that code; a type regenerated from 0.3.0 takes the template's member
names.

## Upgrading from 0.3.0

0.4.0 names the approval mechanism `Approval*` in every layer (S-61). In 0.3.0 the Kotlin and Swift
SDK models and part of the wire contract used the library example's `Renewal*` names for it. After
the pull, generated code takes these names: `ApprovalId`, `PendingApproval`, `ApprovalKind`,
`ApprovalDecision` and their DTO, record and C forms; `ApprovalOutcome` in the Kotlin and Swift SDKs
(the Rust and C surface returns `ApprovalRecord`); the fields `approvalId` and
`approval_id`; the route constants `PATH_APPROVALS` and `PATH_STEPS_DECIDE`; and the Kotlin and
Swift SDK methods `approveStep`, `denyStep` and `listApprovals`, matching the Rust and C
`approve_step`, `deny_step` and `list_approvals`. The values of the kind stay the app's data: in
`product/contracts/vocabularies.toml`, `[values.approval_kind]` and `[values.approval_decision]`
declare the types `ApprovalKind` and `ApprovalDecision` with the app's own values. An app that
declared another type name there renames it; nothing else in `config/` or `product/` changes. The
app's feature module, its screens and its domain error codes keep the app's names.

0.4.0 also makes every TOML file valid TOML 1.0. Up to 0.3.0, 138 templates of the Swift app targets
used inline tables that span lines, which only Python 3.15 and later accept, so the checker failed
on Python 3.11 to 3.14. The parsed values are unchanged, and check 1 now fails a TOML 1.1-only
construct on every Python version.

0.4.1 pins the Python worker's build backend to one exact version in `[build-system] requires`
(it was an unpinned name), so a build box that accepts only exact pins can prepare the worker's
dependency set. An app that generated its worker `pyproject.toml` from an earlier release changes
that one line.

## Upgrading from 0.4.x

0.5.0 adds check 19, `declarations`. It reads every code snippet of the stack's rules and templates
and checks three things: each type a snippet uses is declared by a template of its target or of a
target it may depend on, by the stack's contract structures, by the data of the stack's worked
example, or by `scripts/declarations_allow.toml` (platform and library names only); a class that
conforms to an interface or protocol implements all of its members; and a constructor's labels and a
member access match the declaring template. Stack files are judged against the stack's own sources
only, never against an app's `product/`, so the result is the same in every app. In 0.5.x the findings
known at release were recorded in a baseline file that only shrank; 0.6.0 cleared them and removed
the record (see "Upgrading from 0.5.x"). Nothing in `config/` or `product/` changes.
See [Static scope of check 19](#static-scope-of-check-19) for the limits of implicit Python
type-alias detection, when to declare aliases explicitly and which checks to run on generated code.

0.5.0 also settles the rule snippets whose members disagreed with their templates (S-62). The rules now
show the templates' current shapes, and six templates gain the members their rules named: the Rust
SDK facade's `task_plan`, `refresh_plan`, `cancel_device_step` and `execute_device_step`; the run's pending approval; the
Swift SDK's `SdkError.notFound` and `SdkError.coreIncompatible`; the Kotlin SDK's `Diagnostics.lastCrash()` (with a default);
and two internal Kotlin SDK members. The audio upload's neutral route constant is `PATH_COVERS` in every
target. An app that generated code from 0.4.x keeps it; a type regenerated from 0.5.0 takes the new
members.

0.5.1 fixes the Kotlin SDK's text-entry strategy. In 0.5.0 `DeviceFactory` chose between the
input-method adapter (API 33 and later) and the set-text adapter while the graph was wired, before
Android attaches the accessibility service, so the input-method adapter was never used. The factory
now hands the controller a private `TextInputContract` delegate that makes the choice each time text
is entered; the text-entry guard still runs once, before either adapter. An app that generated its
Kotlin SDK from 0.5.0 regenerates `DeviceFactory`; nothing in `config/` or `product/` changes.

0.5.2 clears 675 of check 19's recorded findings (4762 remain). `ApprovalId` is a stack-own kernel
id beside `CorrelationId` (S-61), so an app's roster need not list it; the Kotlin SDK templates
declare `SdkResult`, `PortError`, `CoreError` and `DeviceError`; Swift ids are spelled `{Name}Id`
(`LoanId`, not `LoanID`); and the worked example lists the library-domain ids its snippets use.
An app that listed `ApprovalId` in `product/contracts/contract-inventory.toml [holds] kernel_ids`
may keep it or drop it; the kernel declares it either way.

## Upgrading from 0.5.x

0.6.0 makes check 19 strict (S-63). The stack's own findings are cleared to zero, and the recorded
baseline file and `check_config.py --write-declarations-baseline` are gone: any undeclared type,
incomplete conformance or wrong constructor label or member fails the check. The scan also reads
Kotlin `fun Name(` callables and `import ... as Alias`, the UniFFI binding names the Rust SDK's
bindings generate (a Rust `XError` is `XException` in Kotlin), and Python type aliases; a
`_cross_target` snippet resolves against the targets its rule binds. To get there the templates
declare the types their rules and other templates used: the Kotlin app's `:core:ui` components
(`SecureScreen`, `UpdateRequiredScreen`, `PermissionStep`, `ObserveEffects`, `StatusDot`) and the
Wear app's shared components; the Rust SDK binding records and `AgentError`; the Swift SDK's
`Diagnostics`, `DurationMillis`, `KernelConstants` and `SdkConfig` initialiser; and the Kotlin SDK's
`Conversation`, `PromotedTitle` and `Account.isEnabled`. Rules that named helpers no template had now
use the declared ones. `SecureScreen` holds `FLAG_SECURE` with a window-scoped count, so nested
secure screens keep the flag until the last one leaves, and it fails closed: with no host window it
composes nothing. The Swift SDK's `Diagnostics.lastCrash()` returns a `CrashReport` from the common
api, as the Kotlin SDK's does; `SdkConfig` gains a throwing initialiser in which `deskId` and
`receiptFooter` are required and every other default is a named constant; and the Rust SDK's
`AgentEventRecord` carries `account_id` on every known variant, as the UniFFI contract says, and
its `Unknown` carries both ids as optional. The Kotlin SDK's event hierarchies therefore declare
`correlationId: CorrelationId?` (known variants keep it non-null, `Unknown` may lack it) and
`ApprovalRequested` gains `accountId: UserId?`; a host that read `event.correlationId` from the
hierarchy type handles the null. The worked example adds a `LendingCategory`
vocabulary and a `ShelfListingDto`. An app that generated code from 0.5.x keeps it; a type regenerated
from 0.6.0 takes the new members. Nothing in `config/` or `product/` changes.

## Upgrading from 0.6.0

0.6.1 adds one line to the Python worker's manifest: `[tool.uv] build-constraint-dependencies`
repeats the exact `[build-system]` hatchling pin, so a uv source build, and a dependency-cache check
that requires build backends to be constrained, resolve the same backend. An app with a worker adds
the table to `workers/{worker_package}/pyproject.toml` and runs `uv lock`, which records the
constraint in the lock's `[manifest]` and changes no package. Nothing in `config/` or `product/`
changes.

## Upgrading from 0.6.1

0.6.2 makes check 19 read one more type position (S-64): a static call on a PascalCase receiver,
`X.member(` (with optional generic arguments), is a use of `X` in Swift, Kotlin, TypeScript and
Python, so an undeclared receiver is a K1 finding. A TypeScript namespace import (`import * as X`)
and a Python module import (`import X`, `import a.b as X`) bind a module and are never type uses.
The stack's own 64 such uses are cleared: platform names join their `scripts/declarations_allow.toml`
groups, and the stack types gain template declarations with concrete types. The Swift SDK's
`UniffiCoreFactory.create` now has one signature, `create(config:device:events:logs:) async throws`,
returning `any AgentCoreContract`, from the Rust SDK's UniFFI constructor, and the composition root
passes the three core-callback ports. The Kotlin app's `TopUpAmountValidator` has one entry point,
`validate(raw, limits, balance)`, and its architecture test names Konsist's `KoScope`. An app that
generated code from 0.6.x keeps it; a type regenerated from 0.6.2 takes the new shape. Nothing in
`config/` or `product/` changes.

## Upgrading from 0.6.2

0.7.0 enforces strict 4-layer Hexagonal DDD enclosure and non-skipping layer edges across all five
Rust workspaces (`contracts/`, `backend/`, `sdk/`, `desktop/`, `graphics/`; S-65): every crate under
`crates/` ends strictly in `/{domain,application,infrastructure,presentation}`, `presentation`
depends strictly on `application` (and same-layer `presentation`) only (removing `presentation ->
domain`), `domain` and `application` never touch `serde`, flat non-layered `crates/shared/{functionality}/`
owner crates are replaced by DDD shared capability modules (`crates/shared/{capability}/{domain,infrastructure}/`,
plus `application/` where presentation consumes a capability, `crates/shared/web/presentation/` for
axum/tower/tower-http, and `contracts/crates/shared/serialization/{presentation,infrastructure}/` for
wire vs infra `serde`), `contracts/crates/shared/kernel/` moves to `contracts/crates/shared/kernel/domain/`,
`contracts/crates/shared/api/application/` bridges `api/domain` to `api/presentation`, `rust-sdk`
renames its 4th layer `bindings` to `presentation`, and composition roots remain outside `crates/`
(`backend/src/{bootstrap,server,bin}/`, `sdk/src/`, `desktop/src-tauri/`, `graphics/{android-cdylib,webgpu-cdylib}/`).

Apps upgrading `product/` and `scripts/` from 0.6.2 must make three small updates:

1. In `product/contracts/contract-inventory.toml`:
   - rename `holds.shared_kernel` → `holds.shared_kernel_domain`,
   - replace `holds.shared_serialization` with `holds.shared_serialization_presentation` and `holds.shared_serialization_infrastructure`,
   - add `holds.shared_api_application` and the five `[api_application.{dtos,mappers,validators,errors,constants}]` tables (`files = [...]`).
2. In `product/product.toml`: for every `rust-sdk` `[[modules]]` row, replace `"bindings"` in `layers` with `"presentation"` (matching `exports = true`), and verify no Rust DDD module skips `"application"` between `"presentation"` and `"domain"`.
3. Copy the updated `stack/repo-scripts/check_boundaries.sh` and `stack/repo-scripts/check_module_files.sh` into `scripts/`.

## Upgrading from 0.7.0

0.8.0 eliminates the remaining structural exceptions from 0.7.0 so strict 4-layer Hexagonal DDD
holds with zero exceptions across all five Rust workspaces (`contracts/`, `backend/`, `sdk/`,
`graphics/`, `desktop/`; S-66):

- **Outbound wire DTO crate (`shared-api-infrastructure`)**: `contracts/` adds its 7th library
  crate at `contracts/crates/shared/api/infrastructure/`, serialized through
  `shared-serialization-infrastructure` (never `shared-serialization-presentation`, never `ts-rs`)
  with byte-for-byte wire JSON parity against `shared-api-presentation` verified by
  `contracts/xtask check-schemas`. Both temporary `infrastructure → presentation` wire exceptions
  are removed: `backend/crates/shared/llm/infrastructure` and
  `sdk/crates/shared/gateway/infrastructure` now consume `shared-api-infrastructure` (same-layer
  `infrastructure → infrastructure`), and no `sdk/` crate may import `shared-api-presentation`.
- **Cargo-enforced 4-layer DDD in `desktop/`**: `desktop/crates/shell/{domain,application,infrastructure,presentation}/`
  is extracted so `desktop/src-tauri/` becomes a pure composition root outside `crates/`.
  `shell-infrastructure` is the sole workspace member linking `{project}-core` via the C ABI and
  holding `extern "C"` blocks under `src/core/`, while `shell-presentation` (`commands/` and
  `ipc/`) depends strictly on `shell-application` plus `shared-{tauri,json}-presentation`.
- **Unconditional CI enforcement**: `repo-scripts/check_boundaries.sh` enforces
  `infrastructure → presentation` unconditionally across every workspace, resolves workspace
  dependency aliases and subtables, confines `shared-api-infrastructure` to
  `shared-gateway-infrastructure` in `sdk/` and `shared-llm-infrastructure`/`backend/xtask` in
  `backend/`, and confines `desktop/`'s `{project}-core` dependency and `extern "C"` blocks
  strictly to `desktop/crates/shell/infrastructure/`.

Apps upgrading `product/` and `scripts/` from 0.7.0 must make two updates:

1. In `product/contracts/contract-inventory.toml`: add `holds.shared_api_infrastructure` and the
   six `[api_infrastructure.{requests,responses,websocket,constants,dtos,errors}]` tables
   (`files = [...]`).
2. Copy the updated `stack/repo-scripts/{check_boundaries,check_module_files,rename}.sh` into
   `scripts/`.

## Upgrading from 0.8.0

0.9.0 makes the stack **clone-independent / subtree-optional** by adding the standalone Rust `hachi`
CLI (`cli/`), a single shared read-only versioned cache (`~/.cache/hachi/<version>-<hash>/stack/`), a scoped
stdio MCP server (`hachi mcp`), `HACHI_STACK_ROOT` support in `repo-scripts/*.sh`, `--stack-root`
support in `scripts/check_config.py`, and reusable agent skills under `skills/hachi/` (S-67).

Nothing in `config/` or `product/` changes, and legacy `git subtree` repos continue working
untouched on their own schedule. To migrate a legacy subtree repo to `hachi.toml`:

1. Install the CLI: `cargo install --git https://github.com/mikhilraj/hachi.git --locked hachi`.
2. Write `.code-generation-config/hachi.toml` pinning `repo` and `version = "v0.9.0"`, then run
   `hachi fetch` (optionally recording `sha256` from `hachi fetch --print-sha256`).
3. Remove the vendored `.code-generation-config/stack/` subtree and the copied
   `scripts/{check_boundaries,check_module_files,rename}.sh` files (keeping any custom
   `scripts/box_gate.sh`).
4. Update `Justfile` and CI workflows to call `hachi check`, `hachi boundaries`,
   `hachi module-files`, and `hachi rename --check`, and register `hachi mcp` in your coding agent
   (`skills/hachi/mcp-setup.md`).

## Upgrading from 0.9.0

0.10.0 brings both DDD SDK targets (`kotlin-sdk` and `swift-sdk`) up to strict S-65/S-66
zero-exception 4-layer Hexagonal DDD parity (`api → application → domain ← infrastructure`; S-68):

- **Zero `api → domain` layer skips**: `:sdk:shared:core:application` (Kotlin) and
  `{Project}SdkSharedCoreApplication` (Swift) now own `CoreFailure` (mapped from `CoreError`), and
  module `ApplicationError` wraps `CoreFailure` and maps `{Module}Error` internally so `:sdk:{module}:api`
  and `{Project}Sdk{Module}Api` depend strictly on `{module}:application`, kernel, `shared:common:api`,
  `shared:core:application`, and `shared:observability:application` — with zero `*:domain` or
  `*:infrastructure` imports. Public host products `:sdk:kernel` and `{Project}SdkKernel` remain
  unchanged.
- **No flat shared owners**:
  - `kotlin-sdk`: `:sdk:shared:ffi` → `:sdk:shared:ffi:infrastructure`
    (`android/sdk/shared/ffi/infrastructure/`, holding JNA, `jniLibs/`, and generated Kotlin bindings),
    `:sdk:shared:keystore` → `:sdk:shared:keystore:infrastructure`, and `:sdk:shared:observability`
    → `:sdk:shared:observability:{domain,application,infrastructure}`.
  - `swift-sdk`: `{Project}SdkSharedFFI` → `{Project}SdkSharedFFIInfrastructure`,
    `{Project}SdkSharedKeychain` → `{Project}SdkSharedKeychainInfrastructure`, and
    `{Project}SdkSharedObservability` → `{Project}SdkSharedObservability{Domain,Application,Infrastructure}`.
- **Unconditional CI enforcement**: `checkLayerEdges`, `ios/swift-sdk/Scripts/check_boundaries.py`,
  and `repo-scripts/check_boundaries.sh` unconditionally forbid flat `:sdk:shared:<name>` projects
  and `api → domain` / `api → infrastructure` edges.

Nothing in `config/` or `product/` changes. Apps with generated `android/sdk/` or `ios/swift-sdk/`
trees migrating from 0.9.0 must update their `Justfile` / `sdk/xtask` Kotlin FFI output paths to
`android/sdk/shared/ffi/infrastructure/`, rename the three flat shared modules in Gradle/SwiftPM,
introduce `CoreFailure` in `shared:core:application` / `SharedCoreApplication`, and (in legacy
subtree mode) recopy `repo-scripts/{check_boundaries,check_module_files,rename}.sh` into `scripts/`.

## Upgrading from 0.10.0

v0.10.1 hardens pin verification, cache access and gate execution. Rule lists support search
and pagination, and checklists support filtering. Check any local rule overrides against the
updated platform rules. Keep the kernel identifiers in the contract inventory aligned with
the Kotlin kernel and the vocabulary file list.

## Upgrading from 0.10.1

v0.11.0 adds architecture snapshots, MCP resources and the task pack, file check, diff review
and impact tools. Fetch the pinned stack before opening a session and pass an absolute
`repo_dir` to graph tools. Existing query calls continue to use `repo_path`.

## Upgrading from 0.11.0

v0.12.0 introduces the four prompts and `hachi.agent/v1` workflows. To opt in, start a
workflow and keep its token in the same session. Existing unguided calls need no changes.

## Upgrading from 0.12.0

v0.13.0 adds contract resolution, artifact inspection, product finalization, scaffolding,
rendering and documentation tools. Review the proposed operations and resolve open questions
before using generated files. Check module ownership and feature membership in the product
manifest and contracts.

## Upgrading from 0.13.0

v0.14.0 adds audit, stack-upgrade planning, trace and change-plan application. Apply defaults
to a dry run. Pass the complete plan and explicit approval to write. Progress notifications
and form elicitation are optional. Clients can continue to consume the final response alone.

## Upgrading from 0.14.0

v1.0.0 LTS preserves existing pins, product files, MCP tool signatures and prompts. No schema
conversion is required. Check the target capability matrix before generating Apple or Wear OS sources.
Swift `skeleton` mode now emits an empty declaration for matching primary types. Use `complete`
for the template body. A `swift-sdk` audit now reports `missing_layer` when a module has some
SwiftPM targets but lacks a declared sibling layer.
Audits now include WGSL module headers and recognize the Python worker's nested package layout.
Release archives include the CLI for macOS and Linux on Arm64 and x86-64. Verify the selected
archive against the release's `SHA256SUMS` before installing.

## Upgrading from 1.0.0

Stay on the 1.0.x maintenance track for security and correctness fixes. Pin the chosen patch,
rerun the configuration checks and review any target-specific findings. Existing 1.x clients
can ignore additional optional response fields.
