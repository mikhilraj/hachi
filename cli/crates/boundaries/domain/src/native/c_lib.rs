//! c-lib has ABI, feature and verification folders, independent of C targets.

fn support(path: &str) -> &str {
    path.rsplit_once("_native_")
        .and_then(|(_, s)| s.strip_suffix(".h"))
        .unwrap_or("")
}

fn header(path: &str, feature: &str, suffix: &str) -> bool {
    path.strip_suffix(suffix)
        .and_then(|base| base.strip_suffix(feature))
        .is_some_and(|prefix| prefix.ends_with("_native_"))
}

pub fn c_lib_problem(file: &str, dest: &str, current: bool) -> Option<String> {
    let (src, from) = file.strip_prefix("c/")?.split_once('/')?;
    let (dst, to) = dest.strip_prefix("c/")?.split_once('/')?;
    let feature = from.split_once('/').map_or("", |p| p.0);
    let peer = to.split_once('/').map_or("", |p| p.0);
    let allowed = match (src, dst) {
        ("include", _) => false,
        ("examples", "include") => true,
        ("examples", _) => false,
        ("tests" | "fuzz", _) if feature == "support" => false,
        ("tests" | "fuzz", "src") if feature == "abi" => false,
        (_, "src") if current && to.ends_with(".c") => false,
        ("src", "src") if feature == "common" => {
            peer == "common"
                && matches!(
                    (support(from), support(to)),
                    ("span", "compiler") | ("checked", "compiler" | "status")
                )
        }
        // Constants are a leaf. The private header may refer to them,
        // while the FFI header depends only on common support.
        ("src", "src") if current && header(from, feature, "_constants.h") => false,
        ("src", "src") if current && header(from, feature, ".h") => peer == "common",
        ("src", "src") if current && header(from, feature, "_internal.h") => {
            peer == "common" || feature == peer && header(to, peer, "_constants.h")
        }
        (_, "src") if current && header(to, peer, "_constants.h") => {
            src == "src" && feature == peer && from.ends_with(".c")
        }
        // A same-feature unit test can seed state through the internal header.
        (_, "src") if current && header(to, peer, "_internal.h") => {
            matches!(src, "src" | "tests") && feature == peer && from.ends_with(".c")
        }
        ("src", "src") => feature.is_empty() || feature == peer || peer == "common",
        ("src", _) => false,
        ("tests", "include") => matches!(feature, "abi" | ""),
        ("tests" | "fuzz", "src") => peer == "common" || feature == peer,
        ("tests" | "fuzz", "examples" | "include") => false,
        ("tests" | "fuzz", "tests" | "fuzz") => {
            src == dst && (feature.is_empty() || peer == "support" || feature == peer)
        }
        _ => true,
    };
    (!allowed)
        .then(|| format!("forbidden c-lib include {src}/{feature} -> {dst}/{peer} via '{dest}'"))
}
