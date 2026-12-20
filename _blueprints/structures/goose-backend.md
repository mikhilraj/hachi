# `goose-backend/` — file structure

Generated from the tree on disk. **110 files**: folder-structures 18, design-rules 22, code-structures 25, comment-structures 44, compliance 1.

```text
goose-backend/ (110 files)
├── code-structures/ (25 files)
│   └── goose/ (25 files)
│       ├── composition_root/ (2 files)
│       │   ├── main.toml
│       │   └── wiring.toml
│       ├── modules/ (9 files)
│       │   └── _template/ (9 files)
│       │       ├── application/ (2 files)
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   └── orchestration/ (1 files)
│       │       │       └── use_case.toml
│       │       ├── domain/ (3 files)
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   ├── interfaces/ (1 files)
│       │       │   │   └── port.toml
│       │       │   └── models/ (1 files)
│       │       │       └── entity.toml
│       │       ├── infrastructure/ (2 files)
│       │       │   ├── adapters/ (1 files)
│       │       │   │   └── adapter.toml
│       │       │   └── persistence/ (1 files)
│       │       │       └── repository.toml
│       │       └── presentation/ (2 files)
│       │           ├── endpoints/ (1 files)
│       │           │   └── controller.toml
│       │           └── errors/ (1 files)
│       │               └── error_mapper.toml
│       └── shared/ (14 files)
│           └── _template/ (14 files)
│               ├── application/ (2 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   └── orchestration/ (1 files)
│               │       └── use_case.toml
│               ├── dependency_owner/ (5 files)
│               │   ├── db_owner.toml
│               │   ├── json_codec_owner.toml
│               │   ├── json_response_owner.toml
│               │   ├── owner_target.toml
│               │   └── web_owner.toml
│               ├── domain/ (3 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   ├── interfaces/ (1 files)
│               │   │   └── port.toml
│               │   └── models/ (1 files)
│               │       └── entity.toml
│               ├── infrastructure/ (2 files)
│               │   ├── adapters/ (1 files)
│               │   │   └── adapter.toml
│               │   └── persistence/ (1 files)
│               │       └── repository.toml
│               └── presentation/ (2 files)
│                   ├── endpoints/ (1 files)
│                   │   └── controller.toml
│                   └── errors/ (1 files)
│                       └── error_mapper.toml
├── comment-structures/ (44 files)
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (2 files)
│   │   ├── function.toml
│   │   └── module.toml
│   ├── modules/ (20 files)
│   │   └── _template/ (20 files)
│   │       ├── application/ (5 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── enum.toml
│   │       │   │   └── module.toml
│   │       │   └── orchestration/ (3 files)
│   │       │       ├── function.toml
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       ├── domain/ (6 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── enum.toml
│   │       │   │   └── module.toml
│   │       │   ├── interfaces/ (2 files)
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   └── models/ (2 files)
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       ├── infrastructure/ (4 files)
│   │       │   ├── adapters/ (2 files)
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   └── persistence/ (2 files)
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       └── presentation/ (5 files)
│   │           ├── endpoints/ (3 files)
│   │           │   ├── function.toml
│   │           │   ├── module.toml
│   │           │   └── struct.toml
│   │           └── errors/ (2 files)
│   │               ├── function.toml
│   │               └── module.toml
│   └── shared/ (20 files)
│       └── _template/ (20 files)
│           ├── application/ (5 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   └── orchestration/ (3 files)
│           │       ├── function.toml
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── domain/ (6 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   ├── interfaces/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   └── models/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── infrastructure/ (4 files)
│           │   ├── adapters/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   └── persistence/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           └── presentation/ (5 files)
│               ├── endpoints/ (3 files)
│               │   ├── function.toml
│               │   ├── module.toml
│               │   └── struct.toml
│               └── errors/ (2 files)
│                   ├── function.toml
│                   └── module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── compliance-prompt.md
├── design-rules/ (22 files)
│   ├── _cross_cutting/ (9 files)
│   │   ├── comment-conventions.toml
│   │   ├── constants-placement.toml
│   │   ├── error-handling.toml
│   │   ├── external-dependencies.toml
│   │   ├── file-naming.toml
│   │   ├── layer-dependencies.toml
│   │   ├── memory-and-event-loop.toml
│   │   ├── separation-of-concerns.toml
│   │   └── testing-strategy.toml
│   ├── application/ (3 files)
│   │   ├── _application_layer_rules.toml
│   │   ├── errors.toml
│   │   └── orchestration.toml
│   ├── domain/ (4 files)
│   │   ├── _domain_layer_rules.toml
│   │   ├── errors.toml
│   │   ├── interfaces.toml
│   │   └── models.toml
│   ├── infrastructure/ (3 files)
│   │   ├── _infrastructure_layer_rules.toml
│   │   ├── adapters.toml
│   │   └── persistence.toml
│   └── presentation/ (3 files)
│       ├── _presentation_layer_rules.toml
│       ├── endpoints.toml
│       └── errors.toml
└── folder-structures/ (18 files)
    ├── application/ (4 files)
    │   ├── constants.toml
    │   ├── dtos.toml
    │   ├── errors.toml
    │   └── orchestration.toml
    ├── domain/ (4 files)
    │   ├── constants.toml
    │   ├── errors.toml
    │   ├── interfaces.toml
    │   └── models.toml
    ├── infrastructure/ (3 files)
    │   ├── adapters.toml
    │   ├── constants.toml
    │   └── persistence.toml
    ├── presentation/ (3 files)
    │   ├── constants.toml
    │   ├── endpoints.toml
    │   └── errors.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    ├── goose_tooling.toml
    └── root.toml
```
