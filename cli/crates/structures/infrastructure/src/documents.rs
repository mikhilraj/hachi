//! Render all pages from one immutable inventory. Substitutions run once,
//! so a name or blueprint excerpt cannot introduce another template slot.
use shared_serialization_infrastructure::serde_json;
use std::fmt::Write;
use structures_application::generate::Result;
use structures_domain::maps::{Folder, PARTS, Page, Snapshot, Target};

fn fill(template: &str, fields: &[(&str, String)]) -> String {
    let mut text = String::new();
    for (index, part) in template.split("@@").enumerate() {
        if index % 2 == 0 {
            text.push_str(part);
        } else {
            let (_, value) = fields
                .iter()
                .find(|(key, _)| *key == part)
                .expect("static template slot");
            text.push_str(value);
        }
    }
    text
}

fn branches(node: &Folder, prefix: &str, text: &mut String) {
    let count = node.children.len() + node.files.len();
    let branch = |idx: usize| {
        if idx + 1 == count {
            "└── "
        } else {
            "├── "
        }
    };
    for (i, (name, child)) in node.children.iter().enumerate() {
        writeln!(text, "{prefix}{}{name}/ ({} files)", branch(i), child.total).unwrap();
        branches(
            child,
            &format!("{prefix}{}", if i + 1 == count { "    " } else { "│   " }),
            text,
        );
    }
    for (i, name) in node.files.iter().enumerate() {
        writeln!(text, "{prefix}{}{name}", branch(i + node.children.len())).unwrap();
    }
}

pub fn markdown(target: &Target) -> Page {
    let id = &target.id;
    let total = target.tree.total;
    let [folders, rules, code, comments, compliance] = target.tree.counts();
    let mut text = format!(
        "# `{id}/` — file structure\n\nGenerated from the tree on disk. **{total} files**: folder-structures {folders}, design-rules {rules}, code-structures {code}, comment-structures {comments}, compliance {compliance}.\n\n```text\n{id}/ ({total} files)\n"
    );
    branches(&target.tree, "", &mut text);
    text.push_str("```\n");
    Page::new(format!("{id}.md"), text)
}

pub fn readme(view: &Snapshot) -> Page {
    let mut text = include_str!("../templates/readme.md").to_owned();
    for target in &view.targets {
        let id = &target.id;
        write!(text, "| [`{id}`]({id}.md) | {} |", target.tree.total).unwrap();
        for n in target.tree.counts() {
            write!(text, " {n} |").unwrap();
        }
        text.push('\n');
    }
    writeln!(
        text,
        "\n**{} files across the {} generated target folders.**",
        view.total(),
        view.targets.len()
    )
    .unwrap();
    for (title, note, tree) in [
        (
            "Planned repository layout",
            "From `stack/_blueprints/_cross_target.md` §2.1 — what the config generates into:",
            &view.planned,
        ),
        (
            "Sample generated project",
            "Module names from the phase-1 sets; file names from the element rules.",
            &view.sample,
        ),
        (
            "The Python worker's layout",
            "From `stack/_blueprints/python-worker.md` §2:",
            &view.worker,
        ),
    ] {
        writeln!(text, "\n## {title}\n\n{note}\n\n```text\n{tree}\n```").unwrap();
    }
    Page::new("README.md", text)
}

fn escape(name: &str) -> String {
    name.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn html_tree(node: &Folder, depth: usize, out: &mut String) {
    let state = if depth < 2 { " open" } else { "" };
    for (name, child) in &node.children {
        write!(out,r#"<li><details{state}><summary><span class="dir">{}/</span> <span class="badge">{}</span></summary><ul>"#,escape(name),child.total).unwrap();
        html_tree(child, depth + 1, out);
        out.push_str("</ul></details></li>");
    }
    if !node.files.is_empty() {
        out.push_str(r#"<li class="files">"#);
        for (i, name) in node.files.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write!(out, r#"<span class="file">{}</span>"#, escape(name)).unwrap();
        }
        out.push_str("</li>");
    }
}

pub fn index(view: &Snapshot) -> Page {
    let mut table = String::new();
    let mut sections = String::new();
    let mut totals = [0usize; 5];
    for target in &view.targets {
        let name = escape(&target.id);
        let total = target.tree.total;
        write!(
            table,
            r##"<tr><td><a href='#{name}'>{name}</a></td><td class='num'>{total}</td>"##
        )
        .unwrap();
        write!(
            sections,
            r#"
    <section id="{name}">
      <h2>{name} <span class="badge big">{total}</span></h2>
      <div class="cards">
        "#
        )
        .unwrap();
        for ((part, value), sum) in PARTS.iter().zip(target.tree.counts()).zip(&mut totals) {
            *sum += value;
            write!(
                sections,
                r#"<div class="card"><div class="n">{value}</div><div class="l">{part}</div></div>"#
            )
            .unwrap();
            write!(table, "<td class='num'>{value}</td>").unwrap();
        }
        table.push_str("</tr>");
        sections.push_str("\n      </div>\n      <ul class=\"tree\">");
        html_tree(&target.tree, 0, &mut sections);
        sections.push_str("</ul>\n    </section>");
    }
    let titles = PARTS
        .iter()
        .map(|s| {
            format!(
                r#"<th class="num">{}</th>"#,
                s.replace("-structures", "")
                    .replace("-test-prompts-for-llm-agent", "")
            )
        })
        .collect();
    let footer = totals
        .iter()
        .map(|n| format!(r#"<td class="num"><strong>{n}</strong></td>"#))
        .collect();
    let text = fill(
        include_str!("../templates/index.html"),
        &[
            ("targets", view.targets.len().to_string()),
            ("total", view.total().to_string()),
            ("design", totals[1].to_string()),
            ("code", totals[2].to_string()),
            ("comments", totals[3].to_string()),
            ("sample", escape(&view.sample)),
            ("titles", titles),
            ("table", table),
            ("totals", footer),
            ("sections", sections),
        ],
    );
    Page::new("index.html", text)
}

fn script_data(json: &str) -> String {
    // Prevent a path from closing an inline script. Keep non-ASCII paths as
    // JSON escapes, including pairs for supplementary Unicode characters.
    let mut encoded = String::with_capacity(json.len());
    for ch in json.chars() {
        if ch == '<' || !ch.is_ascii() || ch == '\u{7f}' {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(encoded, "\\u{unit:04x}").unwrap();
            }
        } else {
            encoded.push(ch);
        }
    }
    encoded
}

pub fn explorer(view: &Snapshot) -> Result<Page> {
    let paths = script_data(&serde_json::to_string_pretty(&view.manifest())?);
    let names = view
        .targets
        .iter()
        .map(|t| serde_json::to_string(&t.id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let targets = script_data(&format!("[{}]", names.join(", ")));
    Ok(Page::new(
        "explorer.html",
        fill(
            include_str!("../templates/explorer.html"),
            &[("manifest", paths), ("targets", targets)],
        ),
    ))
}
