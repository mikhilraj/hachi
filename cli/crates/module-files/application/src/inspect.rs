use module_files_domain::{Finding, Kind};

pub fn check<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    read: impl Fn(Kind, &str) -> Vec<Finding>,
) -> Vec<String> {
    let mut inputs: Vec<_> = files
        .into_iter()
        .filter_map(|(path, text)| Some((path, Kind::locate(path)?, text)))
        .collect();
    inputs.sort_by_key(|&(path, _, _)| path);
    let mut result = Vec::new();
    for (path, kind, body) in inputs {
        let source = body.strip_prefix('\u{feff}').unwrap_or(body);
        let normalized;
        let text = if source.contains('\r') {
            normalized = source.replace("\r\n", "\n").replace('\r', "\n");
            &normalized
        } else {
            source
        };
        for f in read(kind, text) {
            result.push(format!(
                "{}:{}: {}",
                path.replace('\n', "\\n"),
                f.line,
                f.message
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_reports_and_preserves_verbatim_paths() {
        let result = check(
            [
                ("z\nb/__init__.py", "\u{feff}a\r\nb\rc"),
                ("ignored.txt", "ignored"),
                ("a\\b/__init__.py", "a\nb\nc"),
            ],
            |kind, source| {
                assert_eq!(kind, Kind::Python);
                assert_eq!(source, "a\nb\nc");
                vec![Finding::new(3, "c")]
            },
        );
        assert_eq!(result, ["a\\b/__init__.py:3: c", "z\\nb/__init__.py:3: c"]);
    }
}
