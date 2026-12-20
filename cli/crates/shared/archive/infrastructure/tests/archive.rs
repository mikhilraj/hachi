//! Offline extraction tests with archives built by the same standard codecs.
use flate2::{Compression, write::GzEncoder};
use shared_archive_infrastructure::{ArchiveError, extract};
use std::{
    cell::Cell,
    fs::{self, File},
    io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use tar::{Builder, EntryType, Header};

struct Sample(PathBuf);
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Sample {
    fn new(entries: impl IntoIterator<Item = (&'static str, EntryType)>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "archive-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let sample = Self(path);
        let output = GzEncoder::new(File::create(sample.source()).unwrap(), Compression::fast());
        let mut tar = Builder::new(output);
        for (name, kind) in entries {
            let mut header = Header::new_gnu();
            header.set_entry_type(kind);
            header.set_mode(0o777);
            let content = if kind.is_file() { &b"demo"[..] } else { &[] };
            header.set_size(content.len() as u64);
            if kind.is_symlink() || kind.is_hard_link() {
                header.set_link_name("file").unwrap();
            }
            tar.append_data(&mut header, name, content).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        sample
    }
    fn source(&self) -> PathBuf {
        self.0.join("source.tar.gz")
    }
    fn destination(&self) -> PathBuf {
        self.0.join("out")
    }
    fn fail(&self, cancelled: impl Fn() -> bool) -> ArchiveError {
        let error = extract(&self.source(), &self.destination(), cancelled).unwrap_err();
        assert!(!self.destination().exists());
        assert_eq!(fs::read_dir(&self.0).unwrap().count(), 1);
        error
    }
}

#[test]
fn publishes_only_complete_distinct_regular_files() {
    let file = ("folder/file with spaces", EntryType::Regular);
    let good = Sample::new([file]);
    extract(&good.source(), &good.destination(), || false).unwrap();
    assert_eq!(fs::read(good.destination().join(file.0)).unwrap(), b"demo");
    assert!(
        matches!(Sample::new([file,file]).fail(||false),ArchiveError::Io(e) if e.kind()==io::ErrorKind::AlreadyExists)
    );
    for kind in [
        EntryType::Symlink,
        EntryType::Link,
        EntryType::Fifo,
        EntryType::Char,
    ] {
        assert!(matches!(
            Sample::new([file, ("link", kind)]).fail(|| false),
            ArchiveError::Entry(_)
        ));
    }
}

#[test]
fn cancellation_and_stream_errors_discard_staged_files() {
    let sample = Sample::new([("file", EntryType::Regular), ("next", EntryType::Regular)]);
    let reads = Cell::new(0);
    let error = sample.fail(|| {
        reads.set(reads.get() + 1);
        reads.get() >= 5
    });
    assert!(matches!(error, ArchiveError::Cancelled));
    let mut gzip = fs::read(sample.source()).unwrap();
    gzip.truncate(gzip.len() - 5);
    fs::write(sample.source(), gzip).unwrap();
    assert!(matches!(sample.fail(|| false), ArchiveError::Io(_)));
}

#[test]
fn entry_limit_includes_directories() {
    let sample = Sample::new(std::iter::repeat_n(
        ("directory", EntryType::Directory),
        4097,
    ));
    assert!(matches!(sample.fail(|| false), ArchiveError::Limit));
}
