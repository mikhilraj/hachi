//! c-lib has ABI, feature and verification folders, independent of C targets.

fn support(path: &str) -> &str {
    path.rsplit_once("_native_")
        .and_then(|(_, s)| s.strip_suffix(".h"))
        .unwrap_or("")
}

pub fn c_lib_problem(file: &str, dest: &str) -> Option<String> {
    let (src, from) = file.strip_prefix("c/")?.split_once('/')?;
    let (dst, to) = dest.strip_prefix("c/")?.split_once('/')?;
    let feature = from.split_once('/').map_or("", |p| p.0);
    let peer = to.split_once('/').map_or("", |p| p.0);
    let allowed = match (src, dst) {
        ("include", _) => false,
        ("examples", "include") => true,
        ("examples", _) => false,
        ("src", "src") if feature == "common" => {
            peer == "common"
                && matches!(
                    (support(from), support(to)),
                    ("span", "compiler") | ("checked", "compiler" | "status")
                )
        }
        ("src", "src") => feature.is_empty() || feature == peer || peer == "common",
        ("src", _) => false,
        ("tests" | "fuzz", _) if feature == "support" => false,
        ("tests", "include") => matches!(feature, "abi" | ""),
        ("tests" | "fuzz", "src") => feature != "abi" && (peer == "common" || feature == peer),
        ("tests" | "fuzz", "examples" | "include") => false,
        ("tests" | "fuzz", "tests" | "fuzz") => {
            src == dst && (feature.is_empty() || peer == "support" || feature == peer)
        }
        _ => true,
    };
    (!allowed)
        .then(|| format!("forbidden c-lib include {src}/{feature} -> {dst}/{peer} via '{dest}'"))
}
