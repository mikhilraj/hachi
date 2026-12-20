//! Upgrade choices independent of Git, advisory locks and the manifest format.
use crate::resolution::CacheAccess;
use shared_kernel_domain::error::Result;
use shared_stack_domain::{
    pin::pinned_commit_id,
    release::{SemVer, parse_release_tag},
};

/// A strict tag is authoritative, even when an old release has a stale header.
/// A cached tree can identify a branch as it was pinned. On a miss only immutable
/// commit IDs can safely be fetched. A readable tree without a version stays unknown.
pub fn previous_version(
    reference: &str,
    offline: bool,
    mut lookup: impl FnMut(CacheAccess) -> Result<Option<SemVer>>,
) -> Option<SemVer> {
    if let Some(tag) = parse_release_tag(reference) {
        return Some(tag);
    }
    match lookup(CacheAccess::Offline) {
        Ok(version) => version,
        Err(_) if !offline && pinned_commit_id(reference).is_some() => {
            lookup(CacheAccess::Normal).ok().flatten()
        }
        Err(_) => None,
    }
}

/// Keep digest pinning once selected. Only the newly verified digest is publishable.
pub fn published_digest(
    previous: Option<&str>,
    requested: Option<&str>,
    verified: &str,
) -> Option<String> {
    previous.or(requested).map(|_| verified.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use CacheAccess::{Normal, Offline};
    use shared_kernel_domain::error::HachiError;

    #[test]
    fn a_release_tag_does_not_open_the_cache() {
        assert_eq!(
            previous_version("v1.2.3", false, |_| panic!("unexpected lookup")),
            parse_release_tag("v1.2.3")
        );
    }

    #[test]
    fn only_an_online_immutable_miss_can_fetch() {
        let id = "a".repeat(40);
        for (reference, offline, expected) in [
            ("main", false, vec![Offline]),
            ("v2.0.0-rc", false, vec![Offline]),
            (&id, true, vec![Offline]),
            (&id, false, vec![Offline, Normal]),
        ] {
            let mut calls = Vec::new();
            let got = previous_version(reference, offline, |access| {
                calls.push(access);
                if access == Normal {
                    Ok(parse_release_tag("v2.0.0"))
                } else {
                    Err(HachiError::NotFound("cache".into()))
                }
            });
            assert_eq!(calls, expected);
            assert_eq!(got.is_some(), expected.contains(&Normal));
        }
    }

    #[test]
    fn opening_a_cached_entry_is_final_even_if_its_version_is_unknown() {
        for version in [None, parse_release_tag("v1.2.3")] {
            let got = previous_version(&"c".repeat(64), false, |access| {
                assert_eq!(access, Offline);
                Ok(version)
            });
            assert_eq!(got, version);
        }
    }

    #[test]
    fn pinned_repositories_keep_the_verified_digest() {
        for previous in [None, Some("prior")] {
            for requested in [None, Some("expected")] {
                let got = published_digest(previous, requested, "new");
                let expected = if previous.is_none() && requested.is_none() {
                    None
                } else {
                    Some("new")
                };
                assert_eq!(got.as_deref(), expected);
            }
        }
    }
}
