//! SwiftPM-specific ownership rules that supplement Swift source import checks.
use crate::mobile;

pub fn sdk_product(name: &str) -> bool {
    name.split_once("Sdk").is_some_and(|(_, suffix)| {
        matches!(suffix, "" | "Kernel" | "Testing" | "TestingSurfaces")
            || suffix.ends_with("Api") && !suffix.starts_with("Shared")
    })
}

pub fn flat_shared(name: &str) -> bool {
    name.contains("SdkShared")
        && !["Domain", "Application", "Infrastructure", "Api"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

pub fn edge_problem(workspace: &str, src: &str, dst: &str, test: bool) -> Option<&'static str> {
    if src == dst {
        return Some("a target cannot depend on itself");
    }
    if dst.ends_with("Tests") {
        return Some("test targets cannot be dependencies");
    }
    if test {
        return None;
    }
    if workspace == "ios/swift-sdk" {
        if src.ends_with("Api") && (dst.ends_with("Domain") || dst.ends_with("Infrastructure")) {
            return Some("Swift SDK API must not depend on domain or infrastructure (S-68)");
        }
        if src.ends_with("SdkTesting") && !(dst.ends_with("Kernel") || dst.ends_with("Domain")) {
            return Some("Testing depends only on kernel and domain contracts");
        }
        if src.ends_with("SdkTestingSurfaces") && !(dst.ends_with("Kernel") || dst.ends_with("Api"))
        {
            return Some("TestingSurfaces depends only on kernel and API products");
        }
        if src.ends_with("SdkKernel") {
            return Some("the SDK kernel has no first-party dependencies");
        }
        if let Some((project, suffix)) = src.split_once("Sdk") {
            let bridge = dst.starts_with(&format!("{project}SdkFFI"))
                || dst == format!("{project}Core")
                || dst == format!("{project}CoreFFI");
            if bridge && !suffix.starts_with("FFI") && suffix != "SharedFFIInfrastructure" {
                return Some("the Swift SDK FFI bridge belongs to SharedFFIInfrastructure");
            }
        }
    } else if dst.contains("Sdk")
        && (!sdk_product(dst) || dst.ends_with("SdkTesting") || dst.ends_with("SdkTestingSurfaces"))
    {
        return Some("host targets may import only public production SDK products");
    }
    mobile::swift_violation(&format!("{workspace}/Sources/{src}/Package.swift"), dst)
}

/// Apply the same visibility rules to a declared dependency without imports.
pub fn current_edge_problem(
    workspace: &str,
    src: &str,
    dst: &str,
    test: bool,
) -> Option<&'static str> {
    if !test {
        if matches!(workspace, "ios/swift-app" | "macos/macos-app")
            && let Some(project) = src.strip_suffix("CoreTesting")
            && !project.is_empty()
            && dst.strip_prefix(project) == Some("SdkTestingSurfaces")
        {
            return None;
        }
        if let Some(reason) = mobile::swift_target_problem(workspace, src, dst, true) {
            return Some(reason);
        }
    } else if let Some(reason) = mobile::swift_host_test_problem(workspace, src, dst, true) {
        return Some(reason);
    }
    edge_problem(workspace, src, dst, test)
}
