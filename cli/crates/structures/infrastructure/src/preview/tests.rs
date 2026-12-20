use super::{ADDRESS, HOME, Viewer};
use crate::tests::Fixture;

fn request(viewer: &Viewer<'_>, line: &str, host: &str) -> String {
    let mut response = Vec::new();
    let input = format!("{line} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    viewer.answer(input.as_bytes(), &mut response).unwrap();
    String::from_utf8(response).unwrap()
}

#[test]
fn serves_rendered_maps_and_text_sources_with_byte_lengths() {
    let root = Fixture::new();
    let stack = root.stack();
    let viewer = Viewer::new(&stack).unwrap();
    let page = request(&viewer, &format!("GET /{HOME}"), ADDRESS);
    assert_eq!(page, request(&viewer, "GET /", ADDRESS));
    assert!(page.contains("Content-Type: text/html"));
    assert!(page.contains("Cache-Control: no-store"));
    assert!(page.contains("zeta/design-rules/a b.md"));
    let get = request(&viewer, "GET /zeta/design-rules/a%20b.md?live", ADDRESS);
    assert!(get.contains("Content-Type: text/plain"));
    assert!(get.contains("Content-Length: 8\r\n"));
    assert_eq!(
        get.strip_suffix("text ✓").unwrap(),
        request(&viewer, "HEAD /zeta/design-rules/a%20b.md", ADDRESS)
    );
    root.write("zeta/z.txt", "updated");
    assert!(request(&viewer, "GET /zeta/z.txt", ADDRESS).ends_with("updated"));
}

#[test]
fn denies_directory_listing_hidden_files_and_unknown_paths() {
    let root = Fixture::new();
    let stack = root.stack();
    let viewer = Viewer::new(&stack).unwrap();
    root.write("zeta/new.txt", "unknown");
    for path in [
        "/zeta/",
        "/zeta",
        "/zeta/new.txt",
        "/zeta/%",
        "/zeta/../alpha/.hidden",
        "/alpha/%2ehidden",
        "/_cross_target/folder-structures/repo.toml",
        "/_blueprints/structures/sample-project.md",
    ] {
        assert!(request(&viewer, &format!("GET {path}"), ADDRESS).starts_with("HTTP/1.1 404"));
    }
    assert!(request(&viewer, "POST /", ADDRESS).starts_with("HTTP/1.1 404"));
    assert!(request(&viewer, "GET /", "unrelated.test").starts_with("HTTP/1.1 404"));
}

#[cfg(unix)]
#[test]
fn rechecks_live_files_on_every_read() {
    let root = Fixture::new();
    let stack = root.stack();
    let viewer = Viewer::new(&stack).unwrap();
    let source = root.0.join("zeta/a.txt");
    std::fs::remove_file(&source).unwrap();
    std::os::unix::fs::symlink(root.0.join("alpha/.hidden"), source).unwrap();
    let reply = request(&viewer, "GET /zeta/a.txt", ADDRESS);
    assert!(reply.starts_with("HTTP/1.1 404"));
    assert!(!reply.contains("hidden"));
}
