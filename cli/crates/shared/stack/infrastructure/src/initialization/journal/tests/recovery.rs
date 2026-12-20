use super::*;

#[test]
fn recovery_removes_only_the_recorded_staging_file() {
    let base = journal_scratch("staging-retry");
    let mut first = begin_copy(&base, "v1", false);
    copy_config(&mut first, &[template("old.toml", b"old")], false).expect("copy");
    let owned = read_marker(&base).owned;
    let dest = rel_path(&first.root, &owned[0].rel);
    let staged = rel_path(&first.root, &owned[1].rel);
    // Recreate the instant between persisting the intent and renaming the
    // staged inode. A similarly named consumer file is outside that intent.
    fs::rename(&dest, &staged).expect("restore pre-rename state");
    let consumer = staged.with_file_name(temp_name("tmp"));
    fs::hard_link(&staged, &consumer).expect("independent consumer link");
    interrupt(first);

    let mut retry = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut retry).expect("retire staging file");
    finish_recovery(retry);
    assert!(!dest.exists());
    assert!(!staged.exists());
    assert_eq!(fs::read(consumer).expect("consumer link"), b"old");
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_preserves_the_consumer_when_a_replacement_never_published() {
    let base = journal_scratch("unpublished-replacement");
    let mut first = begin_copy(&base, "v1", true);
    let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
    let name = "old.toml";
    fs::write(layer.path().join(name), b"consumer").expect("original");
    let original = identity_of(&layer, name);
    let rel = [CONFIG_DIR_NAME.into(), "config".into(), name.into()];
    first.hold_original(&layer, &rel).expect("hold original");
    assert_eq!(
        read_marker(&base).owned[0].restore_as.as_deref(),
        Some(name)
    );
    let stage_name = temp_name("stage");
    let stage = layer.create_dir(&stage_name, true).expect("stage");
    let staged = stage.path().join("replacement");
    fs::write(&staged, b"new").expect("staged");
    first
        .record_intent(
            &rel,
            identity_of(&stage, "replacement"),
            &sha256_hex(b"new"),
            &[&stage_name, "replacement"],
        )
        .expect("intent before rename");
    interrupt(first);

    let mut retry = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut retry).expect("retire only the staged file");
    assert!(!staged.exists());
    // After the capture the evidence is no longer at the staging path.
    interrupt(retry);
    let mut retry = begin_copy(&base, "v3", true);
    remove_retired_owned_files(&mut retry).expect("finish cleanup");
    finish_recovery(retry);
    assert_eq!(identity_of(&layer, name), original);
    assert_eq!(
        fs::read(layer.path().join(name)).expect("original"),
        b"consumer"
    );
    assert_eq!(stage.entry_names().expect("stage").len(), 0);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn failed_marker_updates_never_publish_templates() {
    for force in [false, true] {
        let base = journal_scratch("marker-write-failure");
        let mut journal = begin_copy(&base, "v1.0.0", force);
        let cfg = base.join(CONFIG_DIR_NAME);
        let path = cfg.join("config/project.toml");
        if force {
            fs::write(&path, b"original").expect("write");
        }
        let marker = cfg.join(INIT_IN_PROGRESS_FILE_NAME);
        fs::remove_file(&marker).expect("remove marker");
        fs::create_dir(&marker).expect("obstruct marker");
        copy_config(&mut journal, &[template("project.toml", b"new")], force)
            .expect_err("cannot record intent");
        assert!(journal.files.is_empty());
        if force {
            assert_eq!(fs::read(&path).expect("original"), b"original");
        } else {
            assert!(!path.exists());
        }
        drop(journal);
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn rollback_before_publication_only_removes_the_verified_backup() {
    for edited in [false, true] {
        let base = journal_scratch("unpublished-backup");
        let mut journal = begin_copy(&base, "v1", true);
        let cfg = base.join(CONFIG_DIR_NAME);
        let layer = Dir::open(&cfg.join("config")).expect("layer");
        let name = "project.toml";
        let path = layer.path().join(name);
        fs::write(&path, b"original").expect("original");
        let rel = [CONFIG_DIR_NAME.into(), "config".into(), name.into()];
        journal.record_dir(&rel[..2], &layer).expect("record layer");
        journal.hold_original(&layer, &rel).expect("link backup");
        let held = rel_path(
            &journal.root,
            &journal.pending.as_ref().expect("backup").captured_rel,
        );
        if edited {
            fs::write(&path, b"edited").expect("concurrent edit");
        }
        assert_eq!(journal.roll_back().is_empty(), !edited);
        assert_eq!(held.exists(), edited);
        assert_eq!(cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists(), edited);
        assert_eq!(
            fs::read_to_string(&path).expect("consumer file"),
            if edited { "edited" } else { "original" }
        );
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn forced_retry_restores_consumer_files_when_rollback_stops_between_renames() {
    for released in [false, true] {
        let base = journal_scratch("interrupted-restore");
        let mut failed = begin_copy(&base, "v1", true);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        let path = layer.path().join("Local.toml");
        fs::write(&path, b"consumer").expect("original");
        let before = identity_of(&layer, "Local.toml");
        let name = if layer.path().join("local.toml").exists() {
            "local.toml"
        } else {
            "Local.toml"
        };
        let linked = layer.path().join("linked.toml");
        fs::hard_link(&path, &linked).expect("consumer link");
        fs::create_dir(layer.path().join("blocked")).expect("obstruct later write");
        copy_config(
            &mut failed,
            &[
                template("linked.toml", b"first"),
                template(name, b"second"),
                template("blocked", b"later"),
            ],
            true,
        )
        .expect_err("later write must fail");
        let file = failed.files.pop().expect("last replacement");
        failed
            .capture_file(&layer, &file.rel, file.identity, &file.sha256)
            .expect("capture replacement");
        if released {
            failed
                .marker
                .as_mut()
                .expect("marker")
                .release_destination(&file.rel, file.identity)
                .expect("withdraw destination");
        }
        assert!(!path.exists());
        interrupt(failed);
        fs::remove_dir(layer.path().join("blocked")).expect("unblock");

        // The new version omits both names. Recovery must finish even the
        // replacement that rollback had not reached before it stopped.
        let mut retry = begin_copy(&base, "v2", true);
        copy_config(&mut retry, &[template("new.toml", b"new")], true).expect("retry");
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert_eq!(fs::read(&path).expect("restored"), b"consumer");
        assert_eq!(identity_of(&layer, "Local.toml"), before);
        assert_eq!(identity_of(&layer, "linked.toml"), before);
        let mut names = layer.entry_names().expect("names");
        names.sort();
        assert_eq!(names, ["Local.toml", "linked.toml", "new.toml"]);
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn recovery_refuses_untagged_backups_on_both_sides_of_destination_release() {
    for released in [false, true] {
        let base = journal_scratch("untagged-backups");
        let (mut failed, layer) = replace_pair(&base);
        let file = failed.files.pop().expect("second replacement");
        let captured = failed
            .capture_file(&layer, &file.rel, file.identity, &file.sha256)
            .expect("capture replacement");
        if released {
            failed
                .marker
                .as_mut()
                .expect("marker")
                .release_destination(&file.rel, file.identity)
                .expect("withdraw destination");
        }
        let first = failed.files[0]
            .original
            .as_ref()
            .expect("first backup")
            .capture()
            .to_owned();
        let second = file.original.as_ref().expect("second backup").capture();
        interrupt(failed);

        // Older records contained only the path, inode and digest, even
        // when the holding name was the sole remaining consumer original.
        let marker = read_marker(&base);
        let records: Vec<_> = marker
            .owned
            .iter()
            .map(|f| {
                serde_json::json!({
                    "rel": f.rel, "identity": f.identity, "sha256": f.sha256
                })
            })
            .collect();
        let prior = serde_json::json!({"version": marker.version, "owned": records});
        fs::write(
            base.join(CONFIG_DIR_NAME).join(INIT_IN_PROGRESS_FILE_NAME),
            prior.to_string(),
        )
        .expect("write prior marker");

        assert_recovery_refused(&base);
        assert_eq!(
            fs::read(layer.path().join(first)).expect("first backup"),
            b"original a"
        );
        assert_eq!(
            fs::read(layer.path().join(second)).expect("second backup"),
            b"original b"
        );
        assert_eq!(
            fs::read(layer.path().join("a.toml")).expect("untouched"),
            b"new a"
        );
        assert!(!layer.path().join("b.toml").exists());
        assert_eq!(identity_of(&layer, &captured), file.identity);
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn recovery_checks_all_originals_before_undoing_any_replacement() {
    for conflict in ["missing-backup", "changed-backup", "changed-destination"] {
        let base = journal_scratch(conflict);
        let (failed, layer) = replace_pair(&base);
        let first = failed.files[0].original.as_ref().expect("first backup");
        let second = failed.files[1].original.as_ref().expect("second backup");
        let path = layer.path().join(if conflict == "changed-destination" {
            "a.toml"
        } else {
            first.capture()
        });
        let saved = base.join("saved");
        fs::rename(&path, &saved).expect("move aside");
        if conflict != "missing-backup" {
            fs::copy(&saved, &path).expect("same bytes under a new inode");
        }
        let a = identity_of(&layer, "a.toml");
        let b = identity_of(&layer, "b.toml");
        let backup = second.capture().to_owned();
        let original = second.identity;
        interrupt(failed);

        assert_recovery_refused(&base);
        assert_eq!(identity_of(&layer, "a.toml"), a);
        assert_eq!(identity_of(&layer, "b.toml"), b);
        assert_eq!(identity_of(&layer, &backup), original);
        fs::rename(saved, path).expect("resolve conflict");
        let retry = begin_copy(&base, "v3", true);
        assert_eq!(
            fs::read(layer.path().join("a.toml")).expect("restored"),
            b"original a"
        );
        assert_eq!(
            fs::read(layer.path().join("b.toml")).expect("restored"),
            b"original b"
        );
        finish_recovery(retry);
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn recovery_refuses_ambiguous_vacant_destinations_before_any_restore() {
    for (first, second) in [("a.toml", "A.toml"), ("café.toml", "cafe\u{301}.toml")] {
        for released in [false, true] {
            let base = journal_scratch("ambiguous-destinations");
            let mut failed = begin_copy(&base, "v1", true);
            let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
            // Two independent originals now claim a vacant name. Reverse
            // replay would undo the unrelated replacement between them.
            for name in [first, "unrelated.toml", second] {
                fs::write(layer.path().join(name), name).expect("original");
                copy_config(&mut failed, &[template(name, b"replacement")], true).expect("replace");
                if name == "unrelated.toml" {
                    continue;
                }
                let file = failed.files.pop().expect("replacement");
                failed
                    .capture_file(&layer, &file.rel, file.identity, &file.sha256)
                    .expect("capture");
                if released {
                    failed
                        .marker
                        .as_mut()
                        .expect("marker")
                        .release_destination(&file.rel, file.identity)
                        .expect("release");
                }
            }
            interrupt(failed);
            let entries = || {
                layer
                    .entry_names()
                    .expect("entries")
                    .into_iter()
                    .map(|name| {
                        let id = identity_of(&layer, name.to_str().expect("file name"));
                        (name, id)
                    })
                    .collect::<BTreeMap<_, _>>()
            };
            let before = entries();
            assert_recovery_refused(&base);
            assert_eq!(entries(), before);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }
}

#[test]
fn recovery_refuses_two_restores_from_one_backup() {
    let base = journal_scratch("duplicate-backup");
    let (mut first, layer) = replace_pair(&base);
    let marker = first.marker.as_mut().expect("marker");
    let mut duplicate = marker.data.owned[0].clone();
    duplicate.restore_as = Some("other.toml".into());
    marker.data.owned.push(duplicate);
    marker.save().expect("write conflicting claims");
    interrupt(first);

    assert_recovery_refused(&base);
    assert!(!layer.path().join("other.toml").exists());
    assert_eq!(
        fs::read(layer.path().join("a.toml")).expect("first"),
        b"new a"
    );
    assert_eq!(
        fs::read(layer.path().join("b.toml")).expect("second"),
        b"new b"
    );
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_checks_repeated_replacements_in_reverse_order() {
    let base = journal_scratch("repeated-entry");
    let (mut first, layer) = replace_pair(&base);
    let name = if layer.path().join("A.toml").exists() {
        "A.toml"
    } else {
        "a.toml"
    };
    copy_config(&mut first, &[template(name, b"newer")], true).expect("replace again");
    interrupt(first);

    let retry = begin_copy(&base, "v3", true);
    assert_eq!(
        fs::read(layer.path().join("a.toml")).expect("first"),
        b"original a"
    );
    assert_eq!(
        fs::read(layer.path().join("b.toml")).expect("second"),
        b"original b"
    );
    finish_recovery(retry);
    fs::remove_dir_all(base).expect("cleanup");
}
