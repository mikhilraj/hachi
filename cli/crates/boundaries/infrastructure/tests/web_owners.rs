#[path = "support/inspection.rs"]
mod inspection;

use inspection::{inspect, inspect_with_policy};

const MANIFEST: &str = "ts-sdk/package.json";
const DOMAIN: &str = "ts-sdk/src/modules/books/domain/index.ts";
const API: &str = "ts-sdk/src/modules/books/api/index.ts";
const OWNER: &str = "ts-sdk/src/shared/validation/infrastructure/index.ts";
const DEPS: &str = r#"{
  "dependencies":{"@vendor/schema":"1.0.0","renamed":"npm:@vendor/schema@1"},
  "optionalDependencies":{"opt":"1.0.0"},
  "peerDependencies":{"peer":"1.0.0"},
  "devDependencies":{"tools":"1.0.0"}
}"#;

#[test]
fn hash_alias_preserves_the_key_but_discards_queries_and_fragments() {
    for (config, importer, allowed, denied) in [
        (
            "ts-sdk/tsconfig.json",
            API,
            "modules/books/application",
            "modules/books/domain",
        ),
        (
            "web/apps/web/tsconfig.json",
            "web/apps/web/src/features/books/index.ts",
            "entities/item",
            "features/loans",
        ),
        (
            "web/extensions/browser-extension/tsconfig.json",
            "web/extensions/browser-extension/src/popup/ui.ts",
            "shared/protocol",
            "background/router",
        ),
        (
            "wasm/worker/tsconfig.json",
            "wasm/worker/src/presentation/index.ts",
            "application",
            "domain",
        ),
    ] {
        let paths = r##"{"compilerOptions":{"paths":{"#yes":["./src/ALLOWED/index.ts"],"#no":["./src/DENIED/index.ts"],"@no":["./src/DENIED/index.ts"],"#src/*":["./src/*"]}}}"##
            .replace("ALLOWED", allowed).replace("DENIED", denied);
        for import in ["#yes", "#yes?raw#x", "#unknown"] {
            let source = format!("import '{import}';");
            let issues = inspect(&[(config, &paths), (importer, &source)]);
            assert!(issues.is_empty(), "{importer} {import}: {issues:?}");
        }
        for import in [
            "#no",
            "#no#x#y",
            "#no?raw#x",
            &format!("#src/{denied}/index.ts"),
            "@no#x",
        ] {
            let source = format!("export * from '{import}';");
            let files = [(config, paths.as_str()), (importer, source.as_str())];
            let issues = inspect(&files);
            assert!(
                issues.iter().any(|m| m.starts_with(importer)),
                "{importer} {import}: {issues:?}"
            );
            assert_eq!(
                inspect_with_policy(&files, false).is_empty(),
                import.starts_with('#')
            );
        }
    }
}

#[test]
fn sdk_runtime_packages_must_be_behind_shared_infrastructure() {
    for path in [
        DOMAIN,
        "ts-sdk/src/modules/books/application/index.ts",
        API,
        "ts-sdk/src/shared/validation/application/index.ts",
        "ts-sdk/src/modules/books/infrastructure/index.ts",
        "ts-sdk/src/kernel/index.ts",
        "ts-sdk/src/composition/index.ts",
    ] {
        for (source, identity) in [
            (
                "import {type Schema, parse} from '@vendor/schema/parser';",
                "@vendor/schema",
            ),
            ("export * from 'renamed';", "@vendor/schema"),
            ("import {type as parser} from 'renamed';", "@vendor/schema"),
            ("const p = import('opt/sub');", "opt"),
            ("const x = { p: import('peer') };", "peer"),
            ("const x = b ? 1 : require('opt');", "opt"),
            ("const p = import(('@vendor/schema'));", "@vendor/schema"),
            ("const p = require('peer');", "peer"),
            ("import 'peer';", "peer"),
        ] {
            let files = [(MANIFEST, DEPS), (path, source)];
            let issues = inspect(&files);
            assert_eq!(issues.len(), 1, "{path} {source}: {issues:?}");
            assert!(
                issues[0].starts_with(path) && issues[0].contains(identity),
                "{issues:?}"
            );
            assert!(inspect_with_policy(&files, false).is_empty());
        }
    }
}

#[test]
fn sdk_owner_is_unique_across_subpaths_and_renames() {
    let files = [
        (MANIFEST, DEPS),
        (OWNER, "import 'renamed';"),
        (
            "ts-sdk/src/shared/validation/infrastructure/parse.ts",
            "import '@vendor/schema/parser';",
        ),
        (
            "ts-sdk/src/shared/wire/infrastructure/index.ts",
            "import '@vendor/schema';",
        ),
    ];
    assert!(inspect(&files[..3]).is_empty());
    let issues = inspect(&files);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0].contains("shared/validation") && issues[0].contains("shared/wire"),
        "{issues:?}"
    );
}

#[test]
fn sdk_type_edges_stay_local_and_unknown_modules_are_not_assumed_external() {
    let source = r#"
        import type {Schema} from '@vendor/schema';
        import type Default from 'opt';
        export type * from 'renamed';
        export {type T, type X as Y} from 'peer';
        import { type T, type Schema as S, } from '@vendor/schema';
        type Shape = import('opt').Shape;
        type Codec = typeof import('peer');
        import type CodecTypes = require('peer');
        let schema: import('opt').Schema;
        const path = import('peer' + suffix);
        tool.require('peer');
        import 'tools';
        import 'node:crypto';
        import 'unknown';
        import './local.js';
        import 'workspace';
        import 'linked';
        import 'file-dep';
        import 'self-ref';
        import 'mapped';
    "#;
    let deps = r#"{
        "name":"self-ref",
        "dependencies":{"@vendor/schema":"1.0.0","renamed":"npm:@vendor/schema@1",
            "workspace":"workspace:*","linked":"link:./local","file-dep":"file:./local",
            "mapped":"1.0.0", "opt":"1.0.0", "peer":"1.0.0"},
        "devDependencies":{"tools":"1.0.0"}
    }"#;
    let files = [
        (MANIFEST, deps),
        (DOMAIN, source),
        (
            "ts-sdk/tsconfig.json",
            r#"{"compilerOptions":{"paths":{"mapped":["./src/modules/books/domain/index.ts"]}}}"#,
        ),
        (
            "ts-sdk/src/modules/books/domain/public.d.ts",
            "export * from 'peer';",
        ),
    ];
    let issues = inspect(&files);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(!inspect(&[(API, "import type {Book} from '../domain/index.js';")]).is_empty());
}

#[test]
fn sdk_workspace_names_are_not_global_exemptions_for_registry_packages() {
    let files = [
        (MANIFEST, DEPS),
        (DOMAIN, "import 'peer';"),
        ("web/packages/peer/package.json", r#"{"name":"peer"}"#),
        ("ts-sdk/other/package.json", r#"{"name":"peer"}"#),
    ];
    let issues = inspect(&files);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].starts_with(DOMAIN));
}

#[test]
fn sdk_manifest_rejects_the_named_bans_even_under_npm_aliases() {
    for package in ["axios", "got", "react", "vite"] {
        let deps = format!(r#"{{"dependencies":{{"renamed":"npm:{package}@1"}}}}"#);
        let files = [(MANIFEST, deps.as_str())];
        let issues = inspect(&files);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].starts_with(MANIFEST) && issues[0].contains(package));
        assert!(inspect_with_policy(&files, false).is_empty());
    }
}

#[test]
fn vite_hash_alias_uses_the_same_path_checks_as_tsconfig() {
    let files = [
        (
            "web/apps/web/vite.config.ts",
            "export default {resolve: {alias: {'#app':'./src'}}};",
        ),
        (
            "web/apps/web/src/features/books/index.ts",
            "import '#app/entities/item/index?raw';\nimport '#app/features/loans/index#frag';",
        ),
    ];
    let issues = inspect(&files);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("index.ts:2:"), "{issues:?}");
    assert!(inspect_with_policy(&files, false).is_empty());
}

#[test]
fn sdk_runtime_declarations_belong_to_the_nearest_package() {
    let nested = "ts-sdk/src/modules/books/package.json";
    let files = [
        (MANIFEST, DEPS),
        (
            nested,
            r#"{"dependencies":{"peer":"workspace:*","local-only":"1.0.0"}}"#,
        ),
        (DOMAIN, "import 'peer';\nimport 'local-only';"),
        (
            "ts-sdk/src/modules/loans/domain/index.ts",
            "import 'local-only';",
        ),
    ];
    let issues = inspect(&files);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0].starts_with(DOMAIN) && issues[0].contains("local-only"),
        "{issues:?}"
    );
}

#[test]
fn package_imports_resolve_exact_and_specific_local_targets_only() {
    let manifest = r##"{"imports":{
        "#feature/*":"./src/modules/books/domain/*",
        "#feature/use":"./src/modules/books/application/index.ts",
        "#feature/public/*":"./src/modules/books/application/*",
        "#invalid":"./src/modules/books/application/../domain/index.ts",
        "#feature/blocked":null,
        "#feature/other":"external",
        "#feature/conditional":{"import":"./src/modules/books/domain/index.ts"},
        "#feature/private/*":null,
        "#bad":"./src/modules/books/domain/index.ts"
    }}"##;
    let source = r#"
        import '#feature/use';
        import '#feature/public/index.ts';
        import '#feature/blocked';
        import '#feature/other';
        import '#feature/conditional';
        import '#feature/private/index.ts';
        import '#missing';
        import '#bad';
        import '#feature/index.ts';
        import '#invalid';
        import '#feature/../domain/index.ts';
    "#;
    let files = [(MANIFEST, manifest), (API, source), (DOMAIN, "")];
    let issues = inspect(&files);
    assert_eq!(issues.len(), 2, "{issues:?}");
    for line in [9, 10] {
        assert!(
            issues
                .iter()
                .any(|m| m.starts_with(&format!("{API}:{line}:")) && m.contains("api -> domain")),
            "{issues:?}"
        );
    }
    assert!(inspect_with_policy(&files, false).is_empty());
}

#[test]
fn package_imports_stop_at_the_nearest_manifest() {
    let nested = "ts-sdk/src/modules/books/package.json";
    let outer = r##"{"imports":{"#outer":"./src/modules/books/domain/index.ts"}}"##;
    let inner = r##"{"imports":{"#inner":"./domain/index.ts"}}"##;
    let files = [
        (MANIFEST, outer),
        (nested, inner),
        (API, "import '#outer';\nimport '#inner';"),
    ];
    let issues = inspect(&files);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].starts_with(&format!("{API}:2:")), "{issues:?}");
    assert!(inspect(&[(MANIFEST, outer), (nested, "{}"), (API, "import '#outer';")]).is_empty());

    let app = "web/apps/web/src/features/books/index.ts";
    let issues = inspect(&[
        (
            "web/apps/web/package.json",
            r##"{"imports":{"#loans":"./src/features/loans/index.ts"}}"##,
        ),
        (app, "import '#loans';"),
    ]);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0].starts_with(app) && issues[0].contains("features -> features"),
        "{issues:?}"
    );
}

#[test]
fn sdk_erased_type_expressions_and_dynamic_promise_calls_are_distinct() {
    let source = r#"type Schema<T> = import('peer').Schema<T>;
        type Nested<T extends Array<string>> = import('peer').Schema<T>;
        const a = x as import('peer').Options;
        const b = x satisfies import('peer').Options;
        const obj = {load: import('peer').then(x => x.value)};
        const value = ready ? null : import('peer').then(x => x.value);
    "#;
    let issues = inspect(&[(MANIFEST, DEPS), (DOMAIN, source)]);
    assert_eq!(issues.len(), 2, "{issues:?}");
    for line in [5, 6] {
        assert!(
            issues
                .iter()
                .any(|m| m.starts_with(&format!("{DOMAIN}:{line}:"))),
            "{issues:?}"
        );
    }
}

#[test]
fn extension_catalogs_and_worker_contexts_have_distinct_package_edges() {
    for (source, allowed, denied) in [
        ("src/messages/uiMessages.ts", "i18n", "api-client"),
        ("src/messages/uiMessage.ts", "./uiMessages", "i18n"),
        (
            "src/background/api/createApiClient.ts",
            "api-client",
            "i18n",
        ),
        ("src/shared/i18n/locale.ts", "i18n/locale", "i18n"),
        ("manifest/write.ts", "i18n/extension", "i18n"),
        ("src/background/notifications.ts", "i18n/errors", "i18n/ui"),
        ("manifest/base.ts", "i18n/locale", "i18n/errors"),
    ] {
        let path = format!("web/extensions/browser-extension/{source}");
        for package in [allowed, denied] {
            let code = if package == "./uiMessages" {
                "import type { uiMessages } from './uiMessages';".to_string()
            } else {
                format!("import '@demo/{package}';")
            };
            let files = [
                ("web/packages/i18n/package.json", r#"{"name":"@demo/i18n"}"#),
                (
                    "web/packages/api-client/package.json",
                    r#"{"name":"@demo/api-client"}"#,
                ),
                (path.as_str(), code.as_str()),
            ];
            assert!(inspect_with_policy(&files, false).is_empty());
            let errors = inspect(&files);
            assert_eq!(
                errors.len(),
                usize::from(package == denied),
                "{path} -> {package}: {errors:?}"
            );
            if package == denied {
                assert!(
                    errors[0].starts_with(&format!("{path}:1:"))
                        && errors[0].contains(package.split('/').next().unwrap())
                );
            }
        }
    }
}
