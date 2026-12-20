//! ABI owners are fixed even for conditional functions. Build features must
//! never silently change which crate publishes the SDK or graphics ABI.
#[derive(Default, Clone, Copy, Debug)]
pub enum Visibility {
    #[default]
    Private,
    Restricted,
    Public,
}

#[derive(Default)]
pub struct Prefix {
    pub visibility: Visibility,
    pub unsafe_fn: bool,
    pub debug_validation: bool,
    pub export_line: Option<usize>,
    pub unsafe_no_mangle: bool,
}

pub enum Site<'a> {
    Function(&'a str),
    Import,
    Type,
}

pub const EXPORT: &str =
    "only JNI_OnLoad may have an export attribute ([forbidden_edges] graphics_exports)";
const SYSTEM: &str = "forbidden extern \"system\" item (only JNI_OnLoad, private registered natives and the gated debug_callback are allowed) ([forbidden_edges] graphics_exports)";

#[derive(Default)]
pub struct Inspection {
    jni_onload: bool,
}

impl Inspection {
    pub fn check(
        &mut self,
        path: &str,
        abi: &str,
        site: Site<'_>,
        prefix: &Prefix,
        attribute: bool,
    ) -> Option<&'static str> {
        let graphics = path.starts_with("graphics/");
        if matches!(abi, "C" | "C-unwind") {
            if graphics {
                return Some(
                    "extern \"C\" is forbidden in graphics/ ([forbidden_edges] graphics_exports)",
                );
            }
            if path.starts_with("sdk/") {
                if matches!(site, Site::Import)
                    && !path.starts_with("sdk/crates/shared/native/infrastructure/")
                {
                    return Some(
                        "extern \"C\" import block outside shared-native-infrastructure ([forbidden_edges] extern_c_imports)",
                    );
                }
                if matches!(site, Site::Function(_))
                    && prefix.export_line.is_some()
                    && !path.starts_with("sdk/crates/shared/cabi/presentation/")
                {
                    return Some(
                        "extern \"C\" export outside shared-cabi-presentation ([forbidden_edges] extern_c_exports)",
                    );
                }
            }
            if path.starts_with("desktop/")
                && matches!(site, Site::Import)
                && !path.starts_with("desktop/crates/shell/infrastructure/src/core/")
            {
                return Some(
                    "extern \"C\" block outside desktop/crates/shell/infrastructure/src/core/ ([forbidden_edges] extern_c_imports, S-66)",
                );
            }
        }
        if !graphics || !matches!(abi, "system" | "system-unwind") {
            return (graphics && prefix.export_line.is_some()).then_some(EXPORT);
        }
        let Site::Function(name) = site else {
            return Some(SYSTEM);
        };
        if attribute || abi != "system" {
            return Some(SYSTEM);
        }
        if path == "graphics/android-cdylib/src/jni_onload.rs"
            && !self.jni_onload
            && name == "JNI_OnLoad"
            && matches!(prefix.visibility, Visibility::Public)
            && prefix.unsafe_fn
            && prefix.unsafe_no_mangle
        {
            self.jni_onload = true;
            return None;
        }
        if matches!(prefix.visibility, Visibility::Private)
            && prefix.export_line.is_none()
            && (path.starts_with("graphics/crates/android/presentation/src/exports/")
                && name != "JNI_OnLoad"
                || path == "graphics/crates/vulkan/infrastructure/src/vk/debug.rs"
                    && prefix.debug_validation
                    && prefix.unsafe_fn
                    && name == "debug_callback")
        {
            return None;
        }
        Some(SYSTEM)
    }
}
