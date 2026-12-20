//! Tracked inputs and mutations of a disposable Git worktree.
//! Fixtures are inert data. No command, path to an executable or environment
//! variable is accepted from a case.
use shared_platform_infrastructure::{proc::clear_git_repo_env, publication::temp_name};
use shared_serialization_infrastructure::serde::Deserialize;
use shared_serialization_infrastructure::{serde_json, toml};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

pub type Files = BTreeMap<String, String>;

pub fn stack() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

#[derive(Default, Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
#[serde(default, deny_unknown_fields)]
pub struct Case {
    pub id: usize,
    pub test: String,
    pub files: Files,
    templates: Files,
    raw_hex: Files,
    untracked: Files,
    missing: Vec<String>,
    links: Vec<String>,
    unreadable: Vec<String>,
    bad_index: bool,
    pub absent_stack: bool,
    external: bool,
    pub contains: Option<String>,
    pub count: Option<usize>,
    pub findings: Vec<String>,
    pub stdout: Option<String>,
    pub stderr: String,
    pub error: Option<String>,
}

pub fn read(input: &str, expected: usize) -> Vec<Case> {
    let mut seen = BTreeSet::new();
    let cases: Vec<_> = input
        .lines()
        .enumerate()
        .map(|(n, line)| {
            let mut case: Case =
                serde_json::from_str(line).unwrap_or_else(|e| panic!("case line {}: {e}", n + 1));
            assert!(
                case.id > 0 && seen.insert(case.id),
                "missing or duplicate case ID at line {}",
                n + 1
            );
            for (target, source) in &case.templates {
                assert!(case.files.insert(target.clone(), render(source)).is_none());
            }
            for text in case.files.values_mut().filter(|s| s.contains("<repeat-x-")) {
                for n in [9000, 10000, 100000] {
                    *text = text.replace(&format!("<repeat-x-{n}>"), &"x".repeat(n));
                }
                assert!(!text.contains("<repeat-x-"));
            }
            assert_nonempty(&case);
            case
        })
        .collect();
    assert_eq!(cases.len(), expected, "fixture coverage changed");
    cases
}

fn assert_nonempty(case: &Case) {
    assert!(
        !case.files.is_empty()
            || !case.raw_hex.is_empty()
            || !case.missing.is_empty()
            || !case.unreadable.is_empty(),
        "empty case {}",
        case.id
    );
}

// Read the checked-in templates so edits to their examples reach this suite.
fn render(source: &str) -> String {
    let (file, key) = source.split_once('#').unwrap();
    assert!(file.ends_with(".toml"));
    let doc = fs::read_to_string(under(stack(), file))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    let module = if key.ends_with("#shared") {
        "shared.books"
    } else {
        "books"
    };
    let (section, field) = key.trim_end_matches("#shared").split_once('.').unwrap();
    let mut text = doc[section][field].as_str().unwrap().to_owned();
    for (slot, value) in [
        ("worker_package", "relay"),
        ("module", module),
        ("project", "demo"),
        ("c_prefix", "demo"),
        ("date", "19th-Dec-2026"),
        ("author", "Author"),
        ("reviewer", "Reviewer"),
        ("domain_expert", "Expert"),
        ("VALIDATION_ERROR_CODE", "invalid"),
        ("NOT_FOUND_ERROR_CODE", "missing"),
        ("CONFLICT_ERROR_CODE", "conflict"),
        ("UNAVAILABLE_ERROR_CODE", "offline"),
        ("INTERNAL_ERROR_CODE", "internal"),
    ] {
        text = text.replace(&format!("{{{slot}}}"), value);
    }
    text
}

fn under(root: &Path, relative: &str) -> PathBuf {
    assert!(
        !relative.is_empty()
            && Path::new(relative).components().all(
                |c| matches!(c, Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))
            ),
        "invalid fixture path: {relative:?}"
    );
    root.join(relative)
}

impl Case {
    pub fn needs_git(&self) -> bool {
        self.external
            || self.absent_stack
            || self.bad_index
            || !self.raw_hex.is_empty()
            || !self.missing.is_empty()
            || !self.untracked.is_empty()
            || !self.links.is_empty()
            || !self.unreadable.is_empty()
    }
    pub fn supported(&self) -> bool {
        // Windows cannot materialize Unix names or modes. The source-only
        // matrix still exercises ordinary Windows paths on every platform.
        #[cfg(not(unix))]
        if !self.unreadable.is_empty()
            || !self.links.is_empty()
            || self
                .files
                .keys()
                .any(|k| k.contains(['\n', '\t', '\\', '"', ':']))
        {
            eprintln!("case {} uses Unix file semantics", self.id);
            return false;
        }
        #[cfg(unix)]
        if !self.unreadable.is_empty() && shared_platform_infrastructure::test_support::is_root() {
            eprintln!("case {} requires an unprivileged reader", self.id);
            return false;
        }
        true
    }
}

pub struct Repo(pub PathBuf, PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

impl Repo {
    pub fn new(case: &Case) -> Self {
        let root = std::env::temp_dir().join(temp_name("repository-parity"));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let repo = Self(root.join("work"), root);
        fs::create_dir(&repo.0).unwrap();
        repo.git(&["init", "-q"]);
        for (p, s) in &case.files {
            repo.write(p, s)
        }
        for (p, hex) in &case.raw_hex {
            assert_eq!(hex.len() % 2, 0);
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            repo.write(p, &bytes);
        }
        for p in case.missing.iter().chain(&case.unreadable) {
            repo.write(p, "")
        }
        repo.git(&["add", "-f", "-A"]);
        for p in &case.missing {
            fs::remove_file(under(&repo.0, p)).unwrap()
        }
        for (p, s) in &case.untracked {
            repo.write(p, s)
        }
        if case.bad_index {
            fs::write(repo.0.join(".git/index"), "not an index").unwrap()
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            for p in &case.unreadable {
                fs::set_permissions(under(&repo.0, p), fs::Permissions::from_mode(0o000)).unwrap()
            }
            // Install links last so no fixture write can traverse one.
            for p in &case.links {
                let path = under(&repo.0, p);
                if path.is_dir() {
                    fs::remove_dir(&path).unwrap()
                }
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                let outside = repo.1.join("outside");
                fs::create_dir_all(&outside).unwrap();
                symlink(outside, path).unwrap();
            }
        }
        repo
    }
    pub fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let p = under(&self.0, path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    pub fn git(&self, args: &[&str]) {
        let mut git = Command::new("git");
        clear_git_repo_env(&mut git);
        let output = git.current_dir(&self.0).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }
    pub fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hachi"));
        clear_git_repo_env(&mut cmd);
        cmd.current_dir(&self.0)
            .env("HACHI_LOCAL_PATH", stack())
            .env_remove("RENAME_CHECK_DEBUG")
            .arg("--offline");
        cmd
    }
}
