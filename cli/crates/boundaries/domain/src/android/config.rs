//! Gradle's known exposure and test-source-set names. Unknown names confer no access.

fn variant(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

fn processor(name: &str) -> Option<&str> {
    let suffix = name
        .strip_prefix("kapt")
        .or_else(|| name.strip_prefix("ksp"))?;
    suffix
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_uppercase)
        .then_some(suffix)
}

pub fn api(name: &str) -> bool {
    name == "api" || name.strip_suffix("Api").is_some_and(variant)
}

pub fn baseline_profile(name: &str) -> bool {
    name == "baselineProfile" || name.strip_suffix("BaselineProfile").is_some_and(variant)
}

pub fn private(name: &str) -> bool {
    variant(name)
        && (matches!(
            name,
            "implementation"
                | "compileOnly"
                | "runtimeOnly"
                | "annotationProcessor"
                | "kapt"
                | "ksp"
                | "coreLibraryDesugaring"
                | "lintChecks"
                | "lintPublish"
                | "detektPlugins"
                | "wearApp"
        ) || baseline_profile(name)
            || processor(name).is_some()
            || [
                "Implementation",
                "CompileOnly",
                "RuntimeOnly",
                "AnnotationProcessor",
                "Kapt",
                "Ksp",
                "CoreLibraryDesugaring",
                "WearApp",
            ]
            .iter()
            .any(|s| name.ends_with(s)))
}

pub fn test(name: &str) -> bool {
    if !variant(name) {
        return false;
    }
    if processor(name).is_some_and(|suffix| suffix.contains("Test")) {
        return true;
    }
    let Some(prefix) = [
        "Implementation",
        "CompileOnly",
        "RuntimeOnly",
        "Api",
        "AnnotationProcessor",
        "Kapt",
        "Ksp",
        "Compile",
        "Runtime",
    ]
    .iter()
    .find_map(|end| name.strip_suffix(end)) else {
        return false;
    };
    [
        "test",
        "androidTest",
        "unitTest",
        "screenshotTest",
        "testFixtures",
    ]
    .iter()
    .any(|start| {
        prefix
            .strip_prefix(start)
            .is_some_and(|rest| rest.is_empty() || rest.as_bytes()[0].is_ascii_uppercase())
    }) || ["Test", "TestFixtures"].iter().any(|marker| {
        prefix.rsplit_once(marker).is_some_and(|(variant, tail)| {
            !variant.is_empty() && tail.bytes().all(|b| !b.is_ascii_lowercase())
        })
    })
}

pub fn configuration(name: &str) -> bool {
    private(name)
        || api(name)
        || test(name)
        || matches!(name, "add" | "runtime" | "compile")
        || (variant(name)
            && (["Test", "Compile", "Runtime"]
                .iter()
                .any(|end| name.ends_with(end))
                || name
                    .strip_prefix("test")
                    .is_some_and(|s| s.as_bytes().first().is_some_and(u8::is_ascii_uppercase))))
}
