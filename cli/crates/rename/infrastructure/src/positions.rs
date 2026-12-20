//! Whole-line exemptions precede occurrence-level masking. One legitimate
//! label must never hide an unrelated occurrence elsewhere on the same line.
use crate::{catalog, derived::Derived, xml};
use rename_application::Line;
use rename_domain::Identity;
use shared_text_infrastructure::regex::{self, Regex, escape};
use std::sync::LazyLock;

static FORMAT_JS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^web/apps/[^/]+/messages/[^/]+\.json$").unwrap());
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^web/extensions/browser-extension/src/(?:shared/i18n/manifestMessages\.ts|messages/[^/]+\.json|_locales/[^/]+/messages\.json)$").unwrap()
});
static LISTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^web/extensions/browser-extension/packaging/listings/[^/]+\.json$").unwrap()
});
static MESSAGE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*"?ext(?:Short)?Name"?\s*:\s*\{\s*$"#).unwrap());
static URL_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("BASE_URL_(?:PRODUCTION|STAGING)|base_url_(?:production|staging)|DEFAULT_DEVICE_LINK_URL|default_device_link_url|ENV_DEVICE_LINK_URL|env_device_link_url").unwrap()
});
static RUST_LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*"[^"\\]*"\s*[;,]?\s*$"#).unwrap());

pub(super) struct Positions<'a> {
    id: &'a Identity,
    derived: Derived,
    extension: Regex,
    message: Regex,
    title: Regex,
    tauri: Regex,
    nsis: Regex,
    notification: Regex,
    window: Regex,
    tray: Regex,
    notifier: Regex,
}

impl<'a> Positions<'a> {
    pub fn new(id: &'a Identity) -> Result<Self, regex::Error> {
        let d = escape(&id.display);
        Ok(Self {
            id,
            derived: Derived::new(id)?,
            extension: Regex::new(&format!(
                r#"^\s*"?ext(?:Short)?Name"?\s*:\s*"{d}"\s*,?\s*$"#
            ))?,
            message: Regex::new(&format!(r#"^\s*"?message"?\s*:\s*"{d}"\s*,?\s*$"#))?,
            title: Regex::new(&format!(r#"^\s*"title"\s*:\s*"{d}"\s*,?\s*$"#))?,
            tauri: Regex::new(&format!(r#"^\s*(?:productName|title)\s*=\s*"{d}"\s*$"#))?,
            nsis: Regex::new(&format!(
                r#"^\s*!define\s+(?:APP_NAME\s+"|INSTALL_DIR\s+"\$[A-Za-z0-9_]+\\+){d}"\s*$"#
            ))?,
            notification: Regex::new(&format!(
                r#"^\s*(?:pub(?:\([^)]*\))?\s+)?const\s+NOTIFICATION_TITLE\s*:\s*&(?:'static\s+)?str\s*=\s*"{d}"\s*;\s*$"#
            ))?,
            window: Regex::new(&format!(r#"\.title\(\s*"{d}"\s*\)"#))?,
            tray: Regex::new(&format!(
                r#"\.(?:tooltip\(\s*"{d}"\s*\)|set_tooltip\(\s*Some\(\s*"{d}"\s*\)\s*\))"#
            ))?,
            notifier: Regex::new(&format!(r#"Notifier::open\(\s*"{d}"\s*\)"#))?,
        })
    }

    pub fn mask(&self, path: &str, text: &str) -> Option<String> {
        if FORMAT_JS.is_match(path) {
            catalog::mask(text, &self.id.display)
        } else if path.starts_with("desktop/") && path.ends_with("/AppxManifest.xml") {
            xml::appx(text, &self.id.display)
        } else {
            None
        }
    }

    fn whole_line(&self, line: &Line<'_>, value: &str) -> Option<bool> {
        let path = line.path;
        let text = line.text;
        if ["Cargo.toml", "Cargo.lock", "pyproject.toml", "uv.lock"]
            .iter()
            .any(|s| path.ends_with(s))
            && text
                .trim_start()
                .strip_prefix("name")
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        {
            return Some(true);
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("user-agent")
            && ["android", "core"]
                .iter()
                .any(|s| lower.contains(&format!("{}-{s}", self.id.name.to_ascii_lowercase())))
        {
            return Some(true);
        }
        for host in &self.id.hosts {
            if host.is_empty() || !lower.contains(&host.to_ascii_lowercase()) {
                continue;
            }
            if URL_KEY.is_match(text)
                || (path.ends_with(".rs")
                    && RUST_LITERAL.is_match(text)
                    && URL_KEY.is_match(line.previous)
                    && line.previous.trim_end().ends_with('='))
            {
                return Some(true);
            }
            if value.eq_ignore_ascii_case(host) {
                return Some(false);
            }
        }
        if xml::resource(path, text, line.previous, &self.id.display) {
            return Some(true);
        }
        if EXTENSION.is_match(path)
            && (self.extension.is_match(text)
                || self.message.is_match(text) && MESSAGE_KEY.is_match(line.previous_nonblank))
        {
            return Some(true);
        }
        if LISTING.is_match(path) && self.title.is_match(text) {
            return Some(true);
        }
        if path.starts_with("desktop/")
            && (path.ends_with("/Tauri.toml") && self.tauri.is_match(text)
                || (path.ends_with(".nsi") || path.ends_with(".nsh")) && self.nsis.is_match(text)
                || path.ends_with(".rs") && self.notification.is_match(text))
        {
            return Some(true);
        }
        None
    }

    pub fn allowed(&self, line: &Line<'_>, value: &str) -> bool {
        if let Some(result) = self.whole_line(line, value) {
            return result;
        }
        let path = line.path;
        let label = if path.starts_with("desktop/") {
            match path.rsplit('/').next() {
                Some("window.rs") => Some(&self.window),
                Some("tray.rs") => Some(&self.tray),
                Some("notifications.rs") => Some(&self.notifier),
                _ => None,
            }
        } else {
            None
        };
        let masked;
        let text = if let Some(pattern) = label {
            masked = pattern.replace_all(line.text, " ");
            &*masked
        } else {
            line.text
        };
        if !text.to_ascii_lowercase().contains(value) {
            return true;
        }
        if value.eq_ignore_ascii_case(&self.id.display)
            && !self.id.name.to_ascii_lowercase().contains(value)
            && !self.derived.remove(line, &self.id.display).is_empty()
        {
            return false;
        }
        !self
            .derived
            .remove(line, text)
            .to_ascii_lowercase()
            .contains(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn decision(path: &str, text: &str) -> bool {
        let id = Identity::from_fields(|key| {
            match key {
                "display_name" => "Acme Reader",
                "kotlin_base_package" => "com.acme.demo",
                "base_url_production" | "base_url_staging" => "",
                _ => "acme",
            }
            .to_string()
        })
        .unwrap();
        let rules = Positions::new(&id).unwrap();
        let line = Line {
            path,
            text,
            previous: "",
            previous_nonblank: "",
            build: path == "Justfile",
            xcodebuild: text.contains("xcodebuild"),
        };
        rules.allowed(&line, "acme")
    }
    #[test]
    fn rejects_stray_prose_and_backup_suffixes() {
        for good in [
            "acme.app.android",
            "acme.sdk.bakery",
            "AcmeWatch.xcodeproj",
            "xcodebuild -scheme acme -testPlan AcmeWatch",
            "AcmeSdk",
            "ACME_DB_URL",
            "com.acme.demo",
        ] {
            assert!(decision("Justfile", good), "{good}");
        }
        for bad in [
            "AcmeWatch.xcodeproj.bak",
            "MyAcme.app",
            "acme.app.bak.test",
            "acme.desktop.sock.bak",
            "acme-sdk Acme",
        ] {
            assert!(!decision("Justfile", bad), "{bad}");
        }
        assert!(!decision("docs/notes.md", "Acme.app"));
        assert!(decision(
            "desktop/src/window.rs",
            r#"AcmeCore::new().title("Acme Reader")"#
        ));
        assert!(!decision(
            "desktop/src/window.rs",
            r#"acme.title("Acme Reader").desktop()"#
        ));
    }
}
