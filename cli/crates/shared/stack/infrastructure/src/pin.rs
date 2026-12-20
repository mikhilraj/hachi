//! Stack configuration, manifest serialization and confined file operations.

use shared_serialization_infrastructure::toml;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{self, Dir, EntryKind};
use shared_platform_infrastructure::publication::{
    Publication, STAGED_NAME, create_new_in, publish_in,
};
use shared_serialization_infrastructure::serde::{self, Deserialize, Serialize};
use shared_stack_domain::pin::{
    CONFIG_DIR_NAME, ENV_LOCAL_PATH, LEGACY_CONFIG_DIR_NAME, MANIFEST_FILE_NAME, PinSpec,
    stack_version_in_md,
};
use shared_text_infrastructure::casefold::case_fold;

// A dangling link or inaccessible .hachi must not silently redirect a read or
// write to the legacy tree. Callers still open the selected entry without following links.
pub fn config_dir_name(repo_root: &Path) -> &'static str {
    if fs::symlink_metadata(repo_root.join(CONFIG_DIR_NAME))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && fs::symlink_metadata(repo_root.join(LEGACY_CONFIG_DIR_NAME)).is_ok()
    {
        LEGACY_CONFIG_DIR_NAME
    } else {
        CONFIG_DIR_NAME
    }
}

pub fn resolve_config_dir(repo_root: &Path) -> PathBuf {
    repo_root.join(config_dir_name(repo_root))
}

/// Select the configuration root once. An invalid preferred entry must not
/// select defaults or activate a stale descriptor in the other directory.
pub fn open_config_dir(repo: &Dir) -> Result<Option<(&'static str, Dir)>> {
    let name = config_dir_name(repo.path());
    if let Some(dir) = repo.open_dir(name)? {
        return Ok(Some((name, dir)));
    }
    if repo.kind(name)?.is_some() {
        return Err(HachiError::InvalidManifest(format!(
            "not a directory: {name}"
        )));
    }
    Ok(None)
}

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;

/// Parsed `hachi.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct HachiManifest {
    #[serde(deserialize_with = "deserialize_pin_table")]
    pub hachi: HachiPin,
}

/// Serde also accepts a struct as a sequence of its fields. Check the TOML shape before
/// deserializing the pin so that every accepted manifest has a table we can rewrite.
fn deserialize_pin_table<'de, D>(deserializer: D) -> std::result::Result<HachiPin, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct PinTable;

    impl<'input> serde::de::Visitor<'input> for PinTable {
        type Value = HachiPin;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a [hachi] table")
        }

        fn visit_map<A>(self, map: A) -> std::result::Result<HachiPin, A::Error>
        where
            A: serde::de::MapAccess<'input>,
        {
            // Forward the original field deserializers to retain their source positions.
            HachiPin::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }

    deserializer.deserialize_map(PinTable)
}

/// `[hachi]` table inside `hachi.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct HachiPin {
    pub repo: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl HachiPin {
    pub(crate) fn validated(&self) -> Result<PinSpec> {
        PinSpec::validate(&self.repo, &self.version, self.sha256.as_deref())
    }
}

impl From<PinSpec> for HachiPin {
    fn from(spec: PinSpec) -> Self {
        let (repo, version, sha256) = spec.into_parts();
        Self {
            repo,
            version,
            sha256,
        }
    }
}

/// Verify that every path component from `repo_root` down through `components` contains no
/// symlinks and that any existing target resolves strictly inside `canonical(repo_root)`.
///
/// Missing trailing components return the confined path under `canonical(repo_root)` so callers
/// can distinguish missing files from symlink escapes.
pub fn confine_repo_subpath(repo_root: &Path, components: &[&str]) -> Result<PathBuf> {
    let root_meta = fs::symlink_metadata(repo_root).map_err(|e| HachiError::io(repo_root, e))?;
    if root_meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "symlink refused at repository root '{}'",
            repo_root.display()
        )));
    }
    let canonical_root = fs::canonicalize(repo_root).map_err(|e| HachiError::io(repo_root, e))?;
    let mut current = canonical_root.clone();
    let mut missing_hit = false;

    for (idx, segment) in components.iter().enumerate() {
        if let Some(problem) = dir::component_problem(segment) {
            return Err(HachiError::PathEscape(format!(
                "invalid path component '{segment}' below '{}': it is {problem}",
                repo_root.display()
            )));
        }
        current.push(segment);
        if missing_hit {
            continue;
        }
        let has_more = idx + 1 < components.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(HachiError::PathEscape(format!(
                        "symlink refused at '{}'",
                        current.display()
                    )));
                }
                if has_more && !meta.is_dir() {
                    missing_hit = true;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                missing_hit = true;
            }
            Err(err) => return Err(HachiError::io(&current, err)),
        }
    }

    if !missing_hit && fs::symlink_metadata(&current).is_ok() {
        let canonical = fs::canonicalize(&current).map_err(|e| HachiError::io(&current, e))?;
        if !canonical.starts_with(&canonical_root) {
            return Err(HachiError::PathEscape(format!(
                "resolved path '{}' leaves repository root '{}'",
                canonical.display(),
                canonical_root.display()
            )));
        }
        Ok(canonical)
    } else {
        Ok(current)
    }
}

/// Walk upward from `start` to locate the consumer repository root.
///
/// Prefers `.hachi/` then `.code-generation-config/` (refusing symlinks) and stops
/// at the nearest `.git` repository boundary so an unconfigured nested git repo never climbs out
/// to an enclosing ancestor's configuration directory. Fails with `NotFound` if `start` does
/// not exist.
pub fn discover_repo_root(start: &Path) -> Result<PathBuf> {
    let abs = absolutize_path(start)?;
    match fs::symlink_metadata(&abs) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(HachiError::NotFound(format!(
                "repository path '{}' does not exist",
                abs.display()
            )));
        }
        Err(err) => return Err(HachiError::io(&abs, err)),
    }
    let canonical_start = fs::canonicalize(&abs).map_err(|e| HachiError::io(&abs, e))?;
    let start_dir = if canonical_start.is_file() {
        canonical_start
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or(canonical_start)
    } else {
        canonical_start
    };

    let mut cur = start_dir.clone();
    loop {
        let cfg_candidate = resolve_config_dir(&cur);
        if let Ok(meta) = fs::symlink_metadata(&cfg_candidate) {
            if meta.file_type().is_symlink() {
                return Err(HachiError::PathEscape(format!(
                    "symlink refused at '{}'",
                    cfg_candidate.display()
                )));
            }
            if meta.is_dir() {
                return Ok(cur);
            }
            return Err(HachiError::InvalidManifest(format!(
                "not a directory: {}",
                cfg_candidate.display()
            )));
        }
        if fs::symlink_metadata(cur.join(".git")).is_ok() {
            return Ok(cur);
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent.to_path_buf(),
            _ => break,
        }
    }

    Ok(start_dir)
}

/// Absolutize a potentially relative path against the current working directory.
pub fn absolutize_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(env::current_dir()
            .map_err(|e| HachiError::io(path, e))?
            .join(path))
    }
}

/// Path to the selected `hachi.toml` under `repo_root`.
pub fn manifest_path(repo_root: &Path) -> PathBuf {
    resolve_config_dir(repo_root).join(MANIFEST_FILE_NAME)
}

/// Read the UTF-8 text of an opened regular file of `len` bytes, refusing more than `max_bytes`.
///
/// `path` only names the file in diagnostics.
pub fn read_text_capped(file: File, len: u64, path: &Path, max_bytes: u64) -> Result<String> {
    let too_large = || {
        HachiError::InvalidManifest(format!(
            "file '{}' exceeds {max_bytes} byte safety cap",
            path.display()
        ))
    };
    if len > max_bytes {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| HachiError::io(path, e))?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    String::from_utf8(bytes).map_err(|e| {
        HachiError::InvalidManifest(format!("file '{}' is not valid UTF-8: {e}", path.display()))
    })
}

/// Read and validate the pin manifest at `path`, refusing a symlink as the manifest or as its
/// directory.
pub fn read_manifest(path: &Path) -> Result<HachiPin> {
    let (dir, name) = open_parent(path)?;
    read_manifest_at(&dir, name)?.ok_or_else(|| {
        HachiError::io(
            path,
            io::Error::new(io::ErrorKind::NotFound, "no pin manifest there"),
        )
    })
}

/// The directory holding `path` (opened without following a symlink as its last component) and
/// the file name `path` ends in.
fn open_parent(path: &Path) -> Result<(Dir, &str)> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return Err(HachiError::InvalidManifest(format!(
            "'{}' does not name a file",
            path.display()
        )));
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    Ok((Dir::open(parent)?, name))
}

/// The validated pin manifest `name` of the opened directory `dir`; `Ok(None)` only when nothing
/// is there.
///
/// A symlink, directory, FIFO or other non-regular entry is an error rather than "absent", so a
/// malformed pin never falls back silently to a legacy vendored stack.
pub fn read_manifest_at(dir: &Dir, name: &str) -> Result<Option<HachiPin>> {
    Ok(read_manifest_document_at(dir, name)?.map(|manifest| manifest.pin))
}

/// A pin manifest as read: its validated pin and the whole TOML document it came from.
///
/// A rewrite through [`write_manifest_preserving_in`] sets only the pin's own keys, so every
/// other key and table a repository keeps in `hachi.toml` (`[hachi].owner`, `[automation]`, a
/// top-level scalar) survives an upgrade.
pub struct ManifestDocument {
    pub pin: HachiPin,
    pub document: toml::Table,
}

/// [`read_manifest_at`] with the parsed TOML document the pin was taken from.
pub fn read_manifest_document_at(dir: &Dir, name: &str) -> Result<Option<ManifestDocument>> {
    Ok(
        read_spec_at(dir, name)?.map(|(pin, document)| ManifestDocument {
            pin: pin.into(),
            document,
        }),
    )
}

pub(crate) fn read_spec_at(dir: &Dir, name: &str) -> Result<Option<(PinSpec, toml::Table)>> {
    let path = dir.path().join(name);
    let not_regular = || {
        HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))
    };
    match dir.kind(name)? {
        None => return Ok(None),
        Some(EntryKind::File) => {}
        Some(EntryKind::Symlink) => {
            return Err(HachiError::PathEscape(format!(
                "refusing to read symlinked manifest '{}'",
                path.display()
            )));
        }
        Some(_) => return Err(not_regular()),
    }
    let (file, len) = dir.open_file(name)?.ok_or_else(not_regular)?;
    let text = read_text_capped(file, len, &path, MAX_MANIFEST_BYTES)?;
    let document: toml::Table = toml::from_str(&text)
        .map_err(|err| manifest_parse_error(&path, &text, Some(&err), "TOML syntax error"))?;
    let pin = parse_pin_table(&document).map_err(|problem| {
        // Values no longer carry source spans. Ask the typed parser for the
        // location only on failure, without echoing any of the source text.
        let err = toml::from_str::<HachiManifest>(&text).err();
        manifest_parse_error(&path, &text, err.as_ref(), &problem)
    })?;
    Ok(Some((pin.validated()?, document)))
}

/// The manifest shape every parse diagnostic restates.
const MANIFEST_SHAPE: &str =
    "a [hachi] table with string keys `repo` and `version` and an optional string `sha256`";

/// Where in `text` the TOML parse error `err` is, as ` at line L, column C` (empty when the
/// parser names no position).
///
/// Diagnostics about a configuration file use this instead of the parser's own message: TOML
/// and serde messages quote the offending value or source line, which can hold a credential (a
/// token-bearing URL, also one placed under the wrong key) that must not reach CLI or MCP output.
pub fn toml_error_position(text: &str, err: &toml::de::Error) -> String {
    err.span().map_or(String::new(), |span| {
        let upto = &text.as_bytes()[..span.start.min(text.len())];
        let line = upto.iter().filter(|&&b| b == b'\n').count() + 1;
        let line_start = upto
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |nl| nl + 1);
        // Columns count characters, not UTF-8 bytes, as an editor shows them.
        let column = String::from_utf8_lossy(&upto[line_start..]).chars().count() + 1;
        format!(" at line {line}, column {column}")
    })
}

/// A `hachi.toml` parse diagnostic naming the file, the position and the expected shape; the
/// parser's own message is never used (see [`toml_error_position`]).
fn manifest_parse_error(
    path: &Path,
    text: &str,
    err: Option<&toml::de::Error>,
    problem: &str,
) -> HachiError {
    let position = err
        .map(|err| toml_error_position(text, err))
        .unwrap_or_default();
    HachiError::InvalidManifest(format!(
        "failed to parse {}{position}: {problem}; expected {MANIFEST_SHAPE}",
        path.display()
    ))
}

/// Check the TOML types before converting the table. The value deserializer can
/// turn a TOML date or time into a string.
fn parse_pin_table(document: &toml::Table) -> std::result::Result<HachiPin, String> {
    let Some(hachi) = document.get("hachi") else {
        return Err("no [hachi] table".to_string());
    };
    let Some(pin) = hachi.as_table() else {
        return Err(format!(
            "`hachi` is a TOML {}, not a table",
            hachi.type_str()
        ));
    };
    for (key, required) in [("repo", true), ("version", true), ("sha256", false)] {
        match pin.get(key) {
            None if required => return Err(format!("[hachi] has no `{key}`")),
            None | Some(toml::Value::String(_)) => {}
            Some(value) => {
                return Err(format!(
                    "[hachi] `{key}` is a TOML {}, not a string",
                    value.type_str()
                ));
            }
        }
    }
    hachi
        .clone()
        .try_into()
        .map_err(|_| "the [hachi] table does not match the expected shape".to_string())
}

/// Render and atomically write the pin manifest at `path` in strict TOML 1.0, creating its
/// directory when missing; neither that directory nor the manifest may be a symlink (see
/// [`write_manifest_in`]). The pin is validated before anything is created or written.
pub fn write_manifest(path: &Path, pin: &HachiPin) -> Result<()> {
    let text = render_manifest(pin)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = fs::symlink_metadata(parent)
    {
        if err.kind() != io::ErrorKind::NotFound {
            return Err(HachiError::io(parent, err));
        }
        fs::create_dir_all(parent).map_err(|e| HachiError::io(parent, e))?;
    }
    let (dir, name) = open_parent(path)?;
    write_manifest_text(&dir, name, &text, Publication::Normal)
}

/// Render and atomically write the pin manifest `name` of the opened directory `dir` (see
/// [`publish_in`]), refusing a symlink or directory in its place.
pub fn write_manifest_in(
    dir: &Dir,
    name: &str,
    pin: &HachiPin,
    publication: Publication<'_>,
) -> Result<()> {
    let text = render_manifest(pin)?;
    write_manifest_text(dir, name, &text, publication)
}

/// Render and write the pin manifest `name` of the opened directory `dir` as a new file only
/// (see [`create_new_in`]): anything at `name`, even an entry created after the caller looked
/// for one, is refused with [`HachiError::AlreadyExists`] and left exactly as it is.
pub fn create_manifest_in(dir: &Dir, name: &str, pin: &HachiPin) -> Result<()> {
    let text = render_manifest(pin)?;
    create_new_in(dir, name, &mut text.as_bytes())
}

/// Render and atomically write the pin manifest `name` of the opened directory `dir` with `pin`'s
/// keys set and every other key and table of `document` kept (see [`ManifestDocument`]).
pub fn write_manifest_preserving_in(
    dir: &Dir,
    name: &str,
    pin: &HachiPin,
    document: &toml::Table,
) -> Result<()> {
    let text = render_manifest_preserving(pin, document)?;
    write_manifest_text(dir, name, &text, Publication::Normal)
}

/// Refuse a rendered manifest this code could not read back: reading one is capped at
/// [`MAX_MANIFEST_BYTES`], so writing a longer one would publish a pin every later command
/// rejects. Checked on the rendered text, before anything is written, because a rewrite can
/// be longer than the manifest it replaces (the header above its first key, a digest line, or
/// the serializer's spelling of a kept table).
fn ensure_manifest_fits(text: &str) -> Result<()> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(HachiError::InvalidManifest(format!(
            "the rendered manifest is {} bytes, over the {MAX_MANIFEST_BYTES} byte limit a manifest must be read back under; nothing was written: shorten the manifest's own keys and tables and retry",
            text.len()
        )));
    }
    Ok(())
}

fn write_manifest_text(
    dir: &Dir,
    name: &str,
    text: &str,
    publication: Publication<'_>,
) -> Result<()> {
    ensure_manifest_fits(text)?;
    let path = dir.path().join(name);
    match dir.kind(name)? {
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to overwrite symlinked manifest '{}'",
            path.display()
        ))),
        Some(EntryKind::Dir) => Err(HachiError::InvalidManifest(format!(
            "manifest path '{}' is a directory",
            path.display()
        ))),
        _ => publish_in(dir, name, &mut text.as_bytes(), true, publication).map(|_| ()),
    }
}

/// The header every written `hachi.toml` carries above its first key.
const MANIFEST_HEADER: &str = "# Stack pin manifest for this repository (S-67).\n\
# Override locally with HACHI_LOCAL_PATH=/path/to/hachi without editing this file.\n\n";

/// The validated `pin` as `hachi.toml` text.
fn render_manifest(pin: &HachiPin) -> Result<String> {
    let (repo, version, sha_opt) = pin.validated()?.into_parts();

    let mut out = String::from(MANIFEST_HEADER);
    out.push_str("[hachi]\n");
    out.push_str(&format!("repo = {}\n", toml_quote(&repo)));
    out.push_str(&format!("version = {}\n", toml_quote(&version)));
    if let Some(sha) = sha_opt {
        out.push_str(&format!("sha256 = {}\n", toml_quote(&sha)));
    }
    ensure_manifest_fits(&out)?;
    Ok(out)
}

/// The validated `pin` as `hachi.toml` text, with every key and table `document` holds besides
/// the pin's own `[hachi]` keys (`repo`, `version`, `sha256`) kept.
///
/// The document is re-serialized, so its comments and key order are not carried over; its data
/// is. `sha256` is removed from `[hachi]` when `pin` has none, so a digest never survives an
/// upgrade that unset it.
fn render_manifest_preserving(pin: &HachiPin, document: &toml::Table) -> Result<String> {
    let (repo, version, sha_opt) = pin.validated()?.into_parts();

    let mut document = document.clone();
    let Some(hachi) = document
        .get_mut("hachi")
        .and_then(|value| value.as_table_mut())
    else {
        return Err(HachiError::InvalidManifest(
            "[hachi] is not a TOML table".to_string(),
        ));
    };
    hachi.insert("repo".to_string(), toml::Value::String(repo));
    hachi.insert("version".to_string(), toml::Value::String(version));
    match sha_opt {
        Some(sha) => {
            hachi.insert("sha256".to_string(), toml::Value::String(sha));
        }
        None => {
            hachi.remove("sha256");
        }
    }
    let body = toml::to_string(&document).map_err(|_| {
        HachiError::InvalidManifest("the manifest could not be rendered as TOML".to_string())
    })?;
    let rendered = format!("{MANIFEST_HEADER}{body}");
    ensure_manifest_fits(&rendered)?;
    Ok(rendered)
}

/// Relative names passed to a journaled publication before the final rename.
pub fn is_staging_path(parts: &[String]) -> bool {
    match parts {
        [tmp] => tmp.starts_with(".hachi-tmp-") && is_init_artifact(tmp),
        [dir, file] => {
            file == STAGED_NAME && dir.starts_with(".hachi-stage-") && is_init_artifact(dir)
        }
        _ => false,
    }
}

/// Temporary entries that can be left in a template tree by an interrupted write.
/// A matching name excludes an entry from queries, but never authorizes its removal.
pub fn is_init_artifact(name: &str) -> bool {
    let mut parts = name.rsplitn(4, '-');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    }) && parts.next().is_some_and(|prefix| {
        // Include volumes that compare uppercase names (e.g. dotless i) and
        // volumes that apply full case folding (e.g. the st ligature).
        matches!(
            case_fold(&prefix.to_uppercase()).as_str(),
            ".hachi-tmp" | ".hachi-stage" | ".hachi-retired" | ".hachi-rollback"
        )
    })
}

fn toml_quote(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

/// The stack checkout `HACHI_LOCAL_PATH` names, when it is set and not blank.
///
/// It is read as the operating system gives it, so a path that is not UTF-8 (a Unix file name
/// can be any bytes) is used as given rather than ignored, which would silently resolve another
/// stack. Whitespace around a UTF-8 value is trimmed.
pub fn local_path_override() -> Option<PathBuf> {
    let raw = env::var_os(ENV_LOCAL_PATH)?;
    let value = match raw.to_str() {
        Some(text) => OsString::from(text.trim()),
        None => raw,
    };
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// The `Stack version X.Y.Z` of the `STACK.md` in the opened stack root `stack`, if it has a
/// readable one.
pub fn stack_version_in_dir(stack: &Dir) -> Option<String> {
    let (file, len) = stack.open_file("STACK.md").ok()??;
    let text = read_text_capped(
        file,
        len,
        &stack.path().join("STACK.md"),
        MAX_MANIFEST_BYTES,
    )
    .ok()?;
    stack_version_in_md(&text)
}

#[cfg(test)]
mod tests {
    use shared_platform_infrastructure::publication::temp_name;
    use shared_stack_domain::pin::normalize_sha256;

    use super::*;

    #[test]
    fn artifact_names_match_unicode_case_aliases_but_require_numeric_suffixes() {
        assert!(is_init_artifact(".hachi-ſtage-123-2-456"));
        assert!(is_init_artifact(".hachi-ﬆage-123-2-456"));
        assert!(is_init_artifact(".hachı-tmp-123-2-456"));
        assert!(is_init_artifact(".hachi-rollbacK-123-2-456"));
        assert!(!is_init_artifact(".hachi-ſtage-123-notes-456"));
    }

    fn scratch(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(temp_name(label));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_non_directory_cannot_hide_the_selected_configuration() {
        let dir = scratch("config-entry");
        let child = dir.join("nested");
        fs::create_dir(&child).unwrap();
        let repo = Dir::open(&dir).unwrap();
        assert!(open_config_dir(&repo).unwrap().is_none());
        fs::create_dir(dir.join(LEGACY_CONFIG_DIR_NAME)).unwrap();
        assert_eq!(
            open_config_dir(&repo).unwrap().unwrap().0,
            LEGACY_CONFIG_DIR_NAME
        );
        fs::write(dir.join(CONFIG_DIR_NAME), "invalid").unwrap();
        assert!(open_config_dir(&repo).is_err());
        assert!(discover_repo_root(&child).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pin_must_be_a_table_even_when_the_array_has_all_its_fields() {
        let dir = scratch("array-pin");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        for digest in [String::new(), format!(", \"{}\"", "ab".repeat(32))] {
            let text =
                format!("hachi = [\"https://example.invalid/stack.git\", \"v0.10.0\"{digest}]\n");
            assert!(toml::from_str::<HachiManifest>(&text).is_err());
            fs::write(&manifest, &text).expect("write manifest");
            let err = read_manifest(&manifest).expect_err("array instead of a table");
            let message = err.to_string();
            assert!(message.contains("`hachi` is a TOML array"), "{message}");
            assert!(message.contains("at line 1, column "), "{message}");
            assert!(!message.contains("example.invalid"), "{message}");
        }
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_wrong_pin_field_type_points_to_its_value() {
        let dir = scratch("pin-type");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        let text = "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = 7\n";
        fs::write(&manifest, text).expect("write manifest");
        let err = read_manifest(&manifest).expect_err("integer version");
        assert!(err.to_string().contains("at line 3, column 11"), "{err}");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn pin_fields_reject_toml_dates_and_times() {
        let dir = scratch("pin-datetime");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        let quoted = "[hachi]\nrepo = '12:34:56'\nversion = '2026-12-12'\ncreated = 2026-12-12\n";
        fs::write(&manifest, quoted).expect("write manifest");
        let pin = read_manifest(&manifest).expect("quoted strings and an unrelated date");
        assert_eq!(pin.repo, "12:34:56");
        assert_eq!(pin.version, "2026-12-12");

        for (key, text) in [
            ("version", quoted.replace("'2026-12-12'", "2026-12-12")),
            ("repo", quoted.replace("'12:34:56'", "12:34:56")),
            ("sha256", format!("{quoted}sha256 = 2026-12-12T12:34:56Z\n")),
        ] {
            fs::write(&manifest, text).expect("write manifest");
            let err = read_manifest(&manifest).expect_err("unquoted date or time");
            let message = err.to_string();
            assert!(
                message.contains(&format!("`{key}` is a TOML datetime")),
                "{message}"
            );
            assert!(!message.contains("12:34:56"), "{message}");
        }
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_supplied_digest_is_validated_even_when_blank() {
        for blank in ["", "   "] {
            let err = normalize_sha256(blank).expect_err("blank digest");
            assert!(err.to_string().contains("blank"), "{err}");
        }
        let dir = scratch("blank-sha");
        let manifest = dir.join("hachi.toml");
        for value in ["\"\"", "\"  \""] {
            fs::write(
                &manifest,
                format!(
                    "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = \"v0.10.0\"\nsha256 = {value}\n"
                ),
            )
            .expect("write manifest");
            let err = read_manifest(&manifest).expect_err("blank sha256 in the pin");
            assert!(err.to_string().contains("blank"), "{err}");
        }
        let pin = HachiPin {
            repo: "https://example.invalid/stack.git".to_string(),
            version: "v0.10.0".to_string(),
            sha256: Some(String::new()),
        };
        assert!(write_manifest(&manifest, &pin).is_err());
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_rewrite_keeps_every_manifest_key_and_table_the_pin_does_not_own() {
        let dir = scratch("preserve-extra-data");
        let manifest = dir.join("hachi.toml");
        fs::write(
            &manifest,
            r##"title = "platform settings"

[hachi]
repo = "https://example.invalid/stack.git"
version = "v0.9.0"
owner = "platform-team"

[automation]
enabled = true
schedule = ["nightly", "release"]

[automation.notify]
channel = "#releases"
"##,
        )
        .expect("write manifest");
        let held = Dir::open(&dir).expect("open");
        let loaded = read_manifest_document_at(&held, "hachi.toml")
            .expect("read document")
            .expect("a manifest");
        assert_eq!(loaded.pin.version, "v0.9.0");
        let pin = HachiPin {
            repo: loaded.pin.repo.clone(),
            version: "v0.10.0".to_string(),
            sha256: Some("ab".repeat(32)),
        };
        write_manifest_preserving_in(&held, "hachi.toml", &pin, &loaded.document).expect("rewrite");

        let text = fs::read_to_string(&manifest).expect("read");
        for kept in [
            "title = \"platform settings\"",
            "owner = \"platform-team\"",
            "[automation]",
            "enabled = true",
            "\"nightly\"",
            "\"release\"",
            "[automation.notify]",
            "channel = \"#releases\"",
            "version = \"v0.10.0\"",
        ] {
            assert!(text.contains(kept), "missing {kept:?} in:\n{text}");
        }
        let again = read_manifest_document_at(&held, "hachi.toml")
            .expect("read rewritten manifest")
            .expect("a manifest");
        assert_eq!(again.pin, pin);
        assert_eq!(
            again
                .document
                .get("automation")
                .and_then(|value| value.get("enabled"))
                .and_then(toml::Value::as_bool),
            Some(true)
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_rewrite_that_would_outgrow_the_read_limit_writes_nothing() {
        let dir = scratch("oversized-rewrite");
        let manifest = dir.join("hachi.toml");
        let limit = usize::try_from(MAX_MANIFEST_BYTES).expect("limit fits");
        // A manifest just under the limit it is read under, with no header and no digest: the
        // rewrite adds both, so the rendered text is over the limit and would be unreadable
        // by every later command.
        let prefix = "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = \"v0.9.0\"\n\n[extra]\nnote = \"";
        let suffix = "\"\n";
        let note_len = limit - prefix.len() - suffix.len() - 8;
        let original = format!("{prefix}{}{suffix}", "a".repeat(note_len));
        assert_eq!(original.len(), limit - 8);
        fs::write(&manifest, &original).expect("write manifest");
        let held = Dir::open(&dir).expect("open");
        let loaded = read_manifest_document_at(&held, "hachi.toml")
            .expect("read document")
            .expect("a manifest");
        let pin = HachiPin {
            repo: loaded.pin.repo.clone(),
            version: "v0.10.0".to_string(),
            sha256: Some("ab".repeat(32)),
        };
        let err = write_manifest_preserving_in(&held, "hachi.toml", &pin, &loaded.document)
            .expect_err("the rendered manifest is over the read limit");
        assert!(err.to_string().contains("2097152"), "{err}");
        assert!(err.to_string().contains("nothing was written"), "{err}");
        // The existing manifest is byte for byte as it was, and still readable.
        assert_eq!(fs::read_to_string(&manifest).expect("read"), original);
        let again = read_manifest_document_at(&held, "hachi.toml")
            .expect("read back")
            .expect("a manifest");
        assert_eq!(again.pin.version, "v0.9.0");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn manifest_columns_count_characters() {
        let dir = scratch("columns");
        let manifest = dir.join("hachi.toml");
        // Multi-byte characters precede the syntax error on its line.
        let text = "[hachi]\nrepo = \"https://example.invalid/démo/ünï\" version = 1x\n";
        fs::write(&manifest, text).expect("write");
        let span = toml::from_str::<HachiManifest>(text)
            .expect_err("malformed")
            .span()
            .expect("span");
        let line_start = text[..span.start].rfind('\n').map_or(0, |nl| nl + 1);
        let chars = text[line_start..span.start].chars().count() + 1;
        let bytes = span.start - line_start + 1;
        assert_ne!(
            chars, bytes,
            "the fixture must put multi-byte characters first"
        );
        let message = read_manifest(&manifest).expect_err("malformed").to_string();
        assert!(
            message.contains(&format!("line 2, column {chars}")),
            "{message}"
        );
        assert!(
            !message.contains("démo"),
            "values are never echoed: {message}"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn confined_repository_paths_reject_colon_components() {
        let root = scratch("colon-components");
        for bad in ["C:evil", "hachi.toml:stream", "C:", "a:b"] {
            let err = confine_repo_subpath(&root, &[bad]).expect_err(bad);
            assert!(matches!(err, HachiError::PathEscape(_)), "{bad}: {err}");
            assert!(err.to_string().contains("':'"), "{bad}: {err}");
        }
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
