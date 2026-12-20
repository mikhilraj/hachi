//! Compiled only beside a copy of the standalone verifier in Cargo test scratch space.
#[allow(dead_code)]
mod verifier {
    include!("../main.rs");
    pub(super) fn run() -> Result<()> {
        let mut args = std::env::args_os().skip(1);
        let mut archives = std::collections::BTreeMap::new();
        while let Some(url) = args.next() {
            archives.insert(url.into_string().unwrap(), args.next().unwrap());
        }
        verify_lock(|url, dest| {
            std::fs::copy(archives.get(url).ok_or("unregistered fixture URL")?, dest)?;
            Ok(())
        })
    }
}
fn main() {
    if let Err(e) = verifier::run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
