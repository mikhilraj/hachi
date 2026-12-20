# `cpp-runtime/` — file structure

Generated from the tree on disk. **102 files**: folder-structures 18, design-rules 22, code-structures 21, comment-structures 40, compliance 1.

```text
cpp-runtime/ (102 files)
├── code-structures/ (21 files)
│   └── cpp/ (21 files)
│       ├── composition_root/ (2 files)
│       │   ├── umbrella.toml
│       │   └── wiring.toml
│       ├── modules/ (9 files)
│       │   └── _template/ (9 files)
│       │       ├── application/ (4 files)
│       │       │   ├── dtos/ (1 files)
│       │       │   │   └── view.toml
│       │       │   ├── errors/ (1 files)
│       │       │   │   └── error.toml
│       │       │   └── orchestration/ (2 files)
│       │       │       ├── handler.toml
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
│               ├── application/ (4 files)
│               │   ├── dtos/ (1 files)
│               │   │   └── view.toml
│               │   ├── errors/ (1 files)
│               │   │   └── error.toml
│               │   └── orchestration/ (2 files)
│               │       ├── handler.toml
│               │       └── use_case.toml
│               ├── dependency_owner/ (1 files)
│               │   └── owner_library.toml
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
├── comment-structures/ (40 files)
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── composition_root/ (2 files)
│   │   ├── function.toml
│   │   └── module.toml
│   ├── modules/ (18 files)
│   │   └── _template/ (18 files)
│   │       ├── application/ (7 files)
│   │       │   ├── dtos/ (2 files)
│   │       │   │   ├── module.toml
│   │       │   │   └── struct.toml
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── enum.toml
│   │       │   │   └── module.toml
│   │       │   └── orchestration/ (3 files)
│   │       │       ├── class.toml
│   │       │       ├── method.toml
│   │       │       └── module.toml
│   │       ├── domain/ (6 files)
│   │       │   ├── errors/ (2 files)
│   │       │   │   ├── enum.toml
│   │       │   │   └── module.toml
│   │       │   ├── interfaces/ (2 files)
│   │       │   │   ├── class.toml
│   │       │   │   └── module.toml
│   │       │   └── models/ (2 files)
│   │       │       ├── module.toml
│   │       │       └── struct.toml
│   │       ├── infrastructure/ (2 files)
│   │       │   └── adapters/ (2 files)
│   │       │       ├── class.toml
│   │       │       └── module.toml
│   │       └── presentation/ (3 files)
│   │           └── exports/ (3 files)
│   │               ├── class.toml
│   │               ├── function.toml
│   │               └── module.toml
│   └── shared/ (18 files)
│       └── _template/ (18 files)
│           ├── application/ (7 files)
│           │   ├── dtos/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   └── orchestration/ (3 files)
│           │       ├── class.toml
│           │       ├── method.toml
│           │       └── module.toml
│           ├── domain/ (6 files)
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   ├── interfaces/ (2 files)
│           │   │   ├── class.toml
│           │   │   └── module.toml
│           │   └── models/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── infrastructure/ (2 files)
│           │   └── adapters/ (2 files)
│           │       ├── class.toml
│           │       └── module.toml
│           └── presentation/ (3 files)
│               └── exports/ (3 files)
│                   ├── class.toml
│                   ├── function.toml
│                   └── module.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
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
    ├── cmake_checks.toml
    ├── composition_root.toml
    ├── dependency_owner.toml
    └── workspace.toml
```
