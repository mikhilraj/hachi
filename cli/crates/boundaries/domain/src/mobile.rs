//! Mobile source ownership from the product layouts and layer-dependencies rules.
//! Unknown owners and third-party names require more evidence than a static edge.

#[derive(Clone, Copy, PartialEq)]
enum Android {
    App,
    Feature,
    Tile,
    Ui,
    Common,
    Design,
    Preferences,
    Data,
    Testing,
    Graphics,
}

fn android_owner(project: &str) -> Option<(bool, Android)> {
    use Android::*;
    let wear = project.starts_with(":wear:");
    let name = project.strip_prefix(":wear").unwrap_or(project);
    let role = match name {
        ":app" => App,
        ":tile" if wear => Tile,
        ":graphics" if !wear => Graphics,
        ":core:ui" => Ui,
        ":core:common" => Common,
        ":core:designsystem" => Design,
        ":core:preferences" => Preferences,
        ":core:data" if wear => Data,
        ":core:testing" => Testing,
        _ => {
            let feature = name.strip_prefix(":feature:")?;
            if feature.is_empty() || feature.contains(':') {
                return None;
            }
            Feature
        }
    };
    Some((wear, role))
}

/// First-party SDK declaration for each host role, excluding test fakes.
/// The runtime also makes kernel types and the public APIs visible.
pub(super) fn android_host_sdk(project: &str) -> Option<&'static str> {
    use Android::*;
    match android_owner(project)?.1 {
        App | Feature | Ui | Testing => Some(":sdk:runtime"),
        Common | Data | Tile => Some(":sdk:kernel"),
        Design | Preferences | Graphics => None,
    }
}

/// Only Wear's Android plugins install the lint checks. Common and the
/// detector itself use the JVM plugin.
pub(super) fn wear_lint_consumer(project: &str) -> bool {
    matches!(android_owner(project), Some((true, role)) if role != Android::Common)
}

/// The Wear feature plugin wires unit and screenshot fakes. Only the shell
/// also declares the instrumented test dependency for TestSdkModule.
pub(super) fn wear_surface_fakes(from: &str, cfg: &str) -> bool {
    match android_owner(from) {
        Some((true, Android::App)) => matches!(
            cfg,
            "testImplementation" | "screenshotTestImplementation" | "androidTestImplementation"
        ),
        Some((true, Android::Feature)) => {
            matches!(cfg, "testImplementation" | "screenshotTestImplementation")
        }
        _ => false,
    }
}

/// Check a resolved Gradle edge between colon-qualified project names.
/// The SDK's own graph and the public/test SDK product checks run separately.
pub fn android_violation(from: &str, to: &str, is_test: bool) -> Option<&'static str> {
    use Android::*;
    let (wear, source) = android_owner(from)?;
    if source == Graphics {
        return None;
    }
    if to == ":sdk:runtime" && matches!(source, Tile | Data | Common) {
        return Some("this module may depend on the SDK kernel only");
    }
    if matches!(to, ":sdk:runtime" | ":sdk:kernel") && matches!(source, Design | Preferences) {
        return Some("the design system and preferences may not depend on SDK projects");
    }
    let (wear_dependency, target) = android_owner(to)?;
    if wear != wear_dependency {
        return Some("phone and Wear modules may not depend on one another");
    }
    if target == Testing {
        return (!is_test || matches!(source, Design | Testing) || (wear && source == Common))
            .then_some("core testing is restricted to eligible test configurations");
    }
    let allowed = match source {
        App => !matches!(target, App),
        Feature => matches!(target, Ui | Design | Common | Preferences | Data | Graphics),
        Tile => matches!(target, Data | Design | Common),
        Ui => matches!(target, Design | Common),
        Preferences | Data => target == Common,
        Testing => matches!(target, Common | Preferences | Data),
        Common | Design | Graphics => false,
    };
    (!allowed).then_some("project dependency is outside the module's allowed mobile layers")
}

/// Check one import in a repository-relative production Swift source.
pub fn swift_violation(path: &str, module: &str) -> Option<&'static str> {
    let (workspace, source) = path.strip_suffix(".swift")?.split_once("/Sources/")?;
    let (target, file) = source.split_once('/')?;
    if target == module {
        return None;
    }
    match workspace {
        "ios/swift-sdk" => sdk_violation(target, module),
        "ios/swift-app" => app_violation(target, file, module, true),
        "macos/macos-app" => app_violation(target, file, module, false),
        "ios/watchos-app" => watch_violation(target, file, module),
        _ => None,
    }
}

fn sdk_layer(name: &str) -> Option<(&str, &'static str)> {
    ["Domain", "Application", "Infrastructure", "Api"]
        .into_iter()
        .find_map(|layer| Some((name.strip_suffix(layer)?, layer)))
        .filter(|(owner, _)| !owner.is_empty())
}

fn sdk_violation(target: &str, module: &str) -> Option<&'static str> {
    let (project, source) = target.split_once("Sdk")?;
    if project.is_empty() {
        return None;
    }
    let dependency = module.strip_prefix(project)?.strip_prefix("Sdk")?;
    let dest = sdk_layer(dependency);
    if dest.is_none() && !matches!(dependency, "" | "Kernel" | "Testing" | "TestingSurfaces") {
        return None;
    }
    let allowed = match source {
        "" => !matches!(
            dependency,
            "SharedFFIInfrastructure" | "Testing" | "TestingSurfaces"
        ),
        "Kernel" => false,
        _ if dependency == "Kernel" => true,
        "SharedFFIInfrastructure" | "SharedKeychainInfrastructure" | "CommonInfrastructure" => {
            false
        }
        _ => {
            let (owner, layer) = sdk_layer(source)?;
            let own = dest
                .filter(|(name, _)| *name == owner)
                .map(|(_, layer)| layer);
            match layer {
                "Api" => {
                    own == Some("Application")
                        || matches!(
                            dependency,
                            "CommonApi"
                                | "SharedCoreApplication"
                                | "SharedObservabilityApplication"
                        )
                }
                "Application" => {
                    own == Some("Domain")
                        || matches!(
                            dependency,
                            "SharedCoreDomain"
                                | "SharedCoreApplication"
                                | "SharedGateDomain"
                                | "SharedObservabilityApplication"
                        )
                }
                "Infrastructure" => {
                    matches!(own, Some("Domain" | "Application"))
                        || matches!(
                            dependency,
                            "SharedCoreDomain"
                                | "SharedGateDomain"
                                | "SharedObservabilityDomain"
                                | "SharedObservabilityApplication"
                        )
                        || (owner == "SharedCore" && dependency == "SharedFFIInfrastructure")
                }
                "Domain" => matches!(dependency, "SharedCoreDomain" | "SharedGateDomain"),
                _ => false,
            }
        }
    };
    (!allowed).then_some("Swift SDK import crosses a module or layer boundary")
}

fn app_project(target: &str) -> Option<&str> {
    [
        "AppShell",
        "CoreDesignSystem",
        "CoreUI",
        "CoreCommon",
        "CorePreferences",
        "CoreSurface",
        "CoreTesting",
    ]
    .into_iter()
    .find_map(|suffix| target.strip_suffix(suffix))
    .or_else(|| {
        target
            .split_once("Feature")
            .filter(|(_, feature)| !feature.is_empty())
            .map(|(project, _)| project)
    })
    .filter(|project| !project.is_empty())
}

/// Host tests reach surface fakes through CoreTesting. The SDK's own tests
/// can exercise internal targets and use both fake products.
pub(super) fn swift_host_test_problem(
    workspace: &str,
    target: &str,
    dependency: &str,
    manifest: bool,
) -> Option<&'static str> {
    let owner = target.strip_suffix("Tests")?;
    let project = match workspace {
        "ios/swift-app" | "macos/macos-app" => app_project(owner)
            .or_else(|| owner.strip_suffix("Architecture"))
            .or_else(|| owner.strip_suffix("UI"))?,
        "ios/watchos-app" => owner.rsplit_once("Watch")?.0,
        _ => return None,
    };
    let dep = dependency.strip_prefix(project)?;
    if project.is_empty() || !(dep.starts_with("Sdk") || matches!(dep, "Core" | "CoreFFI")) {
        return None;
    }
    // iOS source examples use facade types through their module or CoreTesting,
    // without adding a direct SwiftPM dependency. macOS declares the facade
    // in selected test targets. The product checks its exact feature list.
    let role = owner.strip_prefix(project)?;
    if dep == "Sdk"
        && (workspace == "ios/swift-app" && !manifest
            || workspace == "macos/macos-app"
                && (matches!(role, "AppShell" | "CoreUI") || role.starts_with("Feature")))
    {
        return None;
    }
    Some("host test target may not depend on this SDK product or bridge directly")
}

fn app_violation(target: &str, file: &str, module: &str, ios: bool) -> Option<&'static str> {
    let project = app_project(target)?;
    let source = target.strip_prefix(project)?;
    if ios && module == "WatchConnectivity" {
        return (source != "AppShell" || file != "Platform/WatchRelay")
            .then_some("WatchConnectivity belongs in AppShell/Platform/WatchRelay.swift");
    }
    let dest = module.strip_prefix(project)?;
    let feature = dest.starts_with("Feature") && dest != "Feature";
    let core = matches!(
        dest,
        "CoreDesignSystem" | "CoreUI" | "CoreCommon" | "CorePreferences"
    ) || (ios && dest == "CoreSurface");
    let extension = ios && source.starts_with("Feature") && source.ends_with("Extension");
    if extension && (dest == "Sdk" || dest == "SdkKernel") {
        return Some("extension products may depend only on core common and preferences");
    }
    if !feature && !core && !matches!(dest, "CoreTesting" | "AppShell") {
        return None;
    }
    let allowed = match source {
        "AppShell" => feature || core,
        "CoreUI" => matches!(dest, "CoreDesignSystem" | "CoreCommon"),
        "CorePreferences" => dest == "CoreCommon",
        "CoreTesting" => matches!(dest, "CoreCommon" | "CorePreferences" | "CoreSurface"),
        _ if extension => matches!(dest, "CoreCommon" | "CorePreferences"),
        _ if source.starts_with("Feature") => {
            core || (ios && dest.strip_suffix("Extension") == Some(source))
        }
        _ => false,
    };
    (!allowed).then_some("Swift app import crosses a feature or core boundary")
}

const WATCH_ROLES: [&str; 7] = [
    "Common",
    "DesignSystem",
    "Relay",
    "UI",
    "Complications",
    "Shell",
    "Testing",
];

fn watch_violation(target: &str, file: &str, module: &str) -> Option<&'static str> {
    let (project, source) = target.rsplit_once("Watch")?;
    if project.is_empty() || !WATCH_ROLES.contains(&source) {
        return None;
    }
    let allowed = match module {
        "WatchConnectivity" | "WatchKit" => {
            source == "Shell" && file == "Platform/WatchSessionClient"
        }
        "WidgetKit" => {
            source == "Complications"
                || (source == "Shell" && file == "Platform/WidgetCenterReloader")
        }
        "SwiftUI" => !matches!(source, "Relay" | "Common"),
        _ => {
            let dest = module.strip_prefix(project)?.strip_prefix("Watch")?;
            if !WATCH_ROLES.contains(&dest) {
                return None;
            }
            match source {
                "Relay" => dest == "Common",
                "UI" | "Complications" => matches!(dest, "DesignSystem" | "Common" | "Relay"),
                "Shell" | "Testing" => matches!(dest, "UI" | "DesignSystem" | "Common" | "Relay"),
                _ => false,
            }
        }
    };
    (!allowed).then_some("watchOS import is outside this target's allowed dependencies")
}

/// The Xcode entry points are outside SwiftPM Sources/. Infer the product
/// prefix only for the two filenames specified by the watch target layout.
fn watch_entry_problem(path: &str, module: &str) -> Option<&'static str> {
    let path = path
        .strip_prefix("ios/watchos-app/")?
        .strip_suffix(".swift")?;
    let (project, product) = if let Some(app) = path.strip_prefix("App/") {
        (app.strip_suffix("WatchApp")?, "Shell")
    } else {
        let (dir, file) = path.strip_prefix("Widgets/")?.split_once('/')?;
        if dir != file {
            return None;
        }
        (file.strip_suffix("WatchWidget")?, "Complications")
    };
    if project.is_empty() || project.contains('/') {
        return None;
    }
    let dep = module.strip_prefix(project)?;
    (dep.starts_with("Sdk")
        || matches!(dep, "Core" | "CoreFFI")
        || dep
            .strip_prefix("Watch")
            .is_some_and(|role| WATCH_ROLES.contains(&role) && role != product))
    .then_some("watchOS entry point imports a product outside its target")
}

/// The iOS and macOS @main file links the shell. The shell owns the SDK,
/// platform delegate and feature wiring. Nested previews are separate.
fn app_entry_problem(path: &str, module: &str) -> Option<&'static str> {
    let (workspace, file) = path.split_once("/App/")?;
    let platform = match workspace {
        "ios/swift-app" => "UIKit",
        "macos/macos-app" => "AppKit",
        _ => return None,
    };
    let project = file.strip_suffix("App.swift")?;
    if project.is_empty() || project.contains('/') {
        return None;
    }
    if module == platform {
        return Some("the platform delegate belongs in AppShell");
    }
    let dep = module.strip_prefix(project)?;
    (dep.starts_with("Sdk")
        || matches!(dep, "Core" | "CoreFFI")
        || dep != "AppShell" && app_project(module) == Some(project))
    .then_some("the app entry point may link only its AppShell product")
}

/// SDK visibility can be checked from an import alone, including
/// generated bridges and test products omitted from a partial package graph.
pub fn swift_product_problem(path: &str, module: &str) -> Option<&'static str> {
    let file = path.strip_suffix(".swift")?;
    if let Some((workspace, test)) = file.split_once("/Tests/")
        && let Some((target, _)) = test.split_once('/')
        && let Some(reason) = swift_host_test_problem(workspace, target, module, false)
    {
        return Some(reason);
    }
    let Some((workspace, source)) = file.split_once("/Sources/") else {
        return watch_entry_problem(path, module).or_else(|| app_entry_problem(path, module));
    };
    let (target, _) = source.split_once('/')?;
    swift_target_problem(workspace, target, module, false)
}

pub(super) fn swift_target_problem(
    workspace: &str,
    target: &str,
    module: &str,
    manifest: bool,
) -> Option<&'static str> {
    if module == target {
        return None;
    }
    let allowed = match workspace {
        "ios/swift-sdk" => {
            // Every SDK manifest edge resolves to a package target. A source
            // file alone can also import platform modules such as Foundation.
            if let Some((project, _)) = target.split_once("SdkFFI")
                && !project.is_empty()
            {
                let dep = module.strip_prefix(project);
                if !manifest && !dep.is_some_and(|name| name.starts_with("Sdk")) {
                    return None;
                }
                return (!dep.is_some_and(|name| {
                    matches!(name, "Core" | "CoreFFI") || name.starts_with("SdkFFI")
                }))
                .then_some(
                    "generated Swift bindings may depend only on Core, CoreFFI or sibling bindings",
                );
            }
            if manifest
                && let Some(project) = target.strip_suffix("CoreFFI")
                && !project.is_empty()
                && module.strip_prefix(project) != Some("Core")
            {
                return Some("the Swift SDK Clang bridge may depend only on its Core binary");
            }
            let (project, role) = target.split_once("Sdk")?;
            if project.is_empty() {
                return None;
            }
            // SDK domains are Foundation-only. These platform modules are
            // unambiguous, unlike arbitrary third-party import names.
            if role.ends_with("Domain") && matches!(module, "UIKit" | "SwiftUI" | "AppKit") {
                return Some("Swift SDK domains may use Foundation only as a platform framework");
            }
            let suffix = module.strip_prefix(project)?;
            if matches!(suffix, "Core" | "CoreFFI") || suffix.starts_with("SdkFFI") {
                role == "SharedFFIInfrastructure"
            } else {
                let dep = suffix.strip_prefix("Sdk")?;
                // The first-party prefix identifies a local SwiftPM target.
                // Unknown helper targets cannot relay an adapter to a layer.
                if (role == "Kernel" || sdk_layer(role).is_some())
                    && !matches!(dep, "" | "Kernel" | "Testing" | "TestingSurfaces")
                    && sdk_layer(dep).is_none()
                {
                    return Some(
                        "Swift SDK layer depends on a target without a recognized layer (S-68)",
                    );
                }
                match role {
                    "CommonApi"
                    | "SharedCoreDomain"
                    | "SharedGateDomain"
                    | "SharedCommonInfrastructure"
                    | "SharedObservabilityDomain" => dep == "Kernel",
                    "SharedCoreApplication" => matches!(dep, "Kernel" | "SharedCoreDomain"),
                    "SharedObservabilityApplication" => {
                        matches!(dep, "Kernel" | "SharedObservabilityDomain")
                    }
                    "SharedObservabilityInfrastructure" => matches!(
                        dep,
                        "Kernel" | "SharedObservabilityDomain" | "SharedObservabilityApplication"
                    ),
                    "Testing" => {
                        matches!(dep, "Kernel" | "SharedCoreDomain" | "SharedGateDomain")
                            || !dep.starts_with("Shared") && dep.ends_with("Domain")
                    }
                    "TestingSurfaces" => {
                        dep == "Kernel" || !dep.starts_with("Shared") && dep.ends_with("Api")
                    }
                    _ => return None,
                }
            }
        }
        "ios/swift-app" | "macos/macos-app" => {
            let project = app_project(target)?;
            let role = target.strip_prefix(project)?;
            let suffix = module.strip_prefix(project)?;
            if matches!(suffix, "Core" | "CoreFFI") {
                return Some("an app cannot import the SDK binary or its Clang bridge");
            }
            let dep = suffix.strip_prefix("Sdk")?;
            let ios = workspace == "ios/swift-app";
            match role {
                "CoreCommon" => dep == "Kernel" || (!ios && dep == "CommonApi"),
                "CoreTesting" => matches!(dep, "" | "Kernel" | "TestingSurfaces"),
                "AppShell" | "CoreUI" => dep.is_empty(),
                "CoreSurface" => ios && dep.is_empty(),
                _ if role.starts_with("Feature") => {
                    dep.is_empty() && !(ios && role.ends_with("Extension"))
                }
                _ => false,
            }
        }
        "ios/watchos-app" => {
            let (project, _) = target.rsplit_once("Watch")?;
            if project.is_empty() {
                return None;
            }
            let name = module.strip_prefix(project)?;
            !name.starts_with("Sdk") && !matches!(name, "Core" | "CoreFFI")
        }
        _ => return None,
    };
    (!allowed)
        .then_some("SDK product or bridge is outside the source target's allowed dependencies")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_ownership_and_test_configurations() {
        for (from, to, test) in [
            (":feature:books", ":feature:loans", false),
            (":core:ui", ":feature:books", false),
            (":core:preferences", ":app", false),
            (":wear:tile", ":sdk:runtime", false),
            (":wear:tile", ":wear:core:ui", false),
            (":wear:feature:books", ":wear:feature:loans", false),
            (":wear:core:data", ":sdk:runtime", false),
            (":wear:core:common", ":wear:core:testing", true),
            (":feature:books", ":core:testing", false),
        ] {
            assert!(
                android_violation(from, to, test).is_some(),
                "{from} -> {to}"
            );
        }
        for (from, to, test) in [
            (":feature:books", ":core:ui", false),
            (":feature:books", ":graphics", false),
            (":app", ":feature:books", false),
            (":wear:tile", ":sdk:kernel", false),
            (":wear:tile", ":wear:core:data", false),
            (":wear:app", ":wear:tile", false),
            (":wear:feature:books", ":wear:core:preferences", false),
            (":wear:tile", ":wear:core:testing", true),
            (":feature:books", ":core:testing", true),
            (":wear:core:testing", ":sdk:testing-android", false),
            (":wear:tile", ":wear:lint", false),
            (":sdk:books:api", ":sdk:books:application", false),
            (":other:feature:news", ":feature:books", false),
        ] {
            assert_eq!(android_violation(from, to, test), None, "{from} -> {to}");
        }
    }

    #[test]
    fn sdk_owned_targets_and_shared_edges() {
        let violation = |target, dependency| {
            swift_violation(
                &format!("ios/swift-sdk/Sources/DemoSdk{target}/File.swift"),
                &format!("DemoSdk{dependency}"),
            )
        };
        for (from, to) in [
            ("BooksApi", "BooksDomain"),
            ("BooksApi", "SharedCoreDomain"),
            ("BooksApplication", "LoansDomain"),
            ("BooksDomain", "BooksInfrastructure"),
            ("Kernel", "BooksDomain"),
            ("BooksInfrastructure", "SharedFFIInfrastructure"),
        ] {
            assert!(violation(from, to).is_some(), "{from} -> {to}");
        }
        for (from, to) in [
            ("BooksApi", "BooksApplication"),
            ("BooksApi", "CommonApi"),
            ("BooksApi", "SharedObservabilityApplication"),
            ("BooksApplication", "BooksDomain"),
            ("BooksInfrastructure", "BooksApplication"),
            ("SharedCoreInfrastructure", "SharedFFIInfrastructure"),
            ("BooksDomain", "Kernel"),
            ("", "BooksInfrastructure"),
        ] {
            assert_eq!(violation(from, to), None, "{from} -> {to}");
        }
    }

    #[test]
    fn apple_host_boundaries_are_project_and_path_specific() {
        let ios = "ios/swift-app/Sources/DemoFeatureBooks/Model.swift";
        let mac = "macos/macos-app/Sources/DemoFeatureBooks/Model.swift";
        let extension = "ios/swift-app/Sources/DemoFeatureBooksExtension/Model.swift";
        let common = "ios/swift-app/Sources/DemoCoreCommon/Model.swift";
        assert_eq!(swift_violation(ios, "DemoFeatureBooksExtension"), None);
        assert!(swift_violation(mac, "DemoFeatureBooksExtension").is_some());
        assert!(swift_violation(extension, "DemoFeatureBooks").is_some());
        assert!(swift_violation(extension, "DemoCoreSurface").is_some());
        assert_eq!(swift_violation(extension, "DemoCoreCommon"), None);
        assert!(swift_violation(common, "DemoFeatureBooks").is_some());
        assert_eq!(swift_violation(ios, "VendorFeatureLoans"), None);
        assert_eq!(
            swift_violation(
                "ios/swift-app/Tests/DemoFeatureBooks/Test.swift",
                "DemoFeatureLoans"
            ),
            None
        );
        assert_eq!(
            swift_violation(
                "ios/swift-sdk/Sources/DemoSdkBooksApi/Get.swift",
                "AnotherSdkBooksDomain"
            ),
            None
        );
        assert_eq!(
            swift_violation(
                "ios/swift-app/Sources/DemoAppShell/Root.swift",
                "DemoFeatureBooks"
            ),
            None
        );
    }

    #[test]
    fn watch_connectivity_requires_the_shell_adapter() {
        let import = |file| {
            swift_violation(
                &format!("ios/watchos-app/Sources/DemoWatch{file}.swift"),
                "WatchConnectivity",
            )
        };
        assert_eq!(import("Shell/Platform/WatchSessionClient"), None);
        assert!(import("Shell/WatchSessionClient").is_some());
        assert!(import("Relay/Platform/WatchSessionClient").is_some());
        assert_eq!(
            swift_violation(
                "ios/watchos-app/Sources/DemoWatchRelay/Model.swift",
                "DemoWatchCommon"
            ),
            None
        );
    }
}
