//! Remove authorized forms before checking each value again. In particular,
//! filenames have stricter case and boundary rules than PascalCase symbols.
use rename_application::Line;
use rename_domain::Identity;
use shared_text_infrastructure::regex::{self, Regex, escape};

pub(super) struct Derived {
    plugin: Regex,
    artifact: Regex,
    pbx: Regex,
    ordinary: Regex,
    prefixes: Regex,
    xcode: Regex,
    watch: Regex,
    identifier: Option<Regex>,
}

fn filename_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-')
}

fn artifact_suffix(rest: &str) -> bool {
    let Some(rest) = rest.strip_prefix('.') else {
        return false;
    };
    let suffix = rest
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    matches!(
        suffix.to_ascii_lowercase().as_str(),
        "xcodeproj"
            | "xcworkspace"
            | "xctestplan"
            | "entitlements"
            | "xcarchive"
            | "xcscheme"
            | "app"
            | "zip"
            | "bak"
    )
}

fn remove_bounded(text: &str, pattern: &Regex, accept: impl Fn(&str) -> bool) -> String {
    let mut result = String::new();
    let mut start = 0;
    for item in pattern.find_iter(text) {
        if text[..item.start()]
            .bytes()
            .next_back()
            .is_some_and(filename_char)
            || text[item.end()..].bytes().next().is_some_and(filename_char)
            || !accept(item.as_str())
        {
            continue;
        }
        result.push_str(&text[start..item.start()]);
        start = item.end();
    }
    result.push_str(&text[start..]);
    result
}

fn ordinary(id: &Identity) -> Result<Regex, regex::Error> {
    let name = &id.name;
    let mut forms = vec![
        format!("configs/{name}.env.example"),
        format!("@{name}/"),
        format!("files/{name}_sdk/"),
        format!("CoroutineName(\"{name}-sdk\")"),
    ];
    for stem in ["graphics", "core"] {
        for suffix in [".dylib", ".so", ".a", ""] {
            forms.push(format!("lib{name}_{stem}{suffix}"));
        }
    }
    for suffix in [
        "_graphics_web",
        "_graphics",
        "_wasm_runtime",
        "_runtime",
        "_backend",
        "_core.h",
        "_admin",
        "-desktop-tests",
        "-route-cert-v1",
        "-wasm-runtime",
        "-extension",
        "-graphics",
        "-runtime",
        "-ts-sdk",
        "-backend",
        "-desktop",
        "-route-v1",
        "-android",
        "-worker",
        "-core",
        "-sdk",
        "-web",
        "_core",
        "_sdk_",
    ] {
        forms.push(format!("{name}{suffix}"));
    }
    if !id.pascal.is_empty() {
        forms.push(format!("Theme.{}", id.pascal));
    }
    if !id.package.is_empty() {
        forms.push(format!("{name}@{}", id.package));
        forms.push(id.package.clone());
        forms.push(id.package.replace('.', "/"));
    }
    forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
    let alternatives = forms
        .iter()
        .map(|s| escape(s))
        .collect::<Vec<_>>()
        .join("|");
    Regex::new(&format!("(?i-u:{alternatives})"))
}

impl Derived {
    pub fn new(id: &Identity) -> Result<Self, regex::Error> {
        let name = escape(&id.name);
        let pascal = escape(&id.pascal);
        let plugin = Regex::new(&format!(
            r"{name}(?:\.(?:app(?:\.[a-z][a-z0-9_-]*)+|(?:sdk|wear)(?:\.[a-z][a-z0-9_-]*)*|desktop\.(?:instance|lock|sock)|desktop|graphics\.library)|/desktop)"
        ))?;
        let artifact = Regex::new(&format!(
            r"(?:{pascal}(?:Watch)?\.(?:xcodeproj|xcworkspace|xctestplan|entitlements)|{pascal}-(?:DeveloperID|MAS)\.entitlements|{pascal}\.(?:xcarchive|app|zip)|Watch/{pascal}Watch\.app|{name}(?:-watch)?\.xcscheme)"
        ))?;
        let pbx = Regex::new(&format!(r#"(?i-u:PBXProject "{pascal}(?:Watch)?")"#))?;
        let ordinary = ordinary(id)?;
        let prefixes = Regex::new(&format!(
            r"(?i-u:{name}|{}|{})_[A-Za-z0-9_]+",
            escape(&id.env),
            escape(&id.c_prefix)
        ))?;
        let xcode = Regex::new(&format!(
            r"-scheme\s+{name}(?:-watch)?|-testPlan\s+{pascal}(?:Watch)?"
        ))?;
        let watch = Regex::new(&format!("{name}-watch"))?;
        let identifier = (!pascal.is_empty())
            .then(|| Regex::new(&format!("{pascal}[A-Za-z0-9_]+")))
            .transpose()?;
        Ok(Self {
            plugin,
            artifact,
            pbx,
            ordinary,
            prefixes,
            xcode,
            watch,
            identifier,
        })
    }

    pub fn remove(&self, line: &Line<'_>, value: &str) -> String {
        let mut text = remove_bounded(value, &self.plugin, |s| {
            !s.split('.').any(|seg| seg == "bak")
        });
        if line.build {
            text = remove_bounded(&text, &self.artifact, |_| true);
        }
        if line.path.ends_with(".pbxproj") {
            text = self.pbx.replace_all(&text, "").into_owned();
        }
        let text = self.ordinary.replace_all(&text, "");
        let mut text = self.prefixes.replace_all(&text, "").into_owned();
        if line.xcodebuild {
            text = self
                .xcode
                .replace_all(&text, |c: &regex::Captures<'_>| {
                    if text[c.get(0).unwrap().end()..]
                        .bytes()
                        .next()
                        .is_some_and(filename_char)
                    {
                        c[0].to_owned()
                    } else {
                        String::new()
                    }
                })
                .into_owned();
        }
        if line.build {
            text = remove_bounded(&text, &self.watch, |_| true);
        }
        if let Some(pattern) = &self.identifier {
            text = pattern
                .replace_all(&text, |c: &regex::Captures<'_>| {
                    let item = c.get(0).unwrap();
                    let previous = text[..item.start()].bytes().next_back();
                    let joined = previous
                        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
                    if joined || artifact_suffix(&text[item.end()..]) {
                        c[0].to_owned()
                    } else {
                        String::new()
                    }
                })
                .into_owned();
        }
        text
    }
}
