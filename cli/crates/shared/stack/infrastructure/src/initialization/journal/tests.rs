//! Recovery, publication and concurrent-writer controls for the real filesystem adapter.
use super::super::refuse_incomplete_init;
use super::*;
use super::{
    marker::parse_init_marker,
    templates::{ExactLength, StagedTemplate, publish_template},
};
use shared_serialization_infrastructure::serde_json;
use shared_stack_domain::pin::{CONFIG_DIR_NAME, DEFAULT_STACK_REPO};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::PathBuf,
};

mod identity;
mod interruptions;
mod publication;
mod recovery;
mod rollback;

fn journal_scratch(label: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "hachi-init-journal-{label}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("scratch dir");
    base
}

fn identity_of(dir: &Dir, name: &str) -> EntryIdentity {
    dir.file_identity(name)
        .expect("identity")
        .expect("a regular file")
}

fn held_original(dir: &Dir, name: &str) -> HeldFile {
    let capture = temp_name("retired");
    fs::write(dir.path().join(&capture), b"old").expect("held original");
    HeldFile {
        identity: identity_of(dir, &capture),
        captured_rel: vec![capture],
        name: name.into(),
        sha256: sha256_hex(b"old"),
    }
}

fn begin_copy(base: &Path, version: &str, force: bool) -> InitJournal {
    let cfg = base.join(CONFIG_DIR_NAME);
    fs::create_dir_all(cfg.join("config")).expect("mkdir");
    let mut journal = InitJournal::new(Dir::open(base).expect("open repo"));
    let config = Dir::open(&cfg).expect("open config");
    journal
        .record_dir(&[CONFIG_DIR_NAME.into()], &config)
        .expect("record config");
    write_init_marker(&config, version, force, &mut journal).expect("write marker");
    journal
}

fn copy_config(journal: &mut InitJournal, entries: &[StagedTemplate], force: bool) -> Result<()> {
    let mut rel = vec![CONFIG_DIR_NAME.to_string(), "config".to_string()];
    let layer = open_rel_dir(&journal.root, &rel)?.expect("config layer");
    journal.record_dir(&rel, &layer)?;
    copy_staged_template_dir(entries, &layer, &mut rel, force, journal, &mut 0, &mut 0)
}

fn template(name: &str, bytes: &[u8]) -> StagedTemplate {
    StagedTemplate::File {
        name: name.to_string(),
        bytes: bytes.to_vec(),
        sha256: sha256_hex(bytes),
    }
}

fn read_marker(base: &Path) -> InitMarker {
    let path = base.join(CONFIG_DIR_NAME).join(INIT_IN_PROGRESS_FILE_NAME);
    parse_init_marker(&fs::read(&path).expect("read marker"), &path).expect("parse marker")
}

// A terminated process runs neither rollback nor post-publication cleanup.
fn interrupt(mut journal: InitJournal) {
    journal.armed = false;
}

fn publish_recovery_pin(journal: &mut InitJournal) -> Dir {
    let config = revalidate_after_copy(&journal.root, journal).expect("revalidate");
    let pin = HachiPin {
        repo: DEFAULT_STACK_REPO.to_string(),
        version: "v2.0.0".into(),
        sha256: None,
    };
    publish_init_manifest(&config, &pin, true, journal.marker.as_mut()).expect("publish");
    config
}

fn finish_recovery(mut journal: InitJournal) {
    let config = publish_recovery_pin(&mut journal);
    let problems = journal.commit();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!config.path().join(INIT_IN_PROGRESS_FILE_NAME).exists());
}

fn replace_pair(base: &Path) -> (InitJournal, Dir) {
    let mut journal = begin_copy(base, "v2.0.0", true);
    let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
    fs::write(layer.path().join("a.toml"), b"original a").expect("first original");
    fs::write(layer.path().join("b.toml"), b"original b").expect("second original");
    copy_config(
        &mut journal,
        &[template("a.toml", b"new a"), template("b.toml", b"new b")],
        true,
    )
    .expect("replace both");
    (journal, layer)
}

fn assert_recovery_refused(base: &Path) {
    let config = Dir::open(&base.join(CONFIG_DIR_NAME)).expect("config");
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    let marker = fs::read(&path).expect("marker");
    let mut retry = InitJournal::new(Dir::open(base).expect("repo"));
    let err = write_init_marker(&config, "v3", true, &mut retry).expect_err("unsafe retry");
    assert!(err.to_string().contains("refusing recovery"), "{err}");
    assert!(retry.roll_back().is_empty());
    assert_eq!(fs::read(path).expect("unchanged marker"), marker);
}
