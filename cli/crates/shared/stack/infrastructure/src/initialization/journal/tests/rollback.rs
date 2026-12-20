use super::*;

#[test]
fn rolling_back_a_failed_init_removes_creates_and_restores_replaced_files() {
    let base = journal_scratch("basic");
    let dst = Dir::open(&base).expect("open");
    let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));

    // A file this run created.
    fs::write(base.join("created.toml"), b"new").expect("write created");
    journal.record(
        &["created.toml".to_string()],
        identity_of(&dst, "created.toml"),
        sha256_hex(b"new"),
        None,
    );
    // A file this run replaced, with its original inode kept.
    fs::write(base.join("replaced.toml"), b"new").expect("replace");
    journal.record(
        &["replaced.toml".to_string()],
        identity_of(&dst, "replaced.toml"),
        sha256_hex(b"new"),
        Some(held_original(&dst, "replaced.toml")),
    );
    // A file another writer changed after this run wrote it: left as it is.
    fs::write(base.join("changed.toml"), b"new").expect("write changed");
    journal.record(
        &["changed.toml".to_string()],
        identity_of(&dst, "changed.toml"),
        sha256_hex(b"new"),
        None,
    );
    fs::write(base.join("changed.toml"), b"theirs").expect("another writer");
    // A file that is gone already needs no undo.
    fs::write(base.join("gone.toml"), b"new").expect("write gone");
    journal.record(
        &["gone.toml".to_string()],
        identity_of(&dst, "gone.toml"),
        sha256_hex(b"new"),
        None,
    );
    fs::remove_file(base.join("gone.toml")).expect("remove gone");

    let problems = journal.roll_back();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("changed.toml"), "{problems:?}");
    assert!(!base.join("created.toml").exists());
    assert_eq!(fs::read(base.join("replaced.toml")).expect("read"), b"old");
    assert_eq!(
        fs::read(base.join("changed.toml")).expect("read"),
        b"theirs"
    );
    assert!(!base.join("gone.toml").exists());
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn rollback_never_deletes_a_concurrently_replaced_file() {
    let base = journal_scratch("replaced-concurrently");
    let dst = Dir::open(&base).expect("open");
    let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));

    // Replaced atomically with the very same bytes but a new identity, as a writer racing
    // the check-then-remove gap would: a content check alone would delete it.
    fs::write(base.join("same.toml"), b"new").expect("write same");
    let written_identity = identity_of(&dst, "same.toml");
    journal.record(
        &["same.toml".to_string()],
        written_identity,
        sha256_hex(b"new"),
        None,
    );
    fs::write(base.join("staging.toml"), b"new").expect("write staging");
    let replacement_identity = identity_of(&dst, "staging.toml");
    assert_ne!(replacement_identity, written_identity);
    fs::rename(base.join("staging.toml"), base.join("same.toml")).expect("replace same");

    // Replaced atomically with different bytes.
    fs::write(base.join("different.toml"), b"new").expect("write different");
    journal.record(
        &["different.toml".to_string()],
        identity_of(&dst, "different.toml"),
        sha256_hex(b"new"),
        Some(held_original(&dst, "different.toml")),
    );
    fs::write(base.join("staging2.toml"), b"theirs").expect("write staging2");
    let different_replacement = identity_of(&dst, "staging2.toml");
    fs::rename(base.join("staging2.toml"), base.join("different.toml")).expect("replace different");

    let problems = journal.roll_back();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems.iter().any(|problem| problem.contains("same.toml")),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains("different.toml")),
        "{problems:?}"
    );
    assert_eq!(fs::read(base.join("same.toml")).expect("read"), b"new");
    assert_eq!(
        identity_of(&dst, "same.toml"),
        replacement_identity,
        "the other writer's replacement was deleted or swapped"
    );
    assert_eq!(
        fs::read(base.join("different.toml")).expect("read"),
        b"theirs"
    );
    assert_eq!(identity_of(&dst, "different.toml"), different_replacement);
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn dropping_an_armed_journal_rolls_its_writes_back() {
    let base = journal_scratch("drop");
    let dst = Dir::open(&base).expect("open");
    fs::write(base.join("created.toml"), b"new").expect("write");
    let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));
    journal.record(
        &["created.toml".to_string()],
        identity_of(&dst, "created.toml"),
        sha256_hex(b"new"),
        None,
    );
    drop(journal);
    assert!(!base.join("created.toml").exists());
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn rollback_removes_created_directories_across_many_directories() {
    let base = journal_scratch("many-dirs");
    let dst = Dir::open(&base).expect("open");
    let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));
    // Eighty directories, each opened only while its file is recorded: the journal keeps
    // components and identities, never a descriptor per directory.
    for index in 0..80 {
        let name = format!("slot-{index:02}");
        let sub = dst.create_dir(&name, false).expect("create slot");
        journal
            .record_created_dir(std::slice::from_ref(&name), &sub)
            .expect("record slot");
        fs::write(base.join(&name).join("file.txt"), b"new").expect("write file");
        let identity = identity_of(&sub, "file.txt");
        journal.record(
            &[name, "file.txt".to_string()],
            identity,
            sha256_hex(b"new"),
            None,
        );
    }
    // A nested created directory is removed before its parent.
    let parent = dst
        .open_dir("slot-00")
        .expect("open slot")
        .expect("slot exists");
    let nested = parent.create_dir("nested", false).expect("create nested");
    journal
        .record_created_dir(&["slot-00".to_string(), "nested".to_string()], &nested)
        .expect("record nested");
    drop(nested);
    drop(parent);
    assert!(base.join("slot-79/file.txt").is_file());

    let problems = journal.roll_back();
    assert!(problems.is_empty(), "{problems:?}");
    for index in 0..80 {
        assert!(
            !base.join(format!("slot-{index:02}")).exists(),
            "slot-{index:02} was left behind"
        );
    }
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn revalidation_refuses_a_template_layer_replaced_after_copying() {
    let base = journal_scratch("revalidate-layer");
    let cfg = base.join(CONFIG_DIR_NAME);
    fs::create_dir_all(cfg.join("config")).expect("mkdir config layer");
    fs::create_dir_all(cfg.join("product")).expect("mkdir product layer");
    fs::write(cfg.join("config/project.toml"), b"[project]\n").expect("write project");
    fs::write(cfg.join("product/product.toml"), b"[targets]\n").expect("write product");
    let repo = Dir::open(&base).expect("open repo");
    let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
    let config = repo
        .open_dir(CONFIG_DIR_NAME)
        .expect("open config")
        .expect("config exists");
    journal
        .record_dir(&[CONFIG_DIR_NAME.to_string()], &config)
        .expect("record config");
    for layer in ["config", "product"] {
        let dst = config
            .open_dir(layer)
            .expect("open layer")
            .expect("layer exists");
        journal
            .record_dir(&[CONFIG_DIR_NAME.to_string(), layer.to_string()], &dst)
            .expect("record layer");
        let file = if layer == "config" {
            "project.toml"
        } else {
            "product.toml"
        };
        let bytes: &'static [u8] = if layer == "config" {
            b"[project]\n"
        } else {
            b"[targets]\n"
        };
        journal.record(
            &[
                CONFIG_DIR_NAME.to_string(),
                layer.to_string(),
                file.to_string(),
            ],
            identity_of(&dst, file),
            sha256_hex(bytes),
            None,
        );
    }
    revalidate_after_copy(&repo, &journal).expect("still as copied");

    // The whole `config/` layer, `project.toml` included, is swapped while the product
    // layer would be copying.
    fs::rename(cfg.join("config"), cfg.join("config-moved")).expect("move layer away");
    fs::create_dir(cfg.join("config")).expect("replacement layer");
    let err = revalidate_after_copy(&repo, &journal).expect_err("replaced layer");
    assert!(err.to_string().contains("was replaced"), "{err}");
    assert!(
        !cfg.join(MANIFEST_FILE_NAME).exists(),
        "no pin may be published against the replacement"
    );
    journal.commit();
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn an_incomplete_init_marker_refuses_a_plain_retry_only() {
    let base = journal_scratch("incomplete-marker");
    let cfg = base.join(CONFIG_DIR_NAME);
    fs::create_dir_all(cfg.join("config")).expect("mkdir");
    fs::write(cfg.join("config/project.toml"), b"partial").expect("partial template");
    fs::write(cfg.join(INIT_IN_PROGRESS_FILE_NAME), b"version = \"v1\"\n").expect("write marker");
    let repo = Dir::open(&base).expect("open repo");
    let err = refuse_incomplete_init(&repo, false).expect_err("plain retry refused");
    assert!(err.to_string().contains("did not finish"), "{err}");
    assert!(err.to_string().contains("--force"), "{err}");
    refuse_incomplete_init(&repo, true).expect("forced recovery proceeds");
    fs::remove_file(cfg.join(INIT_IN_PROGRESS_FILE_NAME)).expect("remove marker");
    refuse_incomplete_init(&repo, false).expect("no marker, no refusal");
    fs::remove_dir_all(&base).expect("cleanup");
}
