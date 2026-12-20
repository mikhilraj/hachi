//! The SDK owns the device transport. JVM layers use the Kotlin standard
//! library and coroutines core. Native bindings have a single Gradle owner.
use super::{config, sdk};

fn jvm_host(project: &str) -> bool {
    matches!(project, ":core:common" | ":wear:core:common" | ":wear:lint")
}

/// Maven identity after catalog or literal resolution, independent of version.
#[derive(Clone, Copy)]
pub struct Library<'a> {
    pub group: &'a str,
    pub artifact: &'a str,
}

impl Library<'_> {
    pub fn network_client(self) -> bool {
        match self.group {
            "com.squareup.okhttp3" | "com.squareup.okhttp" => {
                self.artifact == "okhttp" || self.artifact.starts_with("okhttp-")
            }
            "com.squareup.retrofit2" | "com.squareup.retrofit" => self.artifact == "retrofit",
            "io.ktor" => self.artifact.starts_with("ktor-client-"),
            "com.android.volley" => self.artifact == "volley",
            "io.grpc" => self.artifact.starts_with("grpc-"),
            _ => false,
        }
    }

    pub fn problem(self, project: &str, cfg: &str) -> Option<&'static str> {
        if self.network_client() {
            return Some("Android clients must use the SDK transport (L-07)");
        }
        let id = (self.group, self.artifact);
        let jvm = sdk::jvm(project);
        if self.group.starts_with("androidx.")
            || id == ("org.jetbrains.kotlinx", "kotlinx-coroutines-android")
        {
            if jvm_host(project) {
                return Some("a JVM host project cannot use an Android library");
            }
            if jvm {
                return Some("a JVM SDK project cannot use an Android library (S-68)");
            }
        }
        if !project.starts_with(":sdk:") {
            return None;
        }
        if config::test(cfg) || matches!(project, ":sdk:testing" | ":sdk:testing-android") {
            return None;
        }
        if id == ("net.java.dev.jna", "jna") && project != sdk::FFI {
            return Some("only :sdk:shared:ffi:infrastructure may declare JNA (S-68)");
        }
        if !jvm {
            return None;
        }
        let permitted = matches!(
            id,
            (
                "org.jetbrains.kotlin",
                "kotlin-stdlib" | "kotlin-stdlib-jdk7" | "kotlin-stdlib-jdk8"
            ) | (
                "org.jetbrains.kotlinx",
                "kotlinx-coroutines-core" | "kotlinx-coroutines-core-jvm"
            )
        );
        (!permitted).then_some("JVM SDK layers allow Kotlin stdlib and coroutines core only (S-68)")
    }
}

pub(super) fn import_problem(project: &str, import: &str) -> Option<&'static str> {
    let under = |prefix: &str| {
        import == prefix
            || import
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with('.'))
    };
    if [
        "okhttp3",
        "com.squareup.okhttp",
        "retrofit2",
        "io.ktor.client",
        "io.grpc",
        "com.android.volley",
        "java.net.HttpURLConnection",
        "javax.net.ssl.HttpsURLConnection",
    ]
    .into_iter()
    .any(under)
    {
        return Some("Android clients must use the SDK transport (L-07)");
    }
    let platform = under("android") || under("androidx");
    if !project.starts_with(":sdk:") {
        return (platform && jvm_host(project))
            .then_some("a JVM host project cannot import Android classes");
    }
    if under("com.sun.jna") && !matches!(project, sdk::FFI | sdk::CORE_INFRA) {
        return Some("JNA belongs to the FFI and shared core adapters (S-68)");
    }
    if !platform {
        return None;
    }
    if sdk::jvm(project) {
        return Some("a JVM SDK layer cannot import Android classes (S-68)");
    }
    if project.ends_with(":api")
        && !under("androidx.annotation")
        && !under("android.content.Intent")
        && !under("android.content.Context")
    {
        return Some("SDK APIs expose only Intent, Context and AndroidX annotations (S-68)");
    }
    None
}
