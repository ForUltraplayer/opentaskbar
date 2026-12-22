//! Strict, updater-only URL policy. Signed CDN query strings are never logged or cached.

use super::{REPOSITORY, ReleaseChannel, Version, valid_tag};

const CDN_HOST: &str = "release-assets.githubusercontent.com";
pub(super) const MAX_REDIRECTS: usize = 3;

pub(super) struct AssetUrl<'a> {
    pub host: &'a str,
    pub path: &'a str,
}

fn https_url(url: &str) -> Option<AssetUrl<'_>> {
    if url.len() > 8192
        || !url.bytes().all(|b| (0x21..=0x7e).contains(&b))
        || url.contains(['\\', '#'])
    {
        return None;
    }
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    if host.is_empty() || host.contains(['@', ':', '%']) {
        return None;
    }
    let path = &url[url.len() - path.len() - 1..];
    let resource = path.split('?').next()?;
    if resource.contains('%') || resource.split('/').any(|part| matches!(part, "." | "..")) {
        return None;
    }
    Some(AssetUrl { host, path })
}

/// Bind the initial GitHub URL to the selected release, channel and machine architecture.
pub(super) fn initial_url<'a>(
    url: &'a str,
    tag: &str,
    version: Version,
    current: Version,
    arch: &str,
) -> Option<AssetUrl<'a>> {
    if !valid_tag(tag)
        || Version::parse(tag)? != version
        || (current.channel == ReleaseChannel::Stable && version.channel != ReleaseChannel::Stable)
        || (!super::same_base_commits(version, current) && version.cmp_key() < current.cmp_key())
        || !matches!(arch, "x64" | "x86")
    {
        return None;
    }
    let parsed = https_url(url)?;
    if parsed.host != "github.com" {
        return None;
    }
    let prefix = format!("/{REPOSITORY}/releases/download/{tag}/");
    let name = parsed.path.strip_prefix(&prefix)?;
    if name != format!("OpenTaskbar-{arch}.exe")
        && name != format!("OpenTaskbar-{tag}-win-{arch}.exe")
    {
        return None;
    }
    Some(parsed)
}

/// GitHub issues a signed URL on this exact CDN host. Each further hop is checked again.
pub(super) fn redirect_url(url: &str) -> Option<AssetUrl<'_>> {
    let parsed = https_url(url)?;
    let resource = parsed.path.split('?').next()?;
    if parsed.host != CDN_HOST
        || !resource.starts_with("/github-production-release-asset/")
        || resource.len() <= "/github-production-release-asset/".len()
    {
        return None;
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "v1.2.3-stable";
    const URL: &str =
        "https://github.com/alztrk/opentaskbar/releases/download/v1.2.3-stable/OpenTaskbar-x64.exe";

    fn initial(url: &str) -> bool {
        let version = Version::parse(TAG).unwrap();
        initial_url(url, TAG, version, version, "x64").is_some()
    }

    #[test]
    fn binds_repository_tag_architecture_and_channel() {
        assert!(initial(URL));
        assert!(initial(&URL.replace(
            "OpenTaskbar-x64.exe",
            "OpenTaskbar-v1.2.3-stable-win-x64.exe"
        )));
        for url in [
            URL.replace("https:", "http:"),
            URL.replace("github.com", "github.com.evil.example"),
            URL.replace("github.com", "user@github.com"),
            URL.replace("github.com", "github.com:443"),
            URL.replace("opentaskbar/", "other/"),
            URL.replace("v1.2.3-stable/", "v1.2.4-stable/"),
            URL.replace("x64.exe", "x86.exe"),
            format!("{URL}?download=1"),
            format!("{URL}#fragment"),
            URL.replace("OpenTaskbar", "%2e%2e"),
        ] {
            assert!(!initial(&url));
        }
        let dev = Version::parse("v1.2.3-dev").unwrap();
        assert!(initial_url(URL, TAG, dev, dev, "x64").is_none());
        let dev_url = URL.replace(TAG, "v1.2.3-dev");
        assert!(
            initial_url(
                &dev_url,
                "v1.2.3-dev",
                dev,
                Version::parse(TAG).unwrap(),
                "x64"
            )
            .is_none()
        );
        // Same-channel numeric downgrade must be rejected at the transport boundary.
        let older = Version::parse("v1.2.2-stable").unwrap();
        let older_url = URL.replace(TAG, "v1.2.2-stable");
        assert!(
            initial_url(
                &older_url,
                "v1.2.2-stable",
                older,
                Version::parse(TAG).unwrap(),
                "x64"
            )
            .is_none()
        );
        // Same-base commit builds are ordered by publication time, never SHA hex value.
        let commit_lo = Version::parse("v1.2.3-00000001").unwrap();
        let commit_hi = Version::parse("v1.2.3-ffffffff").unwrap();
        let commit_lo_url = URL
            .replace(TAG, "v1.2.3-00000001")
            .replace("v1.2.3-stable", "v1.2.3-00000001");
        assert!(
            initial_url(
                &commit_lo_url,
                "v1.2.3-00000001",
                commit_lo,
                commit_hi,
                "x64"
            )
            .is_some()
        );
    }

    #[test]
    fn redirects_require_the_exact_https_asset_cdn() {
        let url = "https://release-assets.githubusercontent.com/github-production-release-asset/1/abc?sig=a%2Fb";
        assert!(redirect_url(url).is_some());
        for bad in [
            url.replace("https:", "http:"),
            url.replace(".com/", ".com.evil.example/"),
            url.replace(".com/", ".com:443/"),
            url.replace("https://", "https://user@"),
            url.replace("/1/", "/../"),
            url.replace("/1/", "/%2e%2e/"),
            format!("{url}\r\nLocation: https://evil.example"),
        ] {
            assert!(redirect_url(&bad).is_none());
        }
    }
}
