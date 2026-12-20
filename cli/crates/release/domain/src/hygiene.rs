//! Distribution notices and README checks on the cleaned product.
pub struct Warning {
    pub code: &'static str,
    pub path: &'static str,
    pub line: Option<usize>,
    pub message: &'static str,
}

#[derive(Default)]
pub struct Documents {
    license_text: Option<String>,
    notice_text: Option<String>,
    readme_text: Option<String>,
}

impl Documents {
    pub fn record(&mut self, path: &str, bytes: &[u8]) {
        match path {
            "LICENSE" => self.license_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            "NOTICE" => self.notice_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            "README.md" => self.readme_text = std::str::from_utf8(bytes).ok().map(str::to_owned),
            _ => {}
        }
    }

    pub fn warnings(&self) -> Vec<Warning> {
        let mut warnings = Vec::new();
        let is_apache = self
            .license_text
            .as_deref()
            .is_some_and(|text| text.contains("Apache License"));
        if is_apache {
            match self.notice_text.as_deref() {
                None => warnings.push(Warning {
                    code: "apache_missing_notice",
                    path: "NOTICE",
                    line: None,
                    message: "Apache-2.0 repository is missing a root NOTICE file.",
                }),
                Some(notice) => {
                    if !notice.contains("Apache License") || !notice.contains("4(d)") {
                        warnings.push(Warning {
                            code: "notice_missing_attribution",
                            path: "NOTICE",
                            line: None,
                            message: "NOTICE file should include Apache License 2.0 §4(b)/(c)/(d) derivative attribution.",
                        });
                    }
                }
            }
            if let Some(readme) = self.readme_text.as_deref()
                && !readme.contains("NOTICE")
            {
                warnings.push(Warning {
                    code: "readme_missing_notice_link",
                    path: "README.md",
                    line: None,
                    message: "Apache-2.0 README.md should link NOTICE in its License & Attribution section.",
                });
            }
        }
        if let Some(readme) = self.readme_text.as_deref() {
            if readme.contains("is a modular, contract-driven codebase") {
                warnings.push(Warning {
                    code: "readme_generic_boilerplate",
                    path: "README.md",
                    line: None,
                    message: "README.md contains generic scaffold filler; replace with concrete product copy.",
                });
            }
            let h2_count = readme
                .lines()
                .filter(|line| line.starts_with("## "))
                .count();
            let has_divider = readme.lines().any(|line| line.trim() == "---");
            if h2_count >= 3 && !has_divider {
                warnings.push(Warning {
                    code: "readme_missing_dividers",
                    path: "README.md",
                    line: None,
                    message: "README.md has multiple sections without horizontal dividers (---) for visual separation.",
                });
            }
            let has_visual =
                readme.contains("```mermaid") || readme.contains("\n| ") || readme.contains("> [!");
            if h2_count >= 3 && !has_visual {
                warnings.push(Warning {
                    code: "readme_missing_visuals",
                    path: "README.md",
                    line: None,
                    message: "README.md should use GFM visuals (Mermaid diagram, Markdown table, or GitHub alert callout) to break up text.",
                });
            }
            let has_alert = readme.contains("> [!");
            if h2_count >= 3 && !has_alert {
                warnings.push(Warning {
                    code: "readme_missing_callout",
                    path: "README.md",
                    line: None,
                    message: "README.md should include at least one GitHub callout alert (> [!IMPORTANT] or > [!NOTE]) highlighting key invariants.",
                });
            }
            let emoji_bullets = readme
                .lines()
                .filter(|line| {
                    let t = line.trim_start();
                    t.starts_with("- ")
                        && t[2..].chars().next().is_some_and(|c| c as u32 >= 0x1F300)
                })
                .count();
            if emoji_bullets >= 3 {
                warnings.push(Warning {
                    code: "readme_emoji_bullet_spam",
                    path: "README.md",
                    line: None,
                    message: "Avoid emoji-spammed bullets; use bold-lead em-dash bullets ('- **Label** — detail.') and restrained geometric glyphs.",
                });
            }
            let mut in_fence = false;
            let mut prose_run = 0usize;
            let mut run_start = 0usize;
            for (idx, line) in readme.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("```") {
                    in_fence = !in_fence;
                    prose_run = 0;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let is_prose = !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && !trimmed.starts_with('-')
                    && !trimmed.starts_with('*')
                    && !trimmed.starts_with('|')
                    && !trimmed.starts_with('>')
                    && !trimmed.starts_with('<')
                    && !trimmed.starts_with('[')
                    && !trimmed.chars().next().is_some_and(|c| c.is_ascii_digit());
                if is_prose {
                    if prose_run == 0 {
                        run_start = idx + 1;
                    }
                    prose_run += 1;
                    if prose_run == 7 {
                        warnings.push(Warning {
                            code: "readme_wall_of_text",
                            path: "README.md",
                            line: Some(run_start),
                            message: "README.md has a dense paragraph (> 6 consecutive lines); split into shorter paragraphs, bullets, or tables.",
                        });
                    }
                } else {
                    prose_run = 0;
                }
            }
        }

        warnings
    }
}
