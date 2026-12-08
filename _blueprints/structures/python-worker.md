# `python-worker/` — file structure

Generated from the tree on disk. **72 files**: folder-structures 25, design-rules 16, code-structures 17, comment-structures 13, compliance 1.

```text
python-worker/ (72 files)
├── code-structures/ (17 files)
│   └── python/ (17 files)
│       ├── modules/ (12 files)
│       │   └── _template/ (12 files)
│       │       ├── api/ (4 files)
│       │       │   ├── dependencies.toml
│       │       │   ├── main.toml
│       │       │   ├── routes.toml
│       │       │   └── schemas.toml
│       │       ├── application/ (4 files)
│       │       │   ├── errors.toml
│       │       │   ├── ports.toml
│       │       │   ├── services.toml
│       │       │   └── sessions.toml
│       │       ├── infrastructure/ (3 files)
│       │       │   ├── clients.toml
│       │       │   ├── config.toml
│       │       │   └── http.toml
│       │       └── tools.toml
│       └── shared/ (5 files)
│           └── _template/ (5 files)
│               ├── observability/ (1 files)
│               │   └── logging.toml
│               ├── testing/ (2 files)
│               │   ├── conftest.toml
│               │   └── tests.toml
│               └── tooling/ (2 files)
│                   ├── pyproject.toml
│                   └── ruff.toml
├── comment-structures/ (13 files)
│   └── python/ (13 files)
│       ├── modules/ (9 files)
│       │   └── _template/ (9 files)
│       │       ├── api/ (3 files)
│       │       │   ├── routes/ (2 files)
│       │       │   │   ├── class.toml
│       │       │   │   └── module.toml
│       │       │   └── schemas/ (1 files)
│       │       │       └── dataclass.toml
│       │       ├── application/ (4 files)
│       │       │   ├── services/ (2 files)
│       │       │   │   ├── class.toml
│       │       │   │   └── method.toml
│       │       │   └── sessions/ (2 files)
│       │       │       ├── class.toml
│       │       │       └── method.toml
│       │       └── infrastructure/ (2 files)
│       │           ├── clients/ (1 files)
│       │           │   └── class.toml
│       │           └── config/ (1 files)
│       │               └── dataclass.toml
│       └── shared/ (4 files)
│           └── _template/ (4 files)
│               ├── observability/ (1 files)
│               │   └── logging/ (1 files)
│               │       └── module.toml
│               ├── testing/ (1 files)
│               │   └── conftest/ (1 files)
│               │       └── module.toml
│               └── tooling/ (2 files)
│                   ├── pyproject/ (1 files)
│                   │   └── module.toml
│                   └── ruff/ (1 files)
│                       └── module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (16 files)
│   ├── _cross_cutting/ (13 files)
│   │   ├── build/ (1 files)
│   │   │   └── tooling.toml
│   │   ├── configuration/ (1 files)
│   │   │   └── env.toml
│   │   ├── dependencies/ (1 files)
│   │   │   └── external-dependencies.toml
│   │   ├── error-handling/ (1 files)
│   │   │   └── errors.toml
│   │   ├── naming/ (1 files)
│   │   │   └── naming.toml
│   │   ├── observability/ (1 files)
│   │   │   └── logging.toml
│   │   ├── organization/ (2 files)
│   │   │   ├── server-tools.toml
│   │   │   └── worker-contract.toml
│   │   ├── security/ (1 files)
│   │   │   └── redaction-handoff.toml
│   │   ├── testing/ (1 files)
│   │   │   └── testing-strategy.toml
│   │   ├── type-system/ (1 files)
│   │   │   └── type-hints.toml
│   │   ├── constants-placement.toml
│   │   └── layer-dependencies.toml
│   ├── api/ (1 files)
│   │   └── _api_layer_rules.toml
│   ├── application/ (1 files)
│   │   └── _application_layer_rules.toml
│   └── infrastructure/ (1 files)
│       └── _infrastructure_layer_rules.toml
└── folder-structures/ (25 files)
    ├── api/ (6 files)
    │   ├── dependencies.toml
    │   ├── main.toml
    │   ├── routes.toml
    │   ├── schemas.toml
    │   ├── tool_routes.toml
    │   └── tool_schemas.toml
    ├── application/ (7 files)
    │   ├── errors.toml
    │   ├── models.toml
    │   ├── ports.toml
    │   ├── services.toml
    │   ├── sessions.toml
    │   ├── tool_ports.toml
    │   └── tool_services.toml
    ├── constants/ (2 files)
    │   ├── tools.toml
    │   └── worker_contract.toml
    ├── infrastructure/ (6 files)
    │   ├── config.toml
    │   ├── http.toml
    │   ├── signing.toml
    │   ├── speech.toml
    │   ├── telephony.toml
    │   └── tools.toml
    ├── observability/ (1 files)
    │   └── logging.toml
    ├── testing/ (1 files)
    │   └── unit.toml
    └── tooling/ (2 files)
        ├── pyproject.toml
        └── ruff.toml
```
