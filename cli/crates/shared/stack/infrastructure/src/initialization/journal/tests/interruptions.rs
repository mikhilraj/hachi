use super::*;

#[test]
fn cleanup_keeps_every_backup_if_the_commit_cannot_be_recorded() {
    let base = journal_scratch("blocked-cleanup");
    let (mut first, layer) = replace_pair(&base);
    let config = publish_recovery_pin(&mut first);
    let marker = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    fs::write(&marker, b"changed").expect("obstruct marker update");
    assert!(!first.commit().is_empty());
    assert_eq!(fs::read(marker).expect("changed marker"), b"changed");
    for file in &first.files {
        let original = file.original.as_ref().expect("original");
        assert_eq!(identity_of(&layer, original.capture()), original.identity);
        assert_eq!(identity_of(&layer, &original.name), file.identity);
    }
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_keeps_committed_replacements_after_partial_cleanup_and_pin_resave() {
    let base = journal_scratch("resaved-pin");
    let (mut first, layer) = replace_pair(&base);
    let config = publish_recovery_pin(&mut first);
    let pin = config.path().join(MANIFEST_FILE_NAME);
    let published = identity_of(&config, MANIFEST_FILE_NAME);
    let a = first.files[0].identity;
    let b = first.files[1].identity;
    let backup = |i: usize| {
        layer
            .path()
            .join(first.files[i].original.as_ref().expect("backup").capture())
    };
    let (removed, remaining) = (backup(0), backup(1));
    // Stop cleanup at the second unlink, then return its original inode.
    let saved = base.join("saved");
    fs::rename(&remaining, &saved).expect("move backup");
    fs::copy(&saved, &remaining).expect("block second unlink");
    assert!(!first.commit().is_empty());
    assert!(!removed.exists());
    assert!(read_marker(&base).committed);
    fs::rename(saved, &remaining).expect("return backup");

    let edited = config.path().join("edited");
    fs::copy(&pin, &edited).expect("copy pin");
    fs::rename(edited, &pin).expect("atomic save");
    assert_ne!(identity_of(&config, MANIFEST_FILE_NAME), published);
    let mut retry = begin_copy(&base, "v3", true);
    assert_eq!(identity_of(&layer, "a.toml"), a);
    assert_eq!(identity_of(&layer, "b.toml"), b);
    copy_config(
        &mut retry,
        &[template("a.toml", b"next"), template("b.toml", b"next")],
        true,
    )
    .expect("copy next templates");
    remove_retired_owned_files(&mut retry).expect("finish cleanup");
    finish_recovery(retry);
    assert_eq!(layer.entry_names().expect("layer").len(), 2);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn retry_keeps_a_concurrent_save_and_the_unrestored_backup() {
    let base = journal_scratch("restore-conflict");
    let mut failed = begin_copy(&base, "v1", true);
    let config = Dir::open(&base.join(CONFIG_DIR_NAME)).expect("config");
    let layer = config.open_dir("config").expect("open").expect("layer");
    let path = layer.path().join("local.toml");
    fs::write(&path, b"consumer").expect("original");
    let before = identity_of(&layer, "local.toml");
    copy_config(&mut failed, &[template("local.toml", b"new")], true).expect("replace");
    let file = failed.files.pop().expect("replacement");
    failed
        .capture_file(&layer, &file.rel, file.identity, &file.sha256)
        .expect("capture");
    let backup = file.original.expect("backup");
    interrupt(failed);

    fs::write(&path, b"new").expect("concurrent save with same bytes");
    let saved = identity_of(&layer, "local.toml");
    let mut blocked = InitJournal::new(Dir::open(&base).expect("repo"));
    write_init_marker(&config, "v2", true, &mut blocked).expect_err("concurrent save");
    assert!(blocked.roll_back().is_empty());
    assert_eq!(identity_of(&layer, "local.toml"), saved);
    assert_eq!(identity_of(&layer, backup.capture()), before);
    assert!(config.path().join(INIT_IN_PROGRESS_FILE_NAME).exists());

    fs::remove_file(&path).expect("clear conflict");
    let mut retry = begin_copy(&base, "v2", true);
    assert_eq!(identity_of(&layer, "local.toml"), before);
    remove_retired_owned_files(&mut retry).expect("retire");
    finish_recovery(retry);
    assert_eq!(layer.entry_names().expect("layer"), ["local.toml"]);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn interrupted_cleanup_does_not_undo_a_committed_replacement() {
    let base = journal_scratch("committed-replacement");
    let mut first = begin_copy(&base, "v2.0.0", true);
    let layer = base.join(CONFIG_DIR_NAME).join("config");
    let path = layer.join("local.toml");
    fs::write(&path, b"consumer").expect("original");
    copy_config(&mut first, &[template("local.toml", b"new")], true).expect("replace");
    publish_recovery_pin(&mut first);
    interrupt(first);

    let mut retry = begin_copy(&base, "v3", true);
    assert_eq!(fs::read(&path).expect("committed template"), b"new");
    remove_retired_owned_files(&mut retry).expect("retire");
    finish_recovery(retry);
    assert_eq!(fs::read_dir(layer).expect("layer").count(), 0);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn interrupted_rollback_does_not_claim_the_restored_consumer_file() {
    let base = journal_scratch("restored-consumer");
    let mut failed = begin_copy(&base, "v1", true);
    let layer = base.join(CONFIG_DIR_NAME).join("config");
    let path = layer.join("local.toml");
    fs::write(&path, b"consumer").expect("original");
    copy_config(&mut failed, &[template("local.toml", b"new")], true).expect("replace");
    let file = failed.files.pop().expect("replacement");
    let mut problems = Vec::new();
    roll_back_file(
        &mut failed,
        &file.rel,
        &file.sha256,
        file.original.as_ref(),
        file.identity,
        &mut problems,
    );
    assert!(problems.is_empty(), "{problems:?}");
    interrupt(failed);

    let mut retry = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut retry).expect("retire");
    finish_recovery(retry);
    assert_eq!(fs::read(&path).expect("consumer"), b"consumer");
    assert_eq!(fs::read_dir(layer).expect("layer").count(), 1);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn interrupted_template_rollback_leaves_only_recorded_files_for_retry() {
    let base = journal_scratch("interrupted-template-rollback");
    let mut first = begin_copy(&base, "v1", false);
    copy_config(&mut first, &[template("shared.toml", b"old")], false).expect("copy");
    interrupt(first);

    let mut failed = begin_copy(&base, "v2", true);
    let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
    copy_config(
        &mut failed,
        &[
            template("new.toml", b"new"),
            template("shared.toml", b"updated"),
        ],
        true,
    )
    .expect("copy");
    // Stop before either unlink, including after restoring the previous template.
    while let Some(file) = failed.files.pop() {
        let capture = failed
            .capture_file(&layer, &file.rel, file.identity, &file.sha256)
            .expect("capture");
        if let Some(original) = &file.original {
            original.restore(&layer).expect("restore original");
        }
        let mut held = file.rel;
        *held.last_mut().expect("template name") = capture.clone();
        assert!(read_marker(&base).owned.iter().any(|entry| {
            entry.rel == held && entry.identity == file.identity && entry.sha256 == file.sha256
        }));
        assert!(file_matches(&layer, &capture, file.identity, &file.sha256).expect("held"));
    }
    interrupt(failed);
    assert_eq!(
        fs::read(layer.path().join("shared.toml")).expect("restored"),
        b"old"
    );
    assert_eq!(fs::read_dir(layer.path()).expect("layer").count(), 3);

    let mut retry = begin_copy(&base, "v3", true);
    remove_retired_owned_files(&mut retry).expect("retire all three files");
    finish_recovery(retry);
    assert_eq!(fs::read_dir(layer.path()).expect("layer").count(), 0);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn rollback_does_not_capture_a_template_if_its_marker_cannot_be_updated() {
    let base = journal_scratch("blocked-rollback");
    let mut journal = begin_copy(&base, "v1", false);
    copy_config(&mut journal, &[template("project.toml", b"new")], false).expect("copy");
    let cfg = base.join(CONFIG_DIR_NAME);
    let marker = cfg.join(INIT_IN_PROGRESS_FILE_NAME);
    fs::write(&marker, b"edited").expect("change marker");
    assert!(!journal.roll_back().is_empty());
    assert_eq!(fs::read(marker).expect("marker"), b"edited");
    assert_eq!(
        fs::read(cfg.join("config/project.toml")).expect("template"),
        b"new"
    );
    assert_eq!(fs::read_dir(cfg.join("config")).expect("layer").count(), 1);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn interrupted_retirement_cleanup_leaves_only_recorded_files_for_retry() {
    let base = journal_scratch("interrupted-cleanup");
    let layer = base.join(CONFIG_DIR_NAME).join("config");
    let mut first = begin_copy(&base, "v1", false);
    let old = [template("a.toml", b"one"), template("b.toml", b"two")];
    copy_config(&mut first, &old, false).expect("copy");
    interrupt(first);

    let mut second = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut second).expect("retire");
    publish_recovery_pin(&mut second);
    assert_eq!(second.removed.len(), 2);
    second
        .unlink_held(&second.removed[0])
        .expect("first unlink");
    let remaining = rel_path(&second.root, &second.removed[1].captured_rel);
    interrupt(second);

    assert_eq!(fs::read_dir(&layer).expect("layer").count(), 1);
    assert_eq!(fs::read(&remaining).expect("recorded capture"), b"two");
    let mut retry = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut retry).expect("resume cleanup");
    finish_recovery(retry);
    assert_eq!(fs::read_dir(&layer).expect("layer").count(), 0);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn retirement_cleanup_preserves_a_replaced_holding_file_and_the_marker() {
    let base = journal_scratch("replaced-capture");
    let mut first = begin_copy(&base, "v1", false);
    copy_config(&mut first, &[template("old.toml", b"same")], false).expect("copy");
    interrupt(first);
    let mut second = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut second).expect("retire");
    let config = publish_recovery_pin(&mut second);
    let held = rel_path(&second.root, &second.removed[0].captured_rel);
    let replacement = held.with_file_name("replacement");
    fs::write(&replacement, b"same").expect("new inode");
    fs::rename(&replacement, &held).expect("replace");
    assert!(!second.commit().is_empty());
    assert!(config.path().join(INIT_IN_PROGRESS_FILE_NAME).is_file());
    assert_eq!(fs::read(&held).expect("replacement"), b"same");
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn a_second_forced_recovery_retains_unresolved_ownership() {
    for after_capture in [false, true] {
        let base = journal_scratch("repeated-recovery");
        let mut first = begin_copy(&base, "v1.0.0", false);
        let retired = "retired.toml";
        copy_config(&mut first, &[template(retired, b"retired")], false).expect("copy retired");
        interrupt(first);

        let mut second = begin_copy(&base, "v2.0.0", true);
        assert_eq!(read_marker(&base).owned.len(), 2);
        let incoming = [template("project.toml", b"v2")];
        copy_config(&mut second, &incoming, true).expect("copy v2");
        assert_eq!(read_marker(&base).owned.len(), 4);
        if after_capture {
            remove_retired_owned_files(&mut second).expect("capture");
        }
        interrupt(second);

        let mut retry = begin_copy(&base, "v2.0.0", true);
        copy_config(&mut retry, &incoming, true).expect("retry");
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        assert_eq!(fs::read(layer.join("project.toml")).expect("v2"), b"v2");
        assert_eq!(fs::read_dir(layer).expect("layer").count(), 1);
        fs::remove_dir_all(base).expect("cleanup");
    }
}
