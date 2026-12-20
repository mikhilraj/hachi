//! Shared project identity fields used by configuration and repository gates.
/// Return the host spelling without credentials, port, query or path.
pub fn host(value: &str) -> &str {
    let url = value.split_once("://").map_or(value, |(_, rest)| rest);
    let authority = url.split(['/', '?', '#']).next().unwrap_or("");
    let address = authority.rsplit('@').next().unwrap_or("").trim();
    if let Some((ip, _)) = address.strip_prefix('[').and_then(|s| s.split_once(']')) {
        ip
    } else {
        address.split(':').next().unwrap_or("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_hosts_participate_in_the_scan() {
        assert_eq!(
            host(" \nhttps://user@example.org:443/q#name"),
            "example.org"
        );
        assert_eq!(host("https://[::1]:8080?q"), "::1");
        assert_eq!(host("https://example.org\n "), "example.org");
    }
}
