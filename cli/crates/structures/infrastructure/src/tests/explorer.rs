//! Browser controls and loading races in the explorer.
use super::{Fixture, blueprints::stack_text};
use std::process::Command;
use structures_application::generate::Maps;

fn assert_controls(page: &str) {
    for needle in [
        "event.key === 'Enter' || event.key === ' '",
        "tabIndex = 0",
        r#"role="tree""#,
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
        "tree.addEventListener('keydown', treeKeydown)",
        "li.setAttribute('role', 'treeitem')",
        "li.appendChild(inner)",
        "li.setAttribute('aria-expanded'",
        "new AbortController()",
        "{ signal: controller.signal }",
    ] {
        assert!(page.contains(needle), "missing {needle}");
    }
    assert!(!page.contains("span.setAttribute('role', 'treeitem')"));
    assert_eq!(page.matches("if (request === loadRequest)").count(), 2);
}

#[test]
fn keyboard_controls_and_guards_survive_regeneration() {
    let root = Fixture::new();
    let stack = root.stack();
    let page = stack.explorer(&stack.snapshot().unwrap()).unwrap();
    assert_controls(&page.contents);
    assert_controls(&stack_text("_blueprints/structures/explorer.html"));
}

#[test]
fn newest_fetch_wins_when_node_is_installed() {
    let root = Fixture::new();
    let stack = root.stack();
    let page = stack.explorer(&stack.snapshot().unwrap()).unwrap();
    let script = page
        .contents
        .split_once("<script>")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    root.write("page.js", script);
    root.write("race.cjs", include_str!("race.cjs"));
    let result = Command::new("node")
        .args(["race.cjs", "page.js"])
        .current_dir(&root.0)
        .output();
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Node unavailable, skipping live browser-script test")
        }
        Err(e) => panic!("cannot run Node: {e}"),
        Ok(out) => assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}
