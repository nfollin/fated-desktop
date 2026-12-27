use url::Url;

pub const COMPANION_URL: &str = "https://fatedwilds.com";
const COMPANION_HOST: &str = "fatedwilds.com";
const STEAM_OPENID_HOSTS: [&str; 2] = ["steamcommunity.com", "login.steampowered.com"];
pub const INSTALLER_PATH: &str = "/downloads/TheFated-Setup.exe";
pub const INSTALLER_MSI_PATH: &str = "/downloads/TheFated-Setup.msi";
pub const GITHUB_HOST: &str = "github.com";
pub const GITHUB_RELEASE_PATH_PREFIX: &str = "/nfollin/fated-desktop/releases/download/";
const GITHUB_REDIRECT_HOSTS: [&str; 2] = [
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationDecision {
    AllowInApp,
    OpenExternal,
    Block,
}

fn has_clean_https_authority(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| !host.is_empty())
}

pub fn is_companion_origin(url: &Url) -> bool {
    has_clean_https_authority(url)
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(COMPANION_HOST))
}

pub fn is_steam_openid_origin(url: &Url) -> bool {
    has_clean_https_authority(url)
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            STEAM_OPENID_HOSTS
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        })
}

pub fn is_microphone_allowed(url: &Url) -> bool {
    is_companion_origin(url)
}

pub const OVERLAY_NOTICE_MAX_CHARS: usize = 160;

pub fn is_allowed_overlay_notice_kind(kind: &str) -> bool {
    matches!(
        kind,
        "clear"
            | "storage-countdown"
            | "storage-voucher"
            | "voice-required"
            | "mic-warning"
            | "info"
    )
}

fn is_bidi_override(c: char) -> bool {
    matches!(
        c,
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub fn sanitize_overlay_notice_text(raw: &str) -> String {
    let mut collapsed = String::with_capacity(raw.len().min(OVERLAY_NOTICE_MAX_CHARS));
    let mut pending_space = false;

    for c in raw.chars() {
        if is_bidi_override(c) {
            continue;
        }
        if c.is_whitespace() {
            if !collapsed.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if c.is_control() {
            continue;
        }
        if pending_space {
            collapsed.push(' ');
            pending_space = false;
        }
        collapsed.push(c);
    }

    collapsed
        .chars()
        .take(OVERLAY_NOTICE_MAX_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

pub fn classify_navigation(url: &Url) -> NavigationDecision {
    if !has_clean_https_authority(url) {
        return NavigationDecision::Block;
    }
    if is_companion_origin(url) || is_steam_openid_origin(url) {
        NavigationDecision::AllowInApp
    } else {
        NavigationDecision::OpenExternal
    }
}

pub fn parse_semver_triple(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw.trim().split('-').next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_semver(latest: &str, current: &str) -> bool {
    match (parse_semver_triple(latest), parse_semver_triple(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_allowed_installer_url(url: &Url) -> bool {
    if !has_clean_https_authority(url)
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    if is_companion_origin(url) {
        return url.path() == INSTALLER_PATH || url.path() == INSTALLER_MSI_PATH;
    }
    if url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case(GITHUB_HOST))
    {
        let Some(rest) = url.path().strip_prefix(GITHUB_RELEASE_PATH_PREFIX) else {
            return false;
        };
        let mut segments = rest.split('/');
        let (Some(tag), Some(asset), None) = (segments.next(), segments.next(), segments.next())
        else {
            return false;
        };
        if tag.is_empty()
            || asset.is_empty()
            || tag == "."
            || tag == ".."
            || asset == "."
            || asset == ".."
            || asset.contains('\\')
            || tag.contains('\\')
        {
            return false;
        }
        return asset.ends_with(".msi") || asset.ends_with(".exe");
    }
    false
}

pub fn is_allowed_github_redirect_url(url: &Url) -> bool {
    has_clean_https_authority(url)
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            GITHUB_REDIRECT_HOSTS
                .iter()
                .any(|allowed| host.eq_ignore_ascii_case(allowed))
        })
}

#[cfg(test)]
fn classify_navigation_str(raw: &str) -> NavigationDecision {
    match Url::parse(raw) {
        Ok(url) => classify_navigation(&url),
        Err(_) => NavigationDecision::Block,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_companion_and_steam_openid_in_app() {
        assert_eq!(
            classify_navigation_str("https://fatedwilds.com/"),
            NavigationDecision::AllowInApp
        );
        assert_eq!(
            classify_navigation_str("https://fatedwilds.com/voice?from=desktop"),
            NavigationDecision::AllowInApp
        );
        assert_eq!(
            classify_navigation_str("https://steamcommunity.com/openid/login?openid.mode=checkid_setup"),
            NavigationDecision::AllowInApp
        );
        assert_eq!(
            classify_navigation_str("https://login.steampowered.com/jwt/finalizelogin"),
            NavigationDecision::AllowInApp
        );
    }

    #[test]
    fn opens_safe_external_https_links_in_default_browser() {
        assert_eq!(
            classify_navigation_str("https://www.twitch.tv/laserfate"),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            classify_navigation_str("https://fatedwilds.com.evil.example/"),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            classify_navigation_str("https://steamcommunity.com.evil.example/openid"),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            classify_navigation_str("https://fatedwilds.com:8443/"),
            NavigationDecision::OpenExternal
        );
    }

    #[test]
    fn blocks_insecure_or_dangerous_schemes_and_userinfo() {
        for blocked in [
            "http://fatedwilds.com/",
            "http://localhost:4321/",
            "http://127.0.0.1:4321/",
            "file:///C:/Windows/System32/cmd.exe",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://fatedwilds.com/abc",
            "vbscript:msgbox(1)",
            "ftp://example.com/file",
            "https://user:pass@fatedwilds.com/",
            "https://user@www.twitch.tv/laserfate",
            "not a url",
        ] {
            assert_eq!(
                classify_navigation_str(blocked),
                NavigationDecision::Block,
                "expected {blocked} to be blocked"
            );
        }
    }

    #[test]
    fn microphone_is_only_allowed_for_companion_origin() {
        assert!(is_microphone_allowed(
            &Url::parse("https://fatedwilds.com/voice").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("https://steamcommunity.com/openid/login").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("https://fatedwilds.com:8443/voice").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("http://fatedwilds.com/voice").unwrap()
        ));
    }

    #[test]
    fn validates_overlay_notice_kinds() {
        for allowed in [
            "clear",
            "storage-countdown",
            "storage-voucher",
            "voice-required",
            "mic-warning",
            "info",
        ] {
            assert!(is_allowed_overlay_notice_kind(allowed));
        }
        for rejected in ["", "alert", "script", "CLEAR", "storage-countdown "] {
            assert!(!is_allowed_overlay_notice_kind(rejected));
        }
    }

    #[test]
    fn sanitizes_overlay_notice_text() {
        assert_eq!(
            sanitize_overlay_notice_text("  Hello\n\tworld\r\n  "),
            "Hello world"
        );
        assert_eq!(
            sanitize_overlay_notice_text("Safe\x00\x1b\u{202E}text\u{2066}here\u{200E}!"),
            "Safetexthere!"
        );
        let long = "a".repeat(200);
        assert_eq!(sanitize_overlay_notice_text(&long).chars().count(), 160);
    }

    #[test]
    fn compares_semver_and_validates_installer_url_and_sha256() {
        assert!(is_newer_semver("0.1.1", "0.1.0"));
        assert!(is_newer_semver("0.2.0", "0.1.9"));
        assert!(!is_newer_semver("0.1.1", "0.1.1"));
        assert!(!is_newer_semver("0.1.0", "0.1.1"));
        assert!(!is_newer_semver("invalid", "0.1.0"));

        assert!(is_valid_sha256_hex(&"a1".repeat(32)));
        assert!(!is_valid_sha256_hex("abc"));
        assert!(!is_valid_sha256_hex(&"g1".repeat(32)));

        assert!(is_allowed_installer_url(
            &Url::parse("https://fatedwilds.com/downloads/TheFated-Setup.exe").unwrap()
        ));
        assert!(is_allowed_installer_url(
            &Url::parse("https://fatedwilds.com/downloads/TheFated-Setup.msi").unwrap()
        ));
        assert!(is_allowed_installer_url(
            &Url::parse(
                "https://github.com/nfollin/fated-desktop/releases/download/v0.1.4/TheFated-0.1.4-x64.msi"
            )
            .unwrap()
        ));
        assert!(is_allowed_github_redirect_url(
            &Url::parse("https://objects.githubusercontent.com/github-production-release-asset-123/asset?X-Amz-Signature=abc").unwrap()
        ));
        assert!(is_allowed_github_redirect_url(
            &Url::parse("https://release-assets.githubusercontent.com/github-production-release-asset-123/asset?token=xyz").unwrap()
        ));
        for bad in [
            "http://fatedwilds.com/downloads/TheFated-Setup.exe",
            "https://fatedwilds.com/downloads/Other.exe",
            "https://fatedwilds.com/downloads/TheFated-Setup.exe?foo=1",
            "https://evil.example/downloads/TheFated-Setup.exe",
            "https://fatedwilds.com:8443/downloads/TheFated-Setup.exe",
            "http://github.com/nfollin/fated-desktop/releases/download/v0.1.4/TheFated-0.1.4-x64.msi",
            "https://github.com/other/repo/releases/download/v0.1.4/TheFated-0.1.4-x64.msi",
            "https://github.com/nfollin/fated-desktop/releases/download/v0.1.4/TheFated-0.1.4-x64.msi?foo=1",
            "https://github.com/nfollin/fated-desktop/releases/download/../TheFated-0.1.4-x64.msi",
            "https://github.com/nfollin/fated-desktop/releases/download/v0.1.4/TheFated-0.1.4-x64.zip",
        ] {
            assert!(
                !is_allowed_installer_url(&Url::parse(bad).unwrap()),
                "expected {bad} to be rejected"
            );
        }
        for bad_redirect in [
            "http://objects.githubusercontent.com/asset",
            "https://evil.example/asset",
            "https://objects.githubusercontent.com:8443/asset",
            "https://user:pass@objects.githubusercontent.com/asset",
        ] {
            assert!(
                !is_allowed_github_redirect_url(&Url::parse(bad_redirect).unwrap()),
                "expected redirect {bad_redirect} to be rejected"
            );
        }
    }
}
