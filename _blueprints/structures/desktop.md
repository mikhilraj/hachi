# `desktop/` — file structure

Generated from the tree on disk. **137 files**: folder-structures 15, design-rules 46, code-structures 34, comment-structures 41, compliance 1.

```text
desktop/ (137 files)
├── code-structures/ (34 files)
│   └── rust/ (34 files)
│       ├── build/ (3 files)
│       │   ├── msix_manifest.toml
│       │   ├── nsis_script.toml
│       │   └── tauri_config.toml
│       ├── modules/ (21 files)
│       │   └── _template/ (21 files)
│       │       ├── app/ (2 files)
│       │       │   ├── composition_root.toml
│       │       │   └── window_and_tray.toml
│       │       ├── application/ (1 files)
│       │       │   └── state.toml
│       │       ├── commands/ (2 files)
│       │       │   ├── command.toml
│       │       │   └── error.toml
│       │       ├── core/ (6 files)
│       │       │   ├── adapter.toml
│       │       │   ├── callbacks.toml
│       │       │   ├── events.toml
│       │       │   ├── handle.toml
│       │       │   ├── json.toml
│       │       │   └── port.toml
│       │       ├── ipc/ (4 files)
│       │       │   ├── commands.toml
│       │       │   ├── errors.toml
│       │       │   ├── events.toml
│       │       │   └── version.toml
│       │       └── platform/ (6 files)
│       │           ├── keyring.toml
│       │           ├── logging.toml
│       │           ├── notifications.toml
│       │           ├── paths.toml
│       │           ├── single_instance.toml
│       │           └── startup.toml
│       ├── shared/ (9 files)
│       │   └── _template/ (9 files)
│       │       └── dependency_owner/ (9 files)
│       │           ├── json_infrastructure_owner.toml
│       │           ├── json_owner.toml
│       │           ├── logging_application_owner.toml
│       │           ├── logging_domain_owner.toml
│       │           ├── logging_owner.toml
│       │           ├── platform_domain_owner.toml
│       │           ├── platform_owner.toml
│       │           ├── tauri_infrastructure_owner.toml
│       │           └── tauri_owner.toml
│       └── testing/ (1 files)
│           └── fake_core.toml
├── comment-structures/ (41 files)
│   ├── build/ (3 files)
│   │   ├── msix_manifest.toml
│   │   ├── nsis_script.toml
│   │   └── tauri_config.toml
│   └── modules/ (38 files)
│       └── _template/ (38 files)
│           ├── app/ (4 files)
│           │   ├── composition_root/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   └── window_and_tray/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── application/ (2 files)
│           │   └── state/ (2 files)
│           │       ├── module.toml
│           │       └── struct.toml
│           ├── commands/ (4 files)
│           │   ├── command/ (2 files)
│           │   │   ├── function.toml
│           │   │   └── module.toml
│           │   └── error/ (2 files)
│           │       ├── enum.toml
│           │       └── module.toml
│           ├── core/ (10 files)
│           │   ├── adapter/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── callbacks/ (2 files)
│           │   │   ├── function.toml
│           │   │   └── module.toml
│           │   ├── events/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── handle/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   └── port/ (2 files)
│           │       ├── module.toml
│           │       └── trait.toml
│           ├── ipc/ (6 files)
│           │   ├── commands/ (2 files)
│           │   │   ├── module.toml
│           │   │   └── struct.toml
│           │   ├── errors/ (2 files)
│           │   │   ├── enum.toml
│           │   │   └── module.toml
│           │   └── events/ (2 files)
│           │       ├── enum.toml
│           │       └── module.toml
│           └── platform/ (12 files)
│               ├── keyring/ (2 files)
│               │   ├── module.toml
│               │   └── trait.toml
│               ├── logging/ (2 files)
│               │   ├── module.toml
│               │   └── struct.toml
│               ├── notifications/ (2 files)
│               │   ├── module.toml
│               │   └── trait.toml
│               ├── paths/ (2 files)
│               │   ├── function.toml
│               │   └── module.toml
│               ├── single_instance/ (2 files)
│               │   ├── module.toml
│               │   └── struct.toml
│               └── startup/ (2 files)
│                   ├── module.toml
│                   └── trait.toml
├── compliance-test-prompts-for-llm-agent/ (1 files)
│   └── design-rules-compliance-prompts.md
├── design-rules/ (46 files)
│   ├── _cross_cutting/ (30 files)
│   │   ├── comment-conventions/ (5 files)
│   │   │   ├── date-format.toml
│   │   │   ├── formatting.toml
│   │   │   ├── inline-comments.toml
│   │   │   ├── none-vs-na.toml
│   │   │   └── prefixes.toml
│   │   ├── dependencies/ (2 files)
│   │   │   ├── external-dependencies.toml
│   │   │   └── external-dependency-wrapping.toml
│   │   ├── error-handling/ (2 files)
│   │   │   ├── core-errors-and-propagation.toml
│   │   │   └── ipc-errors.toml
│   │   ├── ipc/ (1 files)
│   │   │   └── command-and-event-contract.toml
│   │   ├── naming/ (3 files)
│   │   │   ├── file-naming.toml
│   │   │   ├── function-naming.toml
│   │   │   └── type-naming.toml
│   │   ├── observability/ (1 files)
│   │   │   └── logging-and-correlation.toml
│   │   ├── organization/ (2 files)
│   │   │   ├── folder-structure-rules.toml
│   │   │   └── new-project-setup.toml
│   │   ├── platform/ (5 files)
│   │   │   ├── accessibility.toml
│   │   │   ├── linux-support.toml
│   │   │   ├── notifications-tray-and-startup.toml
│   │   │   ├── packaging-and-signing.toml
│   │   │   └── windows-support.toml
│   │   ├── security/ (3 files)
│   │   │   ├── capabilities-and-acl.toml
│   │   │   ├── model-opacity-and-single-client-path.toml
│   │   │   └── secrets-and-keyring.toml
│   │   ├── testing/ (1 files)
│   │   │   └── testing-strategy.toml
│   │   ├── constants-placement.toml
│   │   ├── layer-dependencies.toml
│   │   ├── no-inline-literals.toml
│   │   ├── primitive-wrapping.toml
│   │   └── separation-of-concerns.toml
│   ├── app/ (3 files)
│   │   ├── _app_layer_rules.toml
│   │   ├── composition_root.toml
│   │   └── window_and_tray.toml
│   ├── application/ (1 files)
│   │   └── _application_layer_rules.toml
│   ├── build/ (2 files)
│   │   ├── nsis-and-appinstaller.toml
│   │   └── tauri-and-msix.toml
│   ├── commands/ (3 files)
│   │   ├── _commands_layer_rules.toml
│   │   ├── commands.toml
│   │   └── errors.toml
│   ├── core/ (3 files)
│   │   ├── _core_layer_rules.toml
│   │   ├── callbacks-and-events.toml
│   │   └── port-and-adapter.toml
│   ├── ipc/ (2 files)
│   │   ├── _ipc_layer_rules.toml
│   │   └── contract.toml
│   └── platform/ (2 files)
│       ├── _platform_layer_rules.toml
│       └── adapters.toml
└── folder-structures/ (15 files)
    ├── app/ (2 files)
    │   ├── composition_root.toml
    │   └── window_and_tray.toml
    ├── application/ (1 files)
    │   └── state.toml
    ├── build/ (1 files)
    │   └── packaging.toml
    ├── commands/ (2 files)
    │   ├── command.toml
    │   └── error.toml
    ├── core/ (5 files)
    │   ├── adapter.toml
    │   ├── callbacks.toml
    │   ├── events.toml
    │   ├── handle.toml
    │   └── port.toml
    ├── ipc/ (1 files)
    │   └── contract.toml
    ├── platform/ (1 files)
    │   └── adapters.toml
    ├── dependency_owner.toml
    └── workspace.toml
```
