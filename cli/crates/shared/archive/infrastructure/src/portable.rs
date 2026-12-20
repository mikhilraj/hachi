// This module also ships in a standalone binary. Use only std, tar and flate2.
use flate2::read::GzDecoder;
use std::{
    fmt,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_PAYLOAD: u64 = 256 * 1024 * 1024;
// Include room for gzip framing, tar headers, extended names and padding.
pub const MAX_STREAM: u64 = MAX_PAYLOAD + 16 * 1024 * 1024;

#[derive(Debug)]
pub enum ArchiveError {
    Io(io::Error),
    Path(String),
    Entry(String),
    Limit,
    Cancelled,
}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Path(name) => write!(f, "invalid path: {name}"),
            Self::Entry(name) => write!(f, "unexpected archive entry: {name}"),
            Self::Limit => f.write_str("archive limit exceeded"),
            Self::Cancelled => f.write_str("extraction cancelled"),
        }
    }
}

impl std::error::Error for ArchiveError {}

/// Callers supply a validated URL and supervise stdout and the process lifetime.
pub fn curl(url: &str) -> Command {
    let mut command = Command::new("curl");
    command
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--globoff",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "15",
            "--max-time",
            "180",
            "--max-filesize",
        ])
        .arg(MAX_STREAM.to_string())
        .args(["--", url]);
    command
}

pub fn relative(name: &str) -> Result<PathBuf, ArchiveError> {
    let mut path = PathBuf::new();
    if !name.contains(['\\', ':', '\0']) {
        for component in Path::new(name).components() {
            match component {
                Component::Normal(part) => path.push(part),
                Component::CurDir => (),
                _ => return Err(ArchiveError::Path(name.to_string())),
            }
        }
    }
    if path.as_os_str().is_empty() {
        return Err(ArchiveError::Path(name.to_string()));
    }
    Ok(path)
}

struct Staging {
    path: PathBuf,
    published: bool,
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

impl Staging {
    fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(parent)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        // Only clean up a directory whose exclusive creation succeeded.
        for _ in 0..32 {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".extract-{}-{seq}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "archive staging directory unavailable",
        ))
    }
}

struct CheckedReader<R, F> {
    inner: R,
    cancelled: F,
}

impl<R: Read, F: Fn() -> bool> Read for CheckedReader<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(io::Error::other("extraction cancelled"));
        }
        self.inner.read(buf)
    }
}

/// Publish a complete validated tree in a single rename. No archive-specified
/// links, device nodes, permissions, ownership or timestamps are restored.
pub fn extract(
    archive_path: &Path,
    dest: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<(), ArchiveError> {
    if cancelled() {
        return Err(ArchiveError::Cancelled);
    }
    let input = File::open(archive_path)?;
    if input.metadata()?.len() > MAX_STREAM {
        return Err(ArchiveError::Limit);
    }
    let parent = dest
        .parent()
        .ok_or_else(|| ArchiveError::Path(dest.display().to_string()))?;
    let mut stage = Staging::new(parent)?;
    let result = unpack(input, &stage.path, &cancelled);
    if cancelled() {
        return Err(ArchiveError::Cancelled);
    }
    result?;
    fs::rename(&stage.path, dest)?;
    stage.published = true;
    Ok(())
}

fn unpack(input: File, dir: &Path, cancelled: &impl Fn() -> bool) -> Result<(), ArchiveError> {
    let stream = CheckedReader {
        inner: GzDecoder::new(input.take(MAX_STREAM)).take(MAX_STREAM + 1),
        cancelled,
    };
    let mut bundle = tar::Archive::new(stream);
    let mut remaining = MAX_PAYLOAD;
    for (index, entry) in bundle.entries()?.enumerate() {
        let mut entry = entry?;
        let size = entry.size();
        if index >= 4096 || size > remaining {
            return Err(ArchiveError::Limit);
        }
        remaining -= size;
        let kind = entry.header().entry_type();
        let bytes = entry.path_bytes();
        let name = std::str::from_utf8(&bytes)
            .map_err(|_| ArchiveError::Path("non-UTF-8 entry".into()))?;
        if kind.is_dir() {
            if !matches!(name, "." | "./") {
                fs::create_dir_all(dir.join(relative(name)?))?;
            }
            continue;
        }
        if !(kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse()) {
            return Err(ArchiveError::Entry(name.to_string()));
        }
        let path = dir.join(relative(name)?);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut output = File::create_new(&path)?;
        // Sparse holes can be emitted without a read from the gzip stream.
        let mut payload = CheckedReader {
            inner: &mut entry,
            cancelled,
        };
        if io::copy(&mut payload, &mut output)? != size {
            let error = io::Error::new(io::ErrorKind::UnexpectedEof, "truncated archive entry");
            return Err(error.into());
        }
    }
    // Check the gzip trailer and account for tar metadata and padding as well.
    let mut stream = bundle.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    if stream.inner.limit() == 0 {
        return Err(ArchiveError::Limit);
    }
    Ok(())
}
