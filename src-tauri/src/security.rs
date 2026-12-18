use url::Url;

pub const COMPANION_URL: &str = "https://fated.laserfate.com";
const COMPANION_HOST: &str = "fated.laserfate.com";
const STEAM_OPENID_HOSTS: [&str; 2] = ["steamcommunity.com", "login.steampowered.com"];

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
        "clear" | "storage-countdown" | "storage-voucher" | "voice-required" | "info"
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
            classify_navigation_str("https://fated.laserfate.com/"),
            NavigationDecision::AllowInApp
        );
        assert_eq!(
            classify_navigation_str("https://fated.laserfate.com/voice?from=desktop"),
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
            classify_navigation_str("https://fated.laserfate.com.evil.example/"),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            classify_navigation_str("https://steamcommunity.com.evil.example/openid"),
            NavigationDecision::OpenExternal
        );
        assert_eq!(
            classify_navigation_str("https://fated.laserfate.com:8443/"),
            NavigationDecision::OpenExternal
        );
    }

    #[test]
    fn blocks_insecure_or_dangerous_schemes_and_userinfo() {
        for blocked in [
            "http://fated.laserfate.com/",
            "http://localhost:4321/",
            "http://127.0.0.1:4321/",
            "file:///C:/Windows/System32/cmd.exe",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://fated.laserfate.com/abc",
            "vbscript:msgbox(1)",
            "ftp://example.com/file",
            "https://user:pass@fated.laserfate.com/",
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
            &Url::parse("https://fated.laserfate.com/voice").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("https://steamcommunity.com/openid/login").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("https://fated.laserfate.com:8443/voice").unwrap()
        ));
        assert!(!is_microphone_allowed(
            &Url::parse("http://fated.laserfate.com/voice").unwrap()
        ));
    }

    #[test]
    fn validates_overlay_notice_kinds() {
        for allowed in [
            "clear",
            "storage-countdown",
            "storage-voucher",
            "voice-required",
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
}
