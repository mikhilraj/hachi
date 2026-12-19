# `wasm-runtime/` — file structure

Generated from the tree on disk. **77 files**: folder-structures 19, design-rules 20, code-structures 14, comment-structures 23, compliance 1.

```text
wasm-runtime/ (77 files)
├── code-structures/ (14 files)
│   ├── rust/ (6 files)
│   │   ├── cdylib/ (1 files)
│   │   │   └── lib.toml
│   │   └── modules/ (5 files)
│   │       └── _template/ (5 files)
│   │           ├── application/ (1 files)
│   │           │   └── use_case.toml
│   │           ├── domain/ (2 files)
│   │           │   ├── entity.toml
│   │           │   └── port.toml
│   │           ├── infrastructure/ (1 files)
│   │           │   └── adapter.toml
│   │           └── presentation/ (1 files)
│   │               └── wasm_export.toml
│   └── typescript/ (8 files)
│       └── worker/ (8 files)
│           ├── application_bridge.toml
│           ├── composition.toml
│           ├── domain_ports.toml
│           ├── domain_version.toml
│           ├── storage_adapter.toml
│           ├── timer_adapter.toml
│           ├── wasm_loader.toml
│           └── worker_entry.toml
├── comment-structures/ (23 files)
│   ├── comment-conventions/ (2 files)
│   │   ├── formatting.toml
│   │   └── none-vs-na.toml
│   ├── rust/ (16 files)
│   │   ├── application/ (4 files)
│   │   │   ├── function.toml
│   │   │   ├── module.toml
│   │   │   ├── struct.toml
│   │   │   └── trait.toml
│   │   ├── domain/ (4 files)
│   │   │   ├── function.toml
│   │   │   ├── module.toml
│   │   │   ├── struct.toml
│   │   │   └── trait.toml
│   │   ├── infrastructure/ (4 files)
│   │   │   ├── function.toml
│   │   │   ├── module.toml
│   │   │   ├── struct.toml
│   │   │   └── trait.toml
│   │   └── presentation/ (4 files)
│   │       ├── function.toml
│   │       ├── module.toml
│   │       ├── struct.toml
│   │       └── trait.toml
│   └── worker/ (5 files)
│       ├── file.toml
│       ├── function.toml
│       ├── method.toml
│       ├── type.toml
│       └── union.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (20 files)
│   ├── _cross_cutting/ (9 files)
│   │   ├── comment-conventions.toml
│   │   ├── error-handling.toml
│   │   ├── external-crates.toml
│   │   ├── file-naming.toml
│   │   ├── host-bridge.toml
│   │   ├── layer-dependencies.toml
│   │   ├── size-budgets.toml
│   │   ├── testing-strategy.toml
│   │   └── worker-isolation.toml
│   ├── application/ (2 files)
│   │   ├── _application_layer_rules.toml
│   │   └── orchestration.toml
│   ├── domain/ (3 files)
│   │   ├── _domain_layer_rules.toml
│   │   ├── models.toml
│   │   └── ports.toml
│   ├── infrastructure/ (3 files)
│   │   ├── _infrastructure_layer_rules.toml
│   │   ├── host-storage.toml
│   │   └── host-timers.toml
│   └── presentation/ (3 files)
│       ├── _presentation_layer_rules.toml
│       ├── wasm-bridge.toml
│       └── worker-rpc.toml
└── folder-structures/ (19 files)
    ├── application/ (2 files)
    │   ├── errors.toml
    │   └── orchestration.toml
    ├── domain/ (3 files)
    │   ├── errors.toml
    │   ├── interfaces.toml
    │   └── models.toml
    ├── infrastructure/ (3 files)
    │   ├── adapters.toml
    │   ├── host-storage.toml
    │   └── host-timers.toml
    ├── presentation/ (2 files)
    │   ├── exports.toml
    │   └── wasm-bridge.toml
    ├── worker/ (5 files)
    │   ├── application.toml
    │   ├── composition.toml
    │   ├── domain.toml
    │   ├── infrastructure.toml
    │   └── presentation.toml
    ├── cdylib.toml
    ├── dependency_owner.toml
    ├── workspace.toml
    └── xtask.toml
```
