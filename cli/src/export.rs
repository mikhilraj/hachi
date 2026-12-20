//! Build a standalone product tree without modifying the source or inheriting its history.
use crate::dir::{Dir, EntryKind};
use crate::error::{HachiError, Result};
use crate::{graph, pin, proc};
use serde::Deserialize;
use shared_serialization_infrastructure::serde_json::{Value, json};
use shared_text_infrastructure::regex::bytes::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

#[derive(Deserialize)]
pub struct Export {
    pub repo_dir: PathBuf,
    pub output_dir: PathBuf,
    #[serde(default)]
    pub git_init: bool,
    pub tag: Option<String>,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
    #[serde(default)]
    pub approve: bool,
}

fn invalid(message: &str) -> HachiError {
    HachiError::InvalidArgument(message.into())
}

// Resolve *before* creating anything, including missing parent directories.
// A symlinked ancestor or a ".." must not disguise a destination in the source.
fn destination(source: &Path, output: &Path) -> Result<PathBuf> {
    let absolute = pin::absolutize_path(output)?;
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::new();
    while fs::symlink_metadata(ancestor).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        missing.push(
            ancestor
                .file_name()
                .ok_or_else(|| invalid("invalid output directory"))?,
        );
        ancestor = ancestor
            .parent()
            .ok_or_else(|| invalid("invalid output directory"))?;
    }
    let mut path = ancestor
        .canonicalize()
        .map_err(|e| HachiError::io(ancestor, e))?;
    if path.starts_with(source) {
        return Err(invalid("output directory must be outside repo_dir"));
    }
    if missing.is_empty() && (absolute.is_symlink() || !Dir::open(&path)?.entry_names()?.is_empty())
    {
        return Err(invalid(
            "output must be absent or an empty, non-symlink directory",
        ));
    }
    path.extend(missing.into_iter().rev());
    Ok(path)
}

fn excluded(name: &str) -> bool {
    pin::is_config_dir_name(name) || matches!(name, ".git" | "target")
}

// Without a Git index (e.g. a freshly initialized project) enumerate regular
// files through the same non-following handles, never descending into metadata.
fn unversioned(root: &Dir, prefix: &str, files: &mut BTreeSet<String>) -> Result<()> {
    for name in root.entry_names()? {
        proc::check_cancelled()?;
        let name = name
            .to_str()
            .ok_or_else(|| invalid("non-UTF-8 file name"))?;
        if name == ".gitignore" {
            return Err(invalid(
                "a Git working tree is required to honor .gitignore",
            ));
        }
        let path = format!("{prefix}{name}");
        if !excluded(name)
            && root.kind(name)? == Some(EntryKind::Dir)
            && let Some(dir) = root.open_dir(name)?
        {
            unversioned(&dir, &format!("{path}/"), files)?;
        } else {
            files.insert(path);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Report {
    files: Vec<String>,
    stripped: BTreeSet<String>,
    markers: Vec<Value>,
    traces: Vec<Value>,
    license_text: Option<String>,
    notice_text: Option<String>,
    readme_text: Option<String>,
}

impl Report {
    fn transform(&mut self, path: &str, bytes: &mut Vec<u8>) {
        static MARKER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"[ \t]*(?://|#)[ \t]*hachi:identity-literal[ \t]*$").unwrap()
        });
        static TRACE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i-u:~/\.cache/hachi|\.code-generation-config|\.?hachi)").unwrap()
        });
        if TRACE.is_match(path.as_bytes()) {
            self.traces.push(json!({"path":path,"kind":"path"}));
        }
        if !bytes.contains(&0)
            && std::str::from_utf8(bytes).is_ok_and(|s| s.contains("hachi:identity-literal"))
        {
            let mut clean = Vec::with_capacity(bytes.len());
            for (i, line) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
                let body = line.strip_suffix(b"\n").unwrap_or(line);
                let body = body.strip_suffix(b"\r").unwrap_or(body);
                if let Some(m) = MARKER.find(body) {
                    self.markers.push(json!({"path":path,"line":i+1}));
                    if m.start() != 0 {
                        clean.extend_from_slice(&body[..m.start()]);
                        clean.extend_from_slice(&line[body.len()..]);
                    }
                } else {
                    clean.extend_from_slice(line);
                }
            }
            *bytes = clean;
        }
        if TRACE.is_match(bytes) {
            for (i, line) in bytes.split(|&b| b == b'\n').enumerate() {
                if let Some(m) = TRACE.find(line) {
                    self.traces.push(json!({"path":path,"line":i+1,"kind":"content","match":String::from_utf8_lossy(m.as_bytes())}));
                }
            }
        }
        match path {
            "LICENSE" => self.license_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            "NOTICE" => self.notice_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            "README.md" => self.readme_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            _ => {}
        }
    }

    fn oss_hygiene(&self) -> Value {
        let mut warnings = Vec::new();
        let is_apache = self
            .license_text
            .as_deref()
            .is_some_and(|text| text.contains("Apache License"));
        if is_apache {
            match self.notice_text.as_deref() {
                None => warnings.push(json!({
                    "code": "apache_missing_notice",
                    "path": "NOTICE",
                    "message": "Apache-2.0 repository is missing a root NOTICE file."
                })),
                Some(notice) => {
                    if !notice.contains("Apache License") || !notice.contains("4(d)") {
                        warnings.push(json!({
                            "code": "notice_missing_attribution",
                            "path": "NOTICE",
                            "message": "NOTICE file should include Apache License 2.0 §4(b)/(c)/(d) derivative attribution."
                        }));
                    }
                }
            }
            if let Some(readme) = self.readme_text.as_deref()
                && !readme.contains("NOTICE")
            {
                warnings.push(json!({
                    "code": "readme_missing_notice_link",
                    "path": "README.md",
                    "message": "Apache-2.0 README.md should link NOTICE in its License & Attribution section."
                }));
            }
        }
        if let Some(readme) = self.readme_text.as_deref() {
            if readme.contains("is a modular, contract-driven codebase") {
                warnings.push(json!({
                    "code": "readme_generic_boilerplate",
                    "path": "README.md",
                    "message": "README.md contains generic scaffold filler; replace with concrete product copy."
                }));
            }
            let h2_count = readme
                .lines()
                .filter(|line| line.starts_with("## "))
                .count();
            let has_divider = readme.lines().any(|line| line.trim() == "---");
            if h2_count >= 3 && !has_divider {
                warnings.push(json!({
                    "code": "readme_missing_dividers",
                    "path": "README.md",
                    "message": "README.md has multiple sections without horizontal dividers (---) for visual separation."
                }));
            }
            let has_visual =
                readme.contains("```mermaid") || readme.contains("\n| ") || readme.contains("> [!");
            if h2_count >= 3 && !has_visual {
                warnings.push(json!({
                    "code": "readme_missing_visuals",
                    "path": "README.md",
                    "message": "README.md should use GFM visuals (Mermaid diagram, Markdown table, or GitHub alert callout) to break up text."
                }));
            }
            let has_alert = readme.contains("> [!");
            if h2_count >= 3 && !has_alert {
                warnings.push(json!({
                    "code": "readme_missing_callout",
                    "path": "README.md",
                    "message": "README.md should include at least one GitHub callout alert (> [!IMPORTANT] or > [!NOTE]) highlighting key invariants."
                }));
            }
            let emoji_bullets = readme
                .lines()
                .filter(|line| {
                    let t = line.trim_start();
                    t.starts_with("- ")
                        && t[2..].chars().next().is_some_and(|c| c as u32 >= 0x1F300)
                })
                .count();
            if emoji_bullets >= 3 {
                warnings.push(json!({
                    "code": "readme_emoji_bullet_spam",
                    "path": "README.md",
                    "message": "Avoid emoji-spammed bullets; use bold-lead em-dash bullets ('- **Label** — detail.') and restrained geometric glyphs."
                }));
            }
            let mut in_fence = false;
            let mut prose_run = 0usize;
            let mut run_start = 0usize;
            for (idx, line) in readme.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("```") {
                    in_fence = !in_fence;
                    prose_run = 0;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let is_prose = !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && !trimmed.starts_with('-')
                    && !trimmed.starts_with('*')
                    && !trimmed.starts_with('|')
                    && !trimmed.starts_with('>')
                    && !trimmed.starts_with('<')
                    && !trimmed.starts_with('[')
                    && !trimmed.chars().next().is_some_and(|c| c.is_ascii_digit());
                if is_prose {
                    if prose_run == 0 {
                        run_start = idx + 1;
                    }
                    prose_run += 1;
                    if prose_run == 7 {
                        warnings.push(json!({
                            "code": "readme_wall_of_text",
                            "path": "README.md",
                            "line": run_start,
                            "message": "README.md has a dense paragraph (> 6 consecutive lines); split into shorter paragraphs, bullets, or tables."
                        }));
                    }
                } else {
                    prose_run = 0;
                }
            }
        }
        json!({"clean": warnings.is_empty(), "warnings": warnings})
    }

    fn copy(&mut self, source: &Dir, output: Option<&Dir>, path: String) -> Result<()> {
        proc::check_cancelled()?;
        if path.split('/').any(excluded) {
            self.stripped.insert(path);
            return Ok(());
        }
        if graph::compile::path(&path)? != path {
            return Err(invalid("unsupported export path"));
        }
        let parts: Vec<_> = path.split('/').collect();
        let (name, parents) = parts.split_last().unwrap();
        let Some(parent) = source.walk(parents)? else {
            return Ok(());
        };
        match parent.kind(name)? {
            None | Some(EntryKind::Dir) => return Ok(()), // deleted file or gitlink
            Some(EntryKind::File) => {}
            _ => {
                self.stripped.insert(path);
                return Ok(());
            }
        }
        let (mut file, _) = parent
            .open_file(name)?
            .ok_or_else(|| invalid("export source changed"))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| HachiError::io(source.path().join(&path), e))?;
        self.transform(&path, &mut bytes);
        if let Some(output) = output {
            let mut dst = output.try_clone()?;
            for dir in parents {
                dst = match dst.open_dir(dir)? {
                    Some(existing) => existing,
                    None => dst.create_dir(dir, false)?,
                };
            }
            #[cfg(unix)]
            let mut out = {
                use std::os::unix::fs::PermissionsExt;
                let mode = file
                    .metadata()
                    .map_err(|e| HachiError::io(source.path().join(&path), e))?
                    .permissions()
                    .mode();
                dst.create_file_with_mode(name, mode & 0o777)?
            };
            #[cfg(not(unix))]
            let mut out = dst.create_file(name, false)?;
            out.write_all(&bytes)
                .map_err(|e| HachiError::io(dst.path().join(name), e))?;
        }
        self.files.push(path);
        Ok(())
    }
}

impl Export {
    fn init_git(&self, dir: &Path) -> Result<()> {
        let git = |args: &[&str]| {
            let mut cmd = Command::new("git");
            proc::clear_git_repo_env(&mut cmd);
            cmd.current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .env("GIT_CONFIG_COUNT", "0")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_ATTR_NOSYSTEM", "1");
            for role in ["AUTHOR", "COMMITTER"] {
                cmd.env(
                    format!("GIT_{role}_NAME"),
                    self.author_name.as_deref().unwrap_or("Project Authors"),
                )
                .env(
                    format!("GIT_{role}_EMAIL"),
                    self.author_email
                        .as_deref()
                        .unwrap_or("authors@example.invalid"),
                );
            }
            cmd.args(args);
            let out = proc::run_scoped_command(
                &mut cmd,
                proc::timeout_from_env(proc::ENV_GIT_TIMEOUT_SECS, proc::DEFAULT_TIMEOUT_SECS),
                proc::MAX_OUTPUT_BYTES,
                |e| HachiError::Git(e.to_string()),
            )?;
            if out.timed_out || !out.status.success() {
                return Err(HachiError::Git(format!("export git {} failed", args[0])));
            }
            Ok(())
        };
        git(&["init", "--template=", "--initial-branch=main"])?;
        git(&["add", "--force", "--all", "--", "."])?;
        let message = match &self.tag {
            Some(tag) => format!("feat: release {tag}"),
            None => "chore: initial commit".to_owned(),
        };
        git(&["commit", "--allow-empty", "-m", &message])?;
        if let Some(tag) = &self.tag {
            git(&["tag", "-a", tag, "-m", tag])?;
        }
        Ok(())
    }

    fn build(&self, source: &Dir, output: Option<&Dir>) -> Result<Value> {
        let mut report = Report::default();
        let files = match graph::git_sources(source, &BTreeSet::from([".".into()]))? {
            Some(selected) => selected,
            None => {
                let mut files = BTreeSet::new();
                unversioned(source, "", &mut files)?;
                files
            }
        };
        for name in [
            pin::CONFIG_DIR_NAME,
            pin::LEGACY_CONFIG_DIR_NAME,
            ".git",
            "target",
        ] {
            if source.kind(name)?.is_some() {
                report.stripped.insert(format!("{name}/"));
            }
        }
        for file in files {
            report.copy(source, output, file)?;
        }
        if self.git_init
            && let Some(dir) = output
        {
            self.init_git(dir.path())?;
        }
        let oss_hygiene = report.oss_hygiene();
        let audit_summary = graph::audit_summary(source.path());
        Ok(json!({"dry_run":!self.approve,"output_dir":self.output_dir,
            "files_to_export":report.files,"files_stripped":report.stripped,
            "markers_stripped":report.markers,"clean_export":report.traces.is_empty(),
            "remaining_traces":report.traces,"oss_hygiene":oss_hygiene,
            "audit_summary":audit_summary,"git_init":self.git_init,"tag":self.tag}))
    }

    pub fn run(&self) -> Result<Value> {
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
        let repo = self
            .repo_dir
            .canonicalize()
            .map_err(|e| HachiError::io(&self.repo_dir, e))?;
        let source = Dir::open(&repo)?;
        let output = destination(&repo, &self.output_dir)?;
        if !self.approve {
            return self.build(&source, None);
        }
        let name = output
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("invalid output name"))?;
        let parent = output
            .parent()
            .ok_or_else(|| invalid("invalid output parent"))?;
        fs::create_dir_all(parent).map_err(|e| HachiError::io(parent, e))?;
        let parent = Dir::open(parent)?;
        let temporary = pin::temp_name("export");
        let stage = parent.create_dir(&temporary, true)?;
        let result = self.build(&source, Some(&stage)).and_then(|report| {
            proc::check_cancelled()?;
            // Directory rename cannot replace a nonempty directory.
            if parent.open_dir(name)?.is_some() {
                parent.rename(&temporary, &parent, name)?;
            } else {
                parent.rename_new(&temporary, &parent, name)?;
            }
            Ok(report)
        });
        if result.is_err()
            && parent
                .open_dir(&temporary)?
                .is_some_and(|d| d.is_same_dir(&stage).unwrap_or(false))
        {
            parent.remove_tree(&temporary)?;
        }
        result
    }
}
