use super::*;

#[test]
fn the_journal_records_the_staging_identity_and_rejects_a_replaced_template() {
    let base = journal_scratch("staging-identity-journal");
    let cfg = base.join(CONFIG_DIR_NAME);
    let mut journal = begin_copy(&base, "v2.0.0", false);
    let repo = Dir::open(&base).expect("open repo");
    let layer = Dir::open(&cfg.join("config")).expect("layer");
    copy_config(
        &mut journal,
        &[template("project.toml", b"template")],
        false,
    )
    .expect("copy");
    let identity = identity_of(&layer, "project.toml");
    let owned = read_marker(&base).owned;
    assert_eq!(owned.len(), 2);
    assert_eq!(owned[1].identity, identity);
    assert!(crate::pin::is_init_artifact(&owned[1].rel[2]));
    assert_eq!(
        owned[0].rel,
        [
            CONFIG_DIR_NAME.to_string(),
            "config".to_string(),
            "project.toml".to_string()
        ]
    );
    assert_eq!(owned[0].identity, identity);
    assert_eq!(owned[0].sha256, sha256_hex(b"template"));
    revalidate_after_copy(&repo, &journal).expect("still as copied");

    // Another writer replaces the published template, same bytes, new identity: the
    // staging identity recorded above rejects it, and a rollback leaves it in place.
    fs::write(cfg.join("config/staging.toml"), b"template").expect("write replacement");
    fs::rename(
        cfg.join("config/staging.toml"),
        cfg.join("config/project.toml"),
    )
    .expect("replace template");
    let err = revalidate_after_copy(&repo, &journal).expect_err("replaced template");
    assert!(err.to_string().contains("was replaced"), "{err}");
    let problems = journal.roll_back();
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains("project.toml")),
        "{problems:?}"
    );
    assert_eq!(
        fs::read(cfg.join("config/project.toml")).expect("read replacement"),
        b"template"
    );
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn an_incomplete_rollback_keeps_the_marker_and_a_plain_retry_still_refuses() {
    let setup = |label: &str| {
        let base = journal_scratch(label);
        let cfg = base.join(CONFIG_DIR_NAME);
        let mut journal = begin_copy(&base, "v2.0.0", false);
        let repo = Dir::open(&base).expect("open repo");
        copy_config(
            &mut journal,
            &[template("project.toml", b"template")],
            false,
        )
        .expect("copy");
        (base, cfg, repo, journal)
    };

    // The template cannot be rolled back (another writer changed it): the marker stays,
    // so the leftover templates are never silently preserved by a plain retry.
    let (base, cfg, repo, journal) = setup("incomplete-rollback-marker");
    fs::write(cfg.join("config/project.toml"), b"theirs").expect("another writer");
    let problems = journal.roll_back();
    assert!(
        !problems.is_empty(),
        "the changed template was not reported"
    );
    assert!(
        cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists(),
        "an incomplete rollback removed the recovery marker: {problems:?}"
    );
    let err = refuse_incomplete_init(&repo, false).expect_err("plain retry refused");
    assert!(err.to_string().contains("did not finish"), "{err}");
    refuse_incomplete_init(&repo, true).expect("forced recovery proceeds");
    fs::remove_dir_all(&base).expect("cleanup");

    // A complete rollback takes the marker back with the templates.
    let (base, cfg, repo, journal) = setup("complete-rollback-marker");
    let problems = journal.roll_back();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!cfg.join("config/project.toml").exists());
    assert!(!cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists());
    refuse_incomplete_init(&repo, false).expect("no marker, no refusal");
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn a_completed_init_survives_a_marker_cleanup_failure() {
    let base = journal_scratch("closed-stderr-after-pin");
    let cfg = base.join(CONFIG_DIR_NAME);
    let mut journal = begin_copy(&base, "v2.0.0", false);
    copy_config(
        &mut journal,
        &[template("project.toml", b"template")],
        false,
    )
    .expect("copy");
    // The pin is published: disarm first, as `install` does, then clear the marker.
    // The marker was replaced meanwhile, so clearing reports a problem without undoing the copy.
    fs::write(
        cfg.join(INIT_IN_PROGRESS_FILE_NAME),
        b"someone else's marker",
    )
    .expect("replace marker");
    let problems = journal.commit();
    assert!(!problems.is_empty(), "the replaced marker was not reported");
    drop(journal);
    assert_eq!(
        fs::read(cfg.join("config/project.toml")).expect("template kept"),
        b"template"
    );
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn ownership_is_on_disk_before_each_creation_or_replacement() {
    let base = journal_scratch("intent");
    let mut journal = begin_copy(&base, "v1.0.0", false);
    let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
    let name = "retired.toml";
    let path = layer.path().join(name);
    let rel = [CONFIG_DIR_NAME.to_string(), "config".into(), name.into()];
    for (index, bytes) in [b"first", b"other"].into_iter().enumerate() {
        let digest = sha256_hex(bytes);
        let identity = publish_template(
            &layer,
            name,
            &mut bytes.as_slice(),
            index > 0,
            &mut |id, staging| {
                journal.record_intent(&rel, id, &digest, staging)?;
                let owned = read_marker(&base).owned;
                assert_eq!(owned.len(), index + 2);
                let staged = &owned[index + 1];
                assert_eq!(staged.rel[2..], *staging);
                assert_eq!(staged.identity, id);
                assert_eq!(staged.sha256, digest);
                assert_eq!(
                    fs::read(rel_path(&journal.root, &staged.rel)).expect("staged"),
                    bytes
                );
                assert_eq!(owned[index].identity, id);
                assert_eq!(owned[index].rel, rel);
                assert_eq!(owned[index].sha256, digest);
                if index == 0 {
                    assert!(!path.exists());
                } else {
                    assert_eq!(fs::read(&path).expect("still first"), b"first");
                }
                Ok(())
            },
        )
        .expect("publish")
        .expect("written");
        assert_eq!(identity_of(&layer, name), identity);
    }
    // No post-rename updates. The next run can still retire the published file.
    interrupt(journal);
    let mut retry = begin_copy(&base, "v2.0.0", true);
    remove_retired_owned_files(&mut retry).expect("retire");
    finish_recovery(retry);
    assert!(!path.exists());
    fs::remove_dir_all(base).expect("cleanup");
}
#[test]
fn marker_updates_reuse_the_staged_digest() {
    let base = journal_scratch("staged-digest");
    let src = base.join("templates");
    fs::create_dir(&src).expect("mkdir");
    fs::write(src.join("a.toml"), b"first").expect("write");
    fs::write(src.join("b.toml"), b"second").expect("write");
    let mut staged = stage_template_tree(&Dir::open(&src).expect("src")).expect("stage");
    let StagedTemplate::File { sha256, .. } = &mut staged[0] else {
        panic!("first template")
    };
    assert_eq!(*sha256, sha256_hex(b"first"));
    // A distinct sentinel makes recomputing the first digest on either update observable.
    let sentinel = sha256_hex(b"sentinel");
    *sha256 = sentinel.clone();
    let mut journal = begin_copy(&base, "v1.0.0", false);
    copy_config(&mut journal, &staged, false).expect("copy");
    let owned = read_marker(&base).owned;
    assert_eq!(owned[0].sha256, sentinel);
    assert_eq!(owned[1].sha256, sha256_hex(b"second"));
    interrupt(journal);
    fs::remove_dir_all(base).expect("cleanup");
}

#[test]
fn without_force_init_never_replaces_a_file_that_appeared_after_its_checks() {
    let base = std::env::temp_dir().join(format!(
        "hachi-commands-create-only-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(&base).expect("scratch dir");
    let dst = Dir::open(&base).expect("open");
    // Each file is put in place after the destination was checked, as an editor could.
    fs::write(base.join("project.toml"), "the editor's").expect("write");
    assert!(
        publish_template(
            &dst,
            "project.toml",
            &mut &b"template"[..],
            false,
            &mut |_, _| Ok(())
        )
        .expect("kept as found")
        .is_none()
    );
    assert_eq!(
        fs::read_to_string(base.join("project.toml")).expect("read"),
        "the editor's"
    );
    fs::create_dir(base.join("taken-dir")).expect("mkdir");
    let err = publish_template(
        &dst,
        "taken-dir",
        &mut &b"template"[..],
        false,
        &mut |_, _| Ok(()),
    )
    .expect_err("not a regular file");
    assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
    assert!(
        publish_template(
            &dst,
            "new.toml",
            &mut &b"template"[..],
            false,
            &mut |_, _| Ok(())
        )
        .expect("new")
        .is_some()
    );
    assert_eq!(
        fs::read_to_string(base.join("new.toml")).expect("read"),
        "template"
    );

    let pin = HachiPin {
        repo: DEFAULT_STACK_REPO.to_string(),
        version: "v0.10.0".to_string(),
        sha256: None,
    };
    fs::write(base.join(MANIFEST_FILE_NAME), "# the editor's pin\n").expect("write");
    let err = publish_init_manifest(&dst, &pin, false, None).expect_err("a manifest appeared");
    assert!(
        matches!(&err, HachiError::AlreadyExists(message) if message.contains("--force")),
        "{err}"
    );
    assert_eq!(
        fs::read_to_string(base.join(MANIFEST_FILE_NAME)).expect("read"),
        "# the editor's pin\n"
    );
    // `--force` replaces both.
    publish_init_manifest(&dst, &pin, true, None).expect("forced");
    assert!(
        fs::read_to_string(base.join(MANIFEST_FILE_NAME))
            .expect("read")
            .contains("version = \"v0.10.0\"")
    );
    assert!(
        publish_template(
            &dst,
            "project.toml",
            &mut &b"template"[..],
            true,
            &mut |_, _| Ok(())
        )
        .expect("forced")
        .is_some()
    );
    assert_eq!(
        fs::read_to_string(base.join("project.toml")).expect("read"),
        "template"
    );
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn a_copied_file_keeps_exactly_the_length_it_was_opened_with() {
    let dir = std::env::temp_dir().join(format!("hachi-exact-length-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("template.toml");
    fs::write(&path, b"0123456789").expect("write");
    // As long as when it was opened; then shorter (it shrank) and longer (it grew) now.
    for (opened_len, intact) in [(10, true), (20, false), (4, false), (0, false)] {
        let mut source = ExactLength::new(File::open(&path).expect("open"), opened_len);
        let mut copy = Vec::new();
        let copied = io::copy(&mut source, &mut copy);
        assert_eq!(copied.is_ok(), intact, "{opened_len}");
        assert_eq!(source.changed, !intact, "{opened_len}");
        if intact {
            assert_eq!(copy, b"0123456789");
        }
    }
    fs::remove_dir_all(&dir).expect("cleanup");
}
