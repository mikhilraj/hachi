/// Embed the same audited implementation in a self-contained Rust binary.
/// The caller owns the surrounding verifier and its pinned Cargo manifest.
pub fn render_verifier(template: &str) -> String {
    let mut source = String::from(template.trim_end());
    source.push_str("\n\nmod archive {\n");
    for line in include_str!("portable.rs").lines() {
        if !line.is_empty() {
            source.push_str("    ");
            source.push_str(line);
        }
        source.push('\n');
    }
    source.push_str("}\n");
    source
}
