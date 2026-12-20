use super::*;

#[cfg(unix)]
#[test]
fn rollback_restores_the_retired_inode_and_private_mode_for_the_next_recovery() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let base = journal_scratch("retired-rollback");
    let mut first = begin_copy(&base, "v1.0.0", false);
    let name = "old\nowned file.toml";
    let path = base.join(CONFIG_DIR_NAME).join("config").join(name);
    copy_config(&mut first, &[template(name, b"retired")], false).expect("copy");
    interrupt(first);
    assert_eq!(read_marker(&base).owned[0].rel[2], name);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
    let before = fs::metadata(&path).expect("original");

    let mut failed = begin_copy(&base, "v2.0.0", true);
    remove_retired_owned_files(&mut failed).expect("capture");
    assert!(!path.exists());
    let holding = rel_path(&failed.root, &failed.removed[0].captured_rel);
    assert_eq!(fs::metadata(&holding).expect("held").ino(), before.ino());
    assert!(failed.roll_back().is_empty());
    let restored = fs::metadata(&path).expect("restored");
    assert_eq!(restored.ino(), before.ino());
    assert_eq!(restored.mode() & 0o777, 0o600);
    assert!(!holding.exists());

    let mut retry = begin_copy(&base, "v2.0.0", true);
    remove_retired_owned_files(&mut retry).expect("retry");
    finish_recovery(retry);
    assert!(!path.exists());
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn forced_copy_and_recovery_respect_canonically_equivalent_names() {
    let base = journal_scratch("unicode-spelling");
    let mut first = begin_copy(&base, "v1", true);
    let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
    let stored = "cafe\u{301}.toml";
    let incoming = "café.toml";
    fs::write(layer.path().join(stored), b"original").expect("consumer file");
    let original = identity_of(&layer, stored);
    let same_entry = layer.path().join(incoming).exists();
    fs::hard_link(layer.path().join(stored), layer.path().join("other.toml")).expect("link");
    copy_config(&mut first, &[template(incoming, b"new")], true).expect("force copy");
    assert_eq!(
        fs::read(layer.path().join(incoming)).expect("template"),
        b"new"
    );
    assert_eq!(read_marker(&base).has_backups(), same_entry);
    interrupt(first);

    let mut retry = begin_copy(&base, "v2", true);
    remove_retired_owned_files(&mut retry).expect("retire replacement");
    finish_recovery(retry);
    assert_eq!(identity_of(&layer, stored), original);
    assert_eq!(identity_of(&layer, "other.toml"), original);
    assert_eq!(layer.path().join(incoming).exists(), same_entry);
    assert!(
        layer
            .entry_names()
            .expect("names")
            .iter()
            .any(|n| n == stored)
    );
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_handles_case_only_template_renames_and_rollback() {
    for outcome in ["commit", "rollback", "rollback-linked", "interrupt"] {
        let base = journal_scratch(outcome);
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let stored_names = || {
            fs::read_dir(&layer)
                .expect("layer")
                .map(|entry| entry.expect("template").file_name())
                .collect::<Vec<_>>()
        };
        let mut first = begin_copy(&base, "v1", false);
        copy_config(&mut first, &[template("Project.toml", b"first")], false).expect("copy");
        interrupt(first);
        let link = base.join("consumer.toml");
        if outcome == "rollback-linked" {
            fs::hard_link(layer.join("Project.toml"), &link).expect("extra link");
        }

        let mut second = begin_copy(&base, "v2", true);
        copy_config(&mut second, &[template("project.toml", b"second")], true)
            .expect("new spelling");
        if outcome == "interrupt" {
            interrupt(second);
        } else {
            remove_retired_owned_files(&mut second).expect("retire");
            if outcome == "commit" {
                finish_recovery(second);
                assert_eq!(
                    fs::read(layer.join("project.toml")).expect("new"),
                    b"second"
                );
                assert_eq!(stored_names(), ["project.toml"]);
                fs::remove_dir_all(base).expect("cleanup");
                continue;
            }
            let saved = base.join("saved.toml");
            if outcome == "rollback-linked" {
                fs::hard_link(layer.join("project.toml"), &saved).expect("link to replacement");
            }
            assert!(second.roll_back().is_empty());
            if outcome == "rollback-linked" {
                assert_eq!(fs::read(saved).expect("saved replacement"), b"second");
            }
            assert_eq!(stored_names(), ["Project.toml"]);
            assert_eq!(fs::read(layer.join("Project.toml")).expect("old"), b"first");
            let owned = read_marker(&base).owned;
            assert_eq!(owned.len(), 2);
            assert_eq!(owned[0].rel[2], "Project.toml");
            let dir = Dir::open(&layer).expect("open layer");
            assert_eq!(owned[0].identity, identity_of(&dir, "Project.toml"));
        }

        // A later version drops the file entirely, under either spelling.
        let mut retry = begin_copy(&base, "v3", true);
        remove_retired_owned_files(&mut retry).expect("retire previous version");
        finish_recovery(retry);
        assert!(stored_names().is_empty());
        if outcome == "rollback-linked" {
            assert_eq!(fs::read(link).expect("consumer link"), b"first");
        }
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn failed_replacement_restores_the_consumers_directory_entry_spelling() {
    for (stored, previously_owned) in [("Project.toml", false), ("PROJECT.toml", true)] {
        let base = journal_scratch("original-spelling");
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        if previously_owned {
            let mut first = begin_copy(&base, "v1", false);
            copy_config(&mut first, &[template("Project.toml", b"old")], false).expect("copy");
            interrupt(first);
            fs::rename(layer.join("Project.toml"), layer.join("renamed")).expect("move");
            fs::rename(layer.join("renamed"), layer.join(stored)).expect("rename");
        } else {
            fs::create_dir_all(&layer).expect("layer");
            fs::write(layer.join(stored), b"old").expect("consumer file");
        }

        let mut failed = begin_copy(&base, "v2", true);
        fs::create_dir(layer.join("obstruction")).expect("obstruct later write");
        copy_config(
            &mut failed,
            &[
                template("project.toml", b"new"),
                template("obstruction", b"later"),
            ],
            true,
        )
        .expect_err("later write must fail");
        assert_eq!(
            fs::read(layer.join("project.toml")).expect("published"),
            b"new"
        );
        assert!(failed.roll_back().is_empty());
        fs::remove_dir(layer.join("obstruction")).expect("remove obstruction");
        let names = Dir::open(&layer)
            .expect("layer")
            .entry_names()
            .expect("names");
        assert_eq!(names, [stored]);
        assert_eq!(fs::read(layer.join(stored)).expect("restored"), b"old");
        if previously_owned && layer.join("Project.toml").exists() {
            let mut retry = begin_copy(&base, "v3", true);
            remove_retired_owned_files(&mut retry).expect("retire restored entry");
            finish_recovery(retry);
            assert!(!layer.join(stored).exists());
        }
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn failed_forced_copy_restores_owned_and_unowned_hard_links() {
    for owned in [true, false] {
        let base = journal_scratch("linked-original");
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let name = "project.toml";
        let path = layer.join(name);
        if owned {
            let mut first = begin_copy(&base, "v1", false);
            copy_config(&mut first, &[template(name, b"old")], false).expect("copy");
            interrupt(first);
        } else {
            fs::create_dir_all(&layer).expect("layer");
            fs::write(&path, b"old").expect("consumer file");
        }
        let other = base.join("other.toml");
        fs::hard_link(&path, &other).expect("link");
        let dir = Dir::open(&layer).expect("layer");
        let before = identity_of(&dir, name);
        let mut failed = begin_copy(&base, "v2", true);
        fs::create_dir(layer.join("blocked")).expect("obstruct later write");
        copy_config(
            &mut failed,
            &[template(name, b"new"), template("blocked", b"later")],
            true,
        )
        .expect_err("later write must fail");
        assert_ne!(identity_of(&dir, name), before);
        assert_eq!(fs::read(&other).expect("other link"), b"old");
        assert!(failed.roll_back().is_empty());
        assert_eq!(identity_of(&dir, name), before);
        let file = File::open(&other).expect("other link");
        assert_eq!(
            shared_platform_infrastructure::dir::file_identity(&file).expect("identity"),
            before
        );
        assert_eq!(
            shared_platform_infrastructure::dir::link_count(&file).expect("links"),
            2
        );
        assert_eq!(fs::read(&path).expect("restored"), b"old");
        assert_eq!(dir.entry_names().expect("entries").len(), 2);
        let mut retry = begin_copy(&base, "v3", true);
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert_eq!(path.exists(), !owned);
        assert_eq!(fs::read(&other).expect("untouched"), b"old");
        fs::remove_dir_all(base).expect("cleanup");
    }
}

#[test]
fn rollback_does_not_transfer_ownership_to_a_consumer_hard_link() {
    let base = journal_scratch("consumer-hard-link");
    let layer = base.join(CONFIG_DIR_NAME).join("config");
    let mut first = begin_copy(&base, "v1", false);
    copy_config(&mut first, &[template("old.toml", b"first")], false).expect("copy");
    interrupt(first);
    fs::hard_link(layer.join("old.toml"), layer.join("local.toml")).expect("consumer link");
    let mut second = begin_copy(&base, "v2", true);
    copy_config(&mut second, &[template("local.toml", b"second")], true).expect("replace");
    remove_retired_owned_files(&mut second).expect("retire");
    assert!(second.roll_back().is_empty());
    let mut retry = begin_copy(&base, "v3", true);
    remove_retired_owned_files(&mut retry).expect("retire restored template");
    finish_recovery(retry);
    assert!(!layer.join("old.toml").exists());
    assert_eq!(
        fs::read(layer.join("local.toml")).expect("consumer"),
        b"first"
    );
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_can_retire_a_shared_template_after_a_failed_replacement() {
    let base = journal_scratch("shared-rollback");
    let mut first = begin_copy(&base, "v1.0.0", false);
    copy_config(&mut first, &[template("shared.toml", b"first")], false).expect("copy");
    interrupt(first);
    let mut second = begin_copy(&base, "v2.0.0", true);
    copy_config(&mut second, &[template("shared.toml", b"second")], true).expect("replace");
    assert!(second.roll_back().is_empty());
    let path = base.join(CONFIG_DIR_NAME).join("config/shared.toml");
    assert_eq!(fs::read(&path).expect("restored"), b"first");
    let mut retry = begin_copy(&base, "v2.0.0", true);
    remove_retired_owned_files(&mut retry).expect("retire restored template");
    finish_recovery(retry);
    assert!(!path.exists());
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn rollback_never_replaces_a_concurrent_save_at_a_retired_path() {
    let base = journal_scratch("retired-conflict");
    let mut first = begin_copy(&base, "v1.0.0", false);
    copy_config(&mut first, &[template("retired.toml", b"retired")], false).expect("copy");
    interrupt(first);
    let mut retry = begin_copy(&base, "v2.0.0", true);
    remove_retired_owned_files(&mut retry).expect("capture");
    let held = rel_path(&retry.root, &retry.removed[0].captured_rel);
    let path = base.join(CONFIG_DIR_NAME).join("config/retired.toml");
    fs::write(&path, b"editor").expect("save");
    let problems = retry.roll_back();
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains(&held.display().to_string())),
        "{problems:?}"
    );
    assert_eq!(fs::read(&path).expect("concurrent save"), b"editor");
    assert_eq!(fs::read(&held).expect("held original"), b"retired");
    assert_eq!(read_marker(&base).owned.len(), 3);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn recovery_refuses_an_edited_retired_file() {
    let base = journal_scratch("retired-edited");
    let mut first = begin_copy(&base, "v1.0.0", false);
    copy_config(&mut first, &[template("retired.toml", b"retired")], false).expect("copy");
    interrupt(first);
    let path = base.join(CONFIG_DIR_NAME).join("config/retired.toml");
    fs::write(&path, b"edited").expect("edit");
    let mut retry = begin_copy(&base, "v2.0.0", true);
    let err = remove_retired_owned_files(&mut retry).expect_err("edited file");
    assert!(err.to_string().contains("refusing recovery"), "{err}");
    assert!(retry.roll_back().is_empty());
    assert_eq!(fs::read(&path).expect("left as it is"), b"edited");
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn missing_or_replaced_rollback_destinations_keep_the_marker() {
    for change in ["move", "replace", "unlink"] {
        let base = journal_scratch(change);
        let mut journal = begin_copy(&base, "v1.0.0", true);
        let cfg = base.join(CONFIG_DIR_NAME);
        let layer = cfg.join("config");
        let moved = cfg.join("moved");
        let path = layer.join("project.toml");
        fs::write(&path, b"original").expect("original");
        copy_config(&mut journal, &[template("project.toml", b"v1")], true).expect("replace");
        if change == "unlink" {
            fs::remove_file(&path).expect("unlink");
        } else {
            fs::rename(&layer, &moved).expect("move layer");
            if change == "replace" {
                fs::create_dir(&layer).expect("replacement");
                fs::write(&path, b"theirs").expect("other file");
            }
        }
        assert!(!journal.roll_back().is_empty(), "{change}");
        assert!(cfg.join(INIT_IN_PROGRESS_FILE_NAME).is_file());
        if change == "replace" {
            assert_eq!(fs::read(&path).expect("replacement"), b"theirs");
            fs::rename(&layer, cfg.join("other")).expect("move replacement");
        }
        if moved.exists() {
            fs::rename(&moved, &layer).expect("return layer");
        }
        refuse_incomplete_init(&Dir::open(&base).expect("repo"), false).expect_err("plain retry");
        fs::remove_dir_all(base).expect("cleanup");
    }
}
