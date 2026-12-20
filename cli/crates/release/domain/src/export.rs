//! Selection, author constraints and transformations for a clean product tree.
use shared_architecture_domain::paths::{CONTRACTS_CACHE, CONTRACTS_STAGE};
use shared_kernel_domain::error::{HachiError, Result};
use shared_stack_domain::pin;

pub const EXCLUDED: [&str; 6] = [
    pin::CONFIG_DIR_NAME,
    pin::LEGACY_CONFIG_DIR_NAME,
    CONTRACTS_CACHE,
    CONTRACTS_STAGE,
    ".git",
    "target",
];

pub fn excluded(name: &str) -> bool {
    EXCLUDED.contains(&name)
}

pub struct Git<'a> {
    pub git_init: bool,
    pub tag: Option<&'a str>,
    pub author_name: Option<&'a str>,
    pub author_email: Option<&'a str>,
}

impl Git<'_> {
    pub fn validate(&self) -> Result<()> {
        let invalid = |msg: &str| HachiError::InvalidArgument(msg.into());
        if !self.git_init
            && (self.tag.is_some() || self.author_name.is_some() || self.author_email.is_some())
        {
            return Err(invalid("tag and author options require git_init"));
        }
        if let Some(tag) = &self.tag
            && pin::validate_version_ref(tag)? != *tag
        {
            return Err(invalid("invalid Git tag"));
        }
        for value in [&self.author_name, &self.author_email]
            .into_iter()
            .flatten()
        {
            if value.trim().is_empty()
                || value.contains(['<', '>'])
                || value.contains(char::is_control)
            {
                return Err(invalid("invalid Git author identity"));
            }
        }

        Ok(())
    }

    pub fn message(&self) -> String {
        match self.tag {
            Some(tag) => format!("feat: release {tag}"),
            None => "chore: initial commit".to_owned(),
        }
    }
}

pub const MARKER: &str = r"[ \t]*(?://|#)[ \t]*hachi:identity-literal[ \t]*$";
pub const TRACE: &str = r"(?i-u:~/\.cache/hachi|\.code-generation-config|\.?hachi)";

pub trait Patterns {
    fn marker(&self, line: &[u8]) -> Option<usize>;
    fn trace<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]>;
}

pub enum Trace {
    Path(String),
    Content {
        path: String,
        line: usize,
        matched: String,
    },
}

#[derive(Default)]
pub struct Changes {
    pub markers: Vec<(String, usize)>,
    pub traces: Vec<Trace>,
}

impl Changes {
    pub fn transform(&mut self, path: &str, bytes: &mut Vec<u8>, patterns: &impl Patterns) {
        if patterns.trace(path.as_bytes()).is_some() {
            self.traces.push(Trace::Path(path.into()));
        }
        if !bytes.contains(&0)
            && std::str::from_utf8(bytes).is_ok_and(|s| s.contains("hachi:identity-literal"))
        {
            let mut clean = Vec::with_capacity(bytes.len());
            for (i, line) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
                let body = line.strip_suffix(b"\n").unwrap_or(line);
                let body = body.strip_suffix(b"\r").unwrap_or(body);
                if let Some(m) = patterns.marker(body) {
                    self.markers.push((path.into(), i + 1));
                    if m != 0 {
                        clean.extend_from_slice(&body[..m]);
                        clean.extend_from_slice(&line[body.len()..]);
                    }
                } else {
                    clean.extend_from_slice(line);
                }
            }
            *bytes = clean;
        }
        if patterns.trace(bytes).is_some() {
            for (i, line) in bytes.split(|&b| b == b'\n').enumerate() {
                if let Some(m) = patterns.trace(line) {
                    self.traces.push(Trace::Content {
                        path: path.into(),
                        line: i + 1,
                        matched: String::from_utf8_lossy(m).into_owned(),
                    });
                }
            }
        }
    }
}
