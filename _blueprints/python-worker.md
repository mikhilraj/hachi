# python-worker — the media relay (target `python-worker`)

Stack blueprint. The generated config under `stack/python-worker/` is the source of truth for the stack; this file keeps the design rationale. Product sections live in `product/_blueprints/` (split step 9).

Arbiter: `stack/_blueprints/_cross_target.md`. Where this blueprint and `_cross_target` disagree, `_cross_target` wins.
This blueprint is the authority for the target folder `.code-generation-config/stack/python-worker/`, whose files
generate `workers/{worker_package}/`. It follows `_cross_target.md` §11 (the worker's binding rules), L-92 (the transport),
L-111 (media relay, no model calls), L-118 (this target's row) and D15 (in-region only).

**Status: generated** (24th-Oct-2026). The registry row `python-worker` is `active` in this deployment
(whether it is active is product data, `product/product.toml [targets] active`, L-118); the build
`workers` joins the Justfile fan-out and CI when it is.

## 1. Role and scope

The worker handles raw call audio for the app's voice-pipeline features (the app's data:
`product/features/feature-scope.toml`), which the Rust backend cannot hold: a Python media process
terminates the telephony media stream, runs speech-to-text and text-to-speech through in-region
providers, and forwards transcripts to the backend.

It owns:
- HTTP control from the backend (start and stop a media session for a call session) — L-92;
- the telephony media leg (Pipecat pipeline; the telephony provider's media transport);
- in-region speech-to-text and text-to-speech calls (the launch provider set is product data,
  `product/contracts/providers.toml`);
- HMAC-signed webhooks back to the backend (transcript segments, session lifecycle).

It does not own:
- any model call: it is a relay, and the decision model stays in the backend (L-111);
- redaction: its transcripts reach the backend's redaction subsystem (point 2 of `_cross_target` §9.2.6)
  before any model, TTS or log use (L-111);
- persistence, the client wire contract (`/api/v1`), or any client surface;
- auth of end users: the backend controls it.

Runtime: one Python process per deployment, FastAPI/uvicorn for the control API and webhook sending; the
telephony and speech providers are reached over `httpx` through one owner module.

## 2. Project layout

```
workers/{worker_package}/
├── pyproject.toml          # project metadata, deps, ruff, mypy (strict), pytest
├── ruff.toml               # the lint/format rule set
├── README.md
├── src/{worker_package}/
│   ├── __init__.py
│   ├── main.py             # the app factory and uvicorn entry (api layer)
│   ├── api/                # FastAPI routers, pydantic schemas, dependencies
│   ├── application/        # session orchestration, ports, errors
│   ├── constants/          # worker_contract.py and errors.py, the shared spellings
│   └── infrastructure/     # telephony, speech, http, config, signing
└── tests/                  # pytest suites, conftest, fakes
```

`{worker_package}` is the project's worker name, lowercase snake_case (`{project}_worker` at scaffold). A module is one
`.py` file or one package; packages have `__init__.py` and re-export their public names.

## 3. Layer model

| layer | may import | must not import |
|---|---|---|
| `api` | `application`, `infrastructure` (wiring only), stdlib, fastapi, pydantic | — |
| `application` | `application`, stdlib, `typing.Protocol` ports | `api`, `infrastructure`, fastapi, httpx, telephony or speech SDKs |
| `infrastructure` | `application` ports, stdlib, httpx, provider SDKs | `api` |

Dependency direction: `api → application`; `infrastructure → application` (it implements the ports);
`api → infrastructure` only in `main.py`/dependency providers. `application` imports no concrete provider.

## 4. Category inventory

| layer | categories |
|---|---|
| `api` | `routes` (FastAPI routers), `schemas` (pydantic request/response models), `dependencies` (DI providers), `main` (app factory) |
| `application` | `services` (session orchestration), `ports` (Protocols for telephony/speech/signing), `models` (dataclasses), `errors` (typed exceptions) |
| `infrastructure` | `telephony` (media transport), `speech` (STT/TTS clients), `http` (one httpx client owner), `config` (env settings), `signing` (HMAC) |
| shared | `observability` (logging setup), `testing` (conftest and fakes), `tooling` (pyproject, ruff) |

## 5. Dependency firewall

Allowed third-party: `anyio`, `fastapi`, `uvicorn`, `httpx`, `idna`, `pydantic`, `pydantic-settings`, and the
speech provider's package or the telephony provider's package only if that provider has no HTTP API.
Conditional, owner-only additions: the media-pipeline library, owned by `infrastructure/telephony/` and
imported only there when a provider needs it (a release whose locked closure holds no banned family),
and the three server-tool runtimes (render, extract and OCR), each owned by its one adapter module and
imported or executed only there and only lazily — an OCR executable is a system package, not a Python
dependency — so a deployment without one still boots.
Everything else is reached through stdlib or these owners.

Banned, compliance-scanned: any model-provider SDK or HTTP call to a model provider (a vendor word of
`product/contracts/providers.toml [grep_patterns] provider_words`, and provider hosts in code); ORMs
and database clients; Redis/Kafka clients;
JWT libraries; `requests` (httpx is the one HTTP client); `eval`/`exec`; a model name, provider word or prompt
in code or logs.

Secrets: only `{PROJECT}_*` environment keys; never in the repo, never logged. The worker signs webhooks with a
secret shared with the backend at deployment (L-92).

## 6. Element types and comment syntax

Python docstrings, PEP 257 plus Google-style sections. Every module has a module docstring carrying the eight
stakeholder lines (`Created_on`, `Created_by`, `Updated_on`, `Updated_by`, `Reviewed_by`, `Review_date`,
`Domain_expert`, `Related_tickets`), factually filled from `config/`. Classes, dataclasses, functions and
methods carry a docstring with `Args`, `Returns`, `Raises` where they apply. Inline comments explain why, never
what. `# [confirm]` appears only for the product's legal phase dates (`product/contracts/privacy.toml
[data_protection]`).

Element kinds: `module`, `class`, `dataclass`, `function`, `method`, `enum`, `exception`, `constant`,
`test_module`.

## 7. File inventory

| sub-folder | files |
|---|---:|
| `folder-structures/` | 25 |
| `design-rules/` | 16 |
| `code-structures/python/` | 17 |
| `comment-structures/python/` | 13 |
| `compliance-test-prompts-for-llm-agent/` | 1 |
| **total** | **72** |

### 7.1 folder-structures/ (25)

`api/{dependencies,main,routes,schemas,tool_routes,tool_schemas}.toml`,
`application/{errors,models,ports,services,sessions,tool_ports,tool_services}.toml`,
`constants/{tools,worker_contract}.toml`,
`infrastructure/{config,http,signing,speech,telephony,tools}.toml`, `observability/logging.toml`,
`testing/unit.toml`, `tooling/{pyproject,ruff}.toml`.

### 7.2 design-rules/ (16)

`_cross_cutting/{layer-dependencies,constants-placement}.toml`,
`_cross_cutting/dependencies/external-dependencies.toml`,
`_cross_cutting/error-handling/errors.toml`, `_cross_cutting/observability/logging.toml`,
`_cross_cutting/security/redaction-handoff.toml`, `_cross_cutting/configuration/env.toml`,
`_cross_cutting/organization/{server-tools,worker-contract}.toml`, `_cross_cutting/naming/naming.toml`,
`_cross_cutting/type-system/type-hints.toml`, `_cross_cutting/build/tooling.toml`,
`_cross_cutting/testing/testing-strategy.toml`, `api/_api_layer_rules.toml`,
`application/_application_layer_rules.toml`, `infrastructure/_infrastructure_layer_rules.toml`.

### 7.3 code-structures/python/ (17)

`modules/_template/api/{dependencies,main,routes,schemas}.toml`,
`modules/_template/application/{errors,ports,services,sessions}.toml`,
`modules/_template/infrastructure/{clients,config,http}.toml`, `modules/_template/tools.toml`,
`shared/_template/observability/logging.toml`, `shared/_template/testing/{conftest,tests}.toml`,
`shared/_template/tooling/{pyproject,ruff}.toml`.

### 7.4 comment-structures/python/ (13)

One template per element kind, mirroring the code templates: `modules/_template/api/routes/{module,class}.toml`,
`modules/_template/api/schemas/dataclass.toml`,
`modules/_template/application/services/{class,method}.toml`,
`modules/_template/application/sessions/{class,method}.toml`,
`modules/_template/infrastructure/clients/class.toml`,
`modules/_template/infrastructure/config/dataclass.toml`,
`shared/_template/observability/logging/module.toml`, `shared/_template/testing/conftest/module.toml`,
`shared/_template/tooling/pyproject/module.toml`.

### 7.5 compliance-test-prompts-for-llm-agent/ (1)

`design-rules-compliance-prompts.md`: the scan roots (`workers/{worker_package}/src/`, `workers/{worker_package}/tests/`,
`workers/{worker_package}/pyproject.toml`, `workers/{worker_package}/ruff.toml`), one row per `rule_id` (16), the usage
instructions and the master prompt naming `.code-generation-config/stack/python-worker/design-rules/` and, for
inherited rules, `.code-generation-config/stack/_cross_target/design-rules/`.

## 8. Depth calibration

| sub-folder | match these rust-backend files in depth and shape |
|---|---|
| folder-structures | `folder-structures/domain/errors.toml` (35 lines: `[category]`, `[paths]`, `[files]`, `[structure]`, `[examples]`) |
| design-rules, cross-cutting | `_cross_cutting/layer-dependencies.toml` (84 lines), `dependencies/external-dependency-wrapping.toml` (192), `comment-conventions/formatting.toml` (97): `[metadata]`, `[rule]`, topic tables, `[quick_check]`, ✅/❌ examples |
| design-rules, layer | `design-rules/domain/_domain_layer_rules.toml` (95 lines): `[cross_cutting] must_read`, `[*_rules]`, `[allowed_*]`, `[forbidden_*]`, `[quick_checklist]` |
| code-structures | `code-structures/rust/modules/_template/domain/errors.toml` (689 lines) for a template with a complete example |
| comment-structures | `comment-structures/modules/_template/domain/errors/enum.toml` (210) for class/dataclass; `application/orchestration/services/method.toml` (407) for method/function; `domain/errors/module.toml` (292) for the module block |
| compliance | `compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md` (130 lines): scan roots, one row per rule, usage, master prompt |

## 9. Boundary obligations

- **Transport (L-92).** HTTP control from the backend to the worker (start/stop a media session) plus
  HMAC-signed webhooks from the worker to the backend. No WebSocket stream from the backend. The worker carries
  `WORKER_PROTOCOL_VERSION` with a pytest parity assertion against the backend's constant; a mismatch fails the
  session at the health call.
- **Media relay (L-111).** No model provider is called anywhere in `workers/`; a transcript goes to the backend,
  whose redaction subsystem processes it before the decision model, TTS or a log line. No audio, transcript or
  phone number is logged or stored by the worker beyond the live session.
- **Residency (D15).** Only in-region providers; no cross-border endpoint.
- **Logging.** Only `_cross_target` §9.2.7's allow-listed fields; no audio, transcript, phone number or secret.
- **Configuration.** `{PROJECT}_*` environment keys only; no file-based secrets.
- **Build.** `workers` joins `repo.toml [justfile_recipes.fan_out.workers]` (ruff check/format, mypy strict,
  pytest) and `[ci.jobs.workers]`; the target is verified by `check_config.py --binds python-worker`.

## 10. Decisions and assumptions

- L-118 (this target), L-92 (transport, HMAC, protocol version), L-111 (relay, no model), L-110 (registry),
  D15 (residency); the provider set is product data (`product/contracts/providers.toml`).
- The worker is temporary: Pipecat's role may be replaced; the contract and the rules are what stay.
- Python 3.12+; ruff for lint and format; mypy strict; pytest with pytest-asyncio for the control endpoints.
- The worker has no database and no queue: it holds one live media session per call and forwards events.

## 11. Out of scope

- The backend's internal contract versioning and its wire structs (backend-owned).
- The staff console, the iOS targets, and phase-2 modules.
- Provider choice beyond the launch set; a replacement provider is a deployment change.

## 12. Revision notes

History moved out of the published stack.
