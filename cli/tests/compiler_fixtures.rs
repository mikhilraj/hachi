//! Offline template tests. CC/CXX select C17/C++23 compilers. Set GOOSE to
//! the pinned Aardappel compiler to run the Goose checks, optionally GOOSE_CC
//! to select its C compiler. The renderer and ownership checks run everywhere.
#[path = "compiler_fixtures/bridges.rs"]
mod bridges;
#[path = "compiler_fixtures/goose.rs"]
mod goose;
#[path = "compiler_fixtures/native.rs"]
mod native;
#[path = "compiler_fixtures/render.rs"]
mod render;
#[path = "compiler_fixtures/toolchain.rs"]
mod toolchain;
// Only the fixture reader is needed here. The Git mutation helpers are
// exercised by repository_parity itself.
#[allow(dead_code)]
#[path = "repository_parity/fixture.rs"]
mod fixture;

use fixture::stack;
use shared_platform_infrastructure::{proc::run_command_bounded, publication::temp_name};
use shared_serialization_infrastructure::toml;
use std::{
    env, fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::Command,
    time::Duration,
};

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let root = env::temp_dir().join(temp_name("compiler"));
        fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn file(&self, relative: impl AsRef<Path>, data: impl AsRef<[u8]>) -> PathBuf {
        let relative = relative.as_ref();
        assert!(
            relative
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "unsafe output {relative:?}"
        );
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(&path)
            .unwrap_or_else(|e| panic!("{path:?}: {e}"))
            .write_all(data.as_ref())
            .unwrap();
        path
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &mut Command, seconds: u64, expected: i32) -> (String, String) {
    let result = run_command_bounded(cmd, Duration::from_secs(seconds), 1024 * 1024)
        .unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.timed_out
            && !result.stdout_truncated
            && !result.stderr_truncated
            && result.status.code() == Some(expected),
        "{cmd:?}: {} (expected {expected})\n{stdout}\n{stderr}",
        result.status
    );
    (stdout.into_owned(), stderr.into_owned())
}

fn executable(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return path.is_file().then(|| std::path::absolute(path).unwrap());
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .map(|p| std::path::absolute(p).unwrap())
}

fn doc(file: impl AsRef<Path>) -> toml::Table {
    let file = file.as_ref();
    fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("{file:?}: {e}"))
        .parse()
        .unwrap_or_else(|e| panic!("{file:?}: {e}"))
}

fn field<'a>(value: &'a toml::Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}
