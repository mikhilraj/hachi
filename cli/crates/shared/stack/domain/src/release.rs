/// Extract `## Upgrading from ...` sections from `STACK.md` covering `old_version` -> `new_version`.
///
/// Each endpoint counts as a version only when it is a release tag (`v0.9.0`, see
/// [`parse_release_tag`]) or a canonical numeric version as `STACK.md` declares one (`0.9.0`); a
/// commit ID or branch name leaves it unknown. An unknown endpoint cannot narrow the range, so
/// every section the other endpoint does not rule out is returned: omitting a migration step is
/// worse than listing one that no longer applies.
pub fn extract_upgrade_notes(stack_md: &str, old_version: &str, new_version: &str) -> Vec<String> {
    let version = |label: &str| parse_release_tag(label).or_else(|| parse_numeric_version(label));
    upgrade_notes_between(stack_md, version(old_version), version(new_version))
}

/// The `## Upgrading from ...` sections of `stack_md` between two possibly unknown versions.
///
/// An unknown old version is bounded by nothing below, an unknown new version by nothing above.
pub fn upgrade_notes_between(
    stack_md: &str,
    old: Option<SemVer>,
    new: Option<SemVer>,
) -> Vec<String> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_body = String::new();

    for line in stack_md.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some(hdr) = current_header.take() {
                sections.push((hdr, current_body.trim_end().to_string()));
                current_body.clear();
            }
            if let Some(from_ver) = rest.strip_prefix("Upgrading from ") {
                current_header = Some(from_ver.trim().to_string());
                current_body.push_str(line);
                current_body.push('\n');
            }
        } else if current_header.is_some() {
            current_body.push_str(line);
            current_body.push('\n');
        }
    }
    if let Some(hdr) = current_header.take() {
        sections.push((hdr, current_body.trim_end().to_string()));
    }

    let parsed_sections: Vec<(Option<HeadingVersion>, &str)> = sections
        .iter()
        .map(|(from_ver, body)| (parse_heading_version(from_ver), body.as_str()))
        .collect();
    let headings: Vec<HeadingVersion> = parsed_sections.iter().filter_map(|(v, _)| *v).collect();
    let before_new =
        |heading: HeadingVersion| new.is_none_or(|new_v| heading.strictly_before(new_v));
    let fallback_patch = old.and_then(|old_v| fallback_patch(&headings, old_v, new));
    // A heading that names no version is listed only when an endpoint is unknown too.
    let any_unknown = old.is_none() || new.is_none();

    parsed_sections
        .iter()
        .filter(|(section, _)| match section {
            Some(heading) => {
                old.is_none_or(|old_v| heading.matches_or_after(old_v, fallback_patch))
                    && before_new(*heading)
            }
            None => any_unknown,
        })
        .map(|(_, body)| (*body).to_string())
        .collect()
}

/// The patch heading that stands in for `old`'s missing one when the upgrade leaves `old`'s minor
/// series (an unknown `new` may).
///
/// Upgrading from a patch (e.g. 0.8.1) that has no exact, later or wildcard heading in its minor
/// series falls back ONLY to the highest patch heading below it in that series (e.g. 0.8.0),
/// never pulling in stale earlier patch headings when a newer patch heading (e.g. 0.6.2) exists.
fn fallback_patch(headings: &[HeadingVersion], old: SemVer, new: Option<SemVer>) -> Option<u32> {
    let leaves_series = new.is_none_or(|new_v| (new_v.major, new_v.minor) > (old.major, old.minor));
    if !leaves_series {
        return None;
    }
    let in_series = |heading: &&HeadingVersion| {
        heading.major == old.major
            && heading.minor == old.minor
            && new.is_none_or(|new_v| heading.strictly_before(new_v))
    };
    if headings
        .iter()
        .filter(in_series)
        .any(|heading| heading.patch.is_none_or(|patch| patch >= old.patch))
    {
        return None;
    }
    headings
        .iter()
        .filter(in_series)
        .filter_map(|heading| heading.patch.filter(|&patch| patch < old.patch))
        .max()
}

/// A complete release version `MAJOR.MINOR.PATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemVer {
    major: u32,
    minor: u32,
    patch: u32,
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The version a pin's git ref names, inferred only from a strict release tag:
/// `vMAJOR.MINOR.PATCH` (see [`parse_numeric_version`]) and nothing more.
///
/// A branch or tag without the `v` (`2026.12.07`), with a leading zero (`v2026.12.07`) or with
/// anything around the numbers (`2026.12-maintenance`, `v0.9.0-rc1`), and a commit ID, name no
/// version.
pub fn parse_release_tag(label: &str) -> Option<SemVer> {
    label.strip_prefix('v').and_then(parse_numeric_version)
}

pub fn is_release_tag(label: &str) -> bool {
    parse_release_tag(label).is_some()
}

/// A canonical numeric version, `MAJOR.MINOR.PATCH`, as `STACK.md` declares one: three decimal
/// numbers without a sign or a leading zero (`0` itself excepted).
pub fn parse_numeric_version(text: &str) -> Option<SemVer> {
    let mut numbers = text.split('.').map(|part| {
        let canonical = !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        if canonical {
            part.parse::<u32>().ok()
        } else {
            None
        }
    });
    match (
        numbers.next(),
        numbers.next(),
        numbers.next(),
        numbers.next(),
    ) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) => Some(SemVer {
            major,
            minor,
            patch,
        }),
        _ => None,
    }
}

/// The version of an `## Upgrading from <version>` heading; `x` as the patch (`0.4.x`) covers
/// every patch of that minor series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeadingVersion {
    major: u32,
    minor: u32,
    patch: Option<u32>,
}

impl HeadingVersion {
    fn matches_or_after(self, old: SemVer, fallback_patch: Option<u32>) -> bool {
        if self.major != old.major {
            return self.major > old.major;
        }
        if self.minor != old.minor {
            return self.minor > old.minor;
        }
        self.patch
            .is_none_or(|sp| sp >= old.patch || fallback_patch == Some(sp))
    }

    fn strictly_before(self, target: SemVer) -> bool {
        if self.major != target.major {
            return self.major < target.major;
        }
        if self.minor != target.minor {
            return self.minor < target.minor;
        }
        self.patch.is_some_and(|sp| sp < target.patch)
    }
}

fn parse_heading_version(raw: &str) -> Option<HeadingVersion> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'x' || c == 'X'))
        .next()?;
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let major = parts[0].parse::<u32>().ok()?;
    let minor = parts[1].parse::<u32>().ok()?;
    let patch = if parts.len() >= 3 {
        if parts[2].eq_ignore_ascii_case("x") {
            None
        } else {
            Some(parts[2].parse::<u32>().ok()?)
        }
    } else {
        Some(0)
    };
    Some(HeadingVersion {
        major,
        minor,
        patch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u32, minor: u32, patch: u32) -> Option<SemVer> {
        Some(SemVer {
            major,
            minor,
            patch,
        })
    }

    #[test]
    fn only_a_strict_release_tag_names_a_pins_version() {
        assert_eq!(parse_release_tag("v0.9.0"), v(0, 9, 0));
        assert_eq!(parse_release_tag("v0.10.2"), v(0, 10, 2));
        assert_eq!(parse_release_tag("v10.0.0"), v(10, 0, 0));
        for not_a_release in [
            "2026.12.07",
            "v2026.12.07",
            "v01.2.3",
            "1.2.3",
            "V0.10.2",
            "2026.12-maintenance",
            "2026.12",
            "v0.9",
            "v0.9.0-rc1",
            "v0.9.0.1",
            "0.9.x",
            "release-0.9.0",
            "main",
            "9e00638d04a867ea7a223d7266542eff1e5e1d8b",
            "",
            "v",
            "v+1.2.3",
            "v1..3",
        ] {
            assert_eq!(parse_release_tag(not_a_release), None, "{not_a_release}");
        }
    }

    #[test]
    fn stack_md_versions_are_canonical_numbers() {
        assert_eq!(parse_numeric_version("0.10.0"), v(0, 10, 0));
        for bad in [
            "v0.10.0", "0.10", "00.1.0", "0.010.0", "0.1.0.0", "0.1.x", "+1.2.3", "1.2.3 ",
        ] {
            assert_eq!(parse_numeric_version(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_branch_named_like_a_version_or_a_date_leaves_the_range_open() {
        let md = "## Upgrading from 0.6.0\n\nSix.\n\n## Upgrading from 0.7.0\n\nSeven.\n";
        for branch in ["2026.12-maintenance", "2026.12.07"] {
            // Read as 2026.12.0 or 2026.12.7 the branch would rule out every section.
            let notes =
                upgrade_notes_between(md, parse_release_tag(branch), parse_release_tag("v0.8.0"));
            assert_eq!(notes.len(), 2, "{branch}: {notes:?}");
        }
    }

    #[test]
    fn an_unknown_destination_keeps_the_preceding_patch_fallback() {
        let md = "## Upgrading from 0.6.2\n\nSix-two.\n\n## Upgrading from 0.8.0\n\nEight.\n";
        let from = v(0, 8, 1);
        let known = upgrade_notes_between(md, from, v(0, 10, 0));
        let unknown = upgrade_notes_between(md, from, None);
        assert_eq!(known, unknown);
        assert_eq!(unknown.len(), 1, "{unknown:?}");
        assert!(unknown[0].contains("Eight."));
        // Within the old version's own series no earlier patch heading applies.
        assert!(upgrade_notes_between(md, from, v(0, 8, 2)).is_empty());
    }
}
