# `goose-runtime/` — file structure

Generated from the tree on disk. **97 files**: folder-structures 18, design-rules 22, code-structures 20, comment-structures 36, compliance 1.

```text
goose-runtime/ (97 files)
├── code-structures/ (20 files)
│   └── goose/ (20 files)
│       ├── composition_root/ (3 files)
│       │   ├── main.toml
│       │   ├── umbrella.toml
│       │   └── wiring.toml
│       ├── modules/ (7 files)
│       │   └── _template/ (7 files)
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
│       │       ├── infrastructure/ (1 files)
│       │       │   └── adapters/ (1 files)
│       │       │       └── adapter.toml
│       │       └── presentation/ (1 files)
│       │           └── exports/ (1 files)
│       │               └── facade.toml
│       └── shared/ (10 files)
│           └── _template/ (10 files)
│               ├── application/ (2 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   └── orchestration/ (1 files)
│               │       └── use_case.toml
│               ├── dependency_owner/ (3 files)
│               │   ├── gateway_owner.toml
│               │   ├── owner_library.toml
│               │   └── storage_owner.toml
│               ├── domain/ (3 files)
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   ├── interfaces/ (1 files)
│               │   │   └── port.toml
│               │   └── models/ (1 files)
│               │       └── entity.toml
│               ├── infrastructure/ (1 files)
│               │   └── adapters/ (1 files)
│               │       └── adapter.toml
│               └── presentation/ (1 files)
│                   └── exports/ (1 files)
│                       └── facade.toml
├── comment-structures/ (36 files)
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (2 files)
│   │   ├── function.toml
│   │   └── module.toml
│   ├── modules/ (16 files)
│   │   └── _template/ (16 files)
│   │       ├── application/ (5 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── enum.toml
│   │       │   │   └── module.toml
│   │       │   └── orchestration/ (3 files)
│   │       │       ├── method.toml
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
│   │       ├── infrastructure/ (2 files)
│   │       │   └── adapters/ (2 files)
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       └── presentation/ (3 files)
│   │           └── exports/ (3 files)
│   │               ├── function.toml
│   │               ├── module.toml
│   │               └── struct.toml
│   └── shared/ (16 files)
│       └── _template/ (16 files)
│           ├── application/ (5 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   └── orchestration/ (3 files)
│           │       ├── method.toml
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
│           ├── infrastructure/ (2 files)
│           │   └── adapters/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           └── presentation/ (3 files)
│               └── exports/ (3 files)
│                   ├── function.toml
│                   ├── module.toml
│                   └── struct.toml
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
│   │   ├── portability.toml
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
│   │   └── gateway.toml
│   └── presentation/ (3 files)
│       ├── _presentation_layer_rules.toml
│       ├── errors.toml
│       └── exports.toml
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
    │   └── repositories.toml
    ├── presentation/ (3 files)
    │   ├── constants.toml
    │   ├── errors.toml
    │   └── exports.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    ├── goose_checks.toml
    └── workspace.toml
```
