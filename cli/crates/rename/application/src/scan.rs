use rename_domain::{Identity, build_file, generated};
use std::fmt::{self, Write};

/// Keep a complete UTF-8 prefix plus the first character crossing the host
/// limit. The supervisor can still detect truncation from the byte count.
struct Prefix<'a> {
    text: &'a mut String,
    limit: usize,
}
impl Write for Prefix<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.text.len() <= self.limit {
            let room = self.limit - self.text.len() + 1;
            let mut end = room.min(s.len());
            while !s.is_char_boundary(end) {
                end += 1;
            }
            self.text.push_str(&s[..end]);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Report {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Line<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub previous: &'a str,
    pub previous_nonblank: &'a str,
    pub build: bool,
    pub xcodebuild: bool,
}

#[derive(Default)]
struct Hits {
    rejected: String,
    debug: String,
}

pub struct Scan<'a> {
    id: &'a Identity,
    values: Vec<String>,
    hits: Vec<Hits>,
    debug: bool,
    total: usize,
    binary: usize,
    limit: usize,
}

impl<'a> Scan<'a> {
    pub fn new(id: &'a Identity, debug: bool, limit: usize) -> Self {
        let values = id.values();
        let hits = values.iter().map(|_| Hits::default()).collect();
        Self {
            id,
            values,
            hits,
            debug,
            total: 0,
            binary: 0,
            limit,
        }
    }

    pub fn file(
        &mut self,
        path: &str,
        executable: bool,
        bytes: &[u8],
        mask: impl FnOnce(&str) -> Option<String>,
        allowed: impl Fn(&Line<'_>, &str) -> bool,
    ) {
        if generated(self.id, path, bytes) {
            return;
        }
        if bytes[..bytes.len().min(8192)].contains(&0) {
            self.binary += 1;
            return;
        }
        let source = String::from_utf8_lossy(bytes);
        let masked = mask(&source);
        let mut lines = masked.as_deref().unwrap_or(&source).split('\n');
        let build = build_file(path, executable);
        let shown = path.replace('\n', "\\n");
        let (mut previous, mut previous_nonblank, mut continued) = ("", "", false);
        for (index, raw) in source.split_terminator('\n').enumerate() {
            let text = lines.next().unwrap_or(raw);
            let lower = raw.to_ascii_lowercase();
            let xcodebuild = build && (continued || lower.contains("xcodebuild"));
            if !raw.contains("hachi:identity-literal") {
                let line = Line {
                    path,
                    text,
                    previous,
                    previous_nonblank,
                    build,
                    xcodebuild,
                };
                for (key, hit) in self.values.iter().zip(&mut self.hits) {
                    if !lower.contains(key) {
                        continue;
                    }
                    let ok = allowed(&line, key);
                    if self.debug {
                        let decision = if ok { "allowed" } else { "rejected" };
                        writeln!(
                            Prefix {
                                text: &mut hit.debug,
                                limit: self.limit
                            },
                            "{decision} {shown}:{}",
                            index + 1
                        )
                        .unwrap();
                    }
                    if !ok {
                        self.total += 1;
                        writeln!(
                            Prefix {
                                text: &mut hit.rejected,
                                limit: self.limit
                            },
                            "{shown}:{}:{raw}",
                            index + 1
                        )
                        .unwrap();
                    }
                }
            }
            continued = xcodebuild && raw.trim_end().ends_with('\\');
            previous = raw;
            if !raw.trim().is_empty() {
                previous_nonblank = raw;
            }
        }
    }

    pub fn finish(self) -> Report {
        let mut stdout = String::new();
        let mut stderr = String::new();
        for hit in self.hits {
            Prefix {
                text: &mut stdout,
                limit: self.limit,
            }
            .write_str(&hit.rejected)
            .unwrap();
            Prefix {
                text: &mut stderr,
                limit: self.limit,
            }
            .write_str(&hit.debug)
            .unwrap();
        }
        for output in [&mut stdout, &mut stderr] {
            if output.len() > self.limit {
                output.push_str("\nrename-check: output truncated\n");
            }
        }
        if self.binary > 0 {
            writeln!(stderr,"rename-check: warning: {} tracked file(s) with a NUL byte in the first 8 KiB left out of the content scan",self.binary).unwrap();
        }
        if self.total > 0 {
            writeln!(
                stdout,
                "rename-check: {} occurrence(s) outside the derived-identifier positions",
                self.total
            )
            .unwrap();
        } else {
            stdout.push_str("rename-check: OK\n");
        }
        Report {
            code: i32::from(self.total > 0),
            stdout,
            stderr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        Identity::from_fields(|field| {
            match field {
                "name" | "env_prefix" | "c_prefix" => "acme",
                "display_name" => "Acme Labs",
                _ => "",
            }
            .to_string()
        })
        .unwrap()
    }

    #[test]
    fn groups_hits_by_field_and_counts_binary_files() {
        let id = identity();
        let mut scan = Scan::new(&id, true, 8192);
        for (path, text) in [
            ("a\nb", "Acme Labs\nAcme # hachi:identity-literal\n"),
            ("binary", "Acme\0"),
            ("z", "ACME\n"),
        ] {
            scan.file(path, false, text.as_bytes(), |_| None, |_, _| false);
        }
        let report = scan.finish();
        assert_eq!(report.code, 1);
        assert_eq!(
            report.stdout,
            "a\\nb:1:Acme Labs\nz:1:ACME\na\\nb:1:Acme Labs\nrename-check: 3 occurrence(s) outside the derived-identifier positions\n"
        );
        assert!(report.stderr.contains("warning: 1 tracked file(s)"));
        assert_eq!(report.stderr.matches("rejected ").count(), 3);
    }

    #[test]
    fn bounded_reports_keep_full_counts_and_utf8() {
        let id = identity();
        let mut scan = Scan::new(&id, true, 8);
        scan.file(
            "x",
            false,
            "Acme裏\n".repeat(500).as_bytes(),
            |_| None,
            |_, _| false,
        );
        let report = scan.finish();
        assert_eq!(report.code, 1);
        assert!(report.stdout.starts_with("x:1:Acme裏"));
        assert!(report.stdout.contains("output truncated"));
        assert!(report.stderr.contains("output truncated"));
        assert!(report.stdout.contains("500 occurrence(s)"));
        assert!(report.stdout.len() < 150);
    }
}
