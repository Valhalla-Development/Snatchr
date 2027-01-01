//! Check the initial URL before starting a network extraction. Extractor
//! redirects and CDN requests still need deployment-level egress controls.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && matches!(b, 18 | 19))
        || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99))))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let [a, b, ..] = ip.segments();
    // Global unicast, excluding documentation, tunneling and special allocations.
    (0x2000..0x4000).contains(&a)
        && !(a == 0x2001 && (b <= 0x01ff || b == 0x0db8))
        && a != 0x2002
        && (a & 0xfff0) != 0x3ff0
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

/// Reject ambiguous inputs before they reach a subprocess. Pass the parsed
/// serialization on to the extractor so it sees the same authority we checked.
pub(crate) fn media_url(input: &str, allow_private: bool) -> Option<Url> {
    if input.len() > 16_384
        || !input
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.starts_with('/'))
        || input.contains('\\')
        || input.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
    {
        return None;
    }
    let allowed = match url.host()? {
        Host::Ipv4(ip) => public_v4(ip),
        Host::Ipv6(ip) => public_v6(ip),
        Host::Domain(host) => {
            let host = host.trim_end_matches('.');
            !host.is_empty()
                && host != "localhost"
                && !host.ends_with(".localhost")
                && !host.ends_with(".local")
        }
    };
    (allow_private || allowed).then_some(url)
}

pub(crate) async fn check_destination(
    input: &str,
    allow_private: bool,
) -> Result<(), &'static str> {
    let url = media_url(input, allow_private).ok_or("Unsupported or invalid video URL")?;
    if !allow_private && let Some(domain) = url.domain() {
        let mut addresses =
            tokio::net::lookup_host((domain, url.port_or_known_default().unwrap_or(443)))
                .await
                .map_err(|_| "Could not resolve the media host")?
                .peekable();
        if addresses.peek().is_none() || !addresses.all(|addr| is_public(addr.ip())) {
            return Err("The media host must resolve to public addresses");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unambiguous_web_urls_are_accepted() {
        for input in [
            "",
            "file:///media",
            "https:example.org",
            "https:///example.org",
            "http://user@example.org",
            "https://example.org:0",
            "http://example.org/\n",
            "https://example.org\\media",
        ] {
            assert!(media_url(input, true).is_none(), "{input:?}");
        }
        assert!(media_url("https://example.org/path?media=1", false).is_some());
    }

    #[test]
    fn private_and_special_addresses_require_an_explicit_opt_in() {
        for host in [
            "localhost.",
            "media.localhost",
            "127.1",
            "0x7f000001",
            "10.1.1.1",
            "169.254.1.1",
            "192.168.0.1",
            "100.64.3.2",
            "[::]",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "[fd00::2]",
            "[fe80::1]",
            "[2001:db8::1]",
        ] {
            let url = format!("http://{host}:8080/test");
            assert!(media_url(&url, false).is_none(), "{host}");
            assert!(media_url(&url, true).is_some(), "{host}");
        }
        assert!(media_url("https://[2606:4700:4700::1111]/", false).is_some());
    }
}
