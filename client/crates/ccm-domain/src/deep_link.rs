//! `claude-code-manager://` links the system hands the app (`App::on_open_url`), the scheme the bundle registers beside
//! `ccm://`, its short alias (FEATURES.md "Session links"). They come from outside the app, so the parser accepts exactly
//! the routes it knows and nothing else.

use std::fmt;

use crate::session::{InvalidSessionId, SessionId};

/// The scheme the app registers and every link it writes uses.
pub const SCHEME: &str = "claude-code-manager";
/// A short alias accepted on the way in; never written.
pub const ALIAS: &str = "ccm";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLink {
    /// `claude-code-manager://session/<id>`: show that session.
    Session(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLinkError {
    /// Not a `claude-code-manager://` (or `ccm://`) link at all.
    Foreign,
    /// A link of ours to a route the app does not have.
    UnknownRoute(String),
    /// `…://session/` with no id.
    MissingId,
    InvalidId(InvalidSessionId),
}

impl fmt::Display for DeepLinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeepLinkError::Foreign => write!(f, "not a {SCHEME}:// link"),
            DeepLinkError::UnknownRoute(route) => write!(f, "no {SCHEME}:// route {route:?}"),
            DeepLinkError::MissingId => write!(f, "{SCHEME}://session/ names no session"),
            DeepLinkError::InvalidId(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for DeepLinkError {}

impl DeepLink {
    pub fn parse(url: &str) -> Result<DeepLink, DeepLinkError> {
        let rest = url
            .split_once("://")
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME) || scheme.eq_ignore_ascii_case(ALIAS))
            .map(|(_, rest)| rest)
            .ok_or(DeepLinkError::Foreign)?;
        let (route, arg) = rest.split_once('/').unwrap_or((rest, ""));
        // Some apps add trailing slashes. An uppercase link to a UUID must still find its session, stored in lowercase;
        // an OpenCode id is told apart by its capitals.
        let arg = arg.trim_end_matches('/');
        let uuid = arg.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        let id = if uuid { arg.to_ascii_lowercase() } else { arg.to_owned() };
        match route {
            "session" if arg.is_empty() => Err(DeepLinkError::MissingId),
            "session" => SessionId::new(id).map(DeepLink::Session).map_err(DeepLinkError::InvalidId),
            other => Err(DeepLinkError::UnknownRoute(other.to_owned())),
        }
    }

    /// The link as the app writes it, always under `SCHEME`.
    pub fn to_url(&self) -> String {
        match self {
            DeepLink::Session(id) => format!("{SCHEME}://session/{id}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn id(raw: &str) -> SessionId {
        SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
    }

    const UUID: &str = "9a1e7b30-4d2c-4b8e-b5f6-7e8d9c0a1b32";

    #[test]
    fn the_registered_scheme_and_its_alias_name_a_session() {
        let want = Ok(DeepLink::Session(id(UUID)));
        assert_eq!(DeepLink::parse(&format!("claude-code-manager://session/{UUID}")), want);
        assert_eq!(DeepLink::parse(&format!("Claude-Code-Manager://session/{UUID}")), want, "schemes are case-insensitive");
        assert_eq!(DeepLink::parse(&format!("ccm://session/{UUID}")), want);
        assert_eq!(DeepLink::parse(&format!("claude-code-manager://session/{UUID}//")), want, "trailing slashes are dropped");
        assert_eq!(DeepLink::parse(&format!("ccm://session/{}", UUID.to_ascii_uppercase())), want, "a uuid has one spelling");
    }

    #[test]
    fn an_opencode_id_keeps_its_case() {
        let raw = "ses_0d43eb1c2ffeAbCdEfGhIjKlMn";
        assert_eq!(DeepLink::parse(&format!("ccm://session/{raw}/")), Ok(DeepLink::Session(id(raw))));
    }

    #[test]
    fn everything_else_is_refused_with_its_reason() {
        assert_eq!(DeepLink::parse("https://session/abc"), Err(DeepLinkError::Foreign));
        assert_eq!(DeepLink::parse("claude-code-manager:session/abc"), Err(DeepLinkError::Foreign));
        assert_eq!(DeepLink::parse("claude-code://session/abc"), Err(DeepLinkError::Foreign));
        assert_eq!(DeepLink::parse(""), Err(DeepLinkError::Foreign));
        assert_eq!(DeepLink::parse("claude-code-manager://session"), Err(DeepLinkError::MissingId));
        assert_eq!(DeepLink::parse("claude-code-manager://session/"), Err(DeepLinkError::MissingId));
        assert_eq!(DeepLink::parse("ccm://settings/x"), Err(DeepLinkError::UnknownRoute("settings".to_owned())));
        assert_eq!(DeepLink::parse("ccm://session/a/b"), Err(DeepLinkError::InvalidId(InvalidSessionId("a/b".to_owned()))));
        assert_eq!(DeepLink::parse("ccm://session/a?x=1"), Err(DeepLinkError::InvalidId(InvalidSessionId("a?x=1".to_owned()))));
    }

    #[test]
    fn links_are_written_under_the_registered_scheme() {
        assert_eq!(DeepLink::Session(id(UUID)).to_url(), format!("claude-code-manager://session/{UUID}"));
    }

    proptest! {
        #[test]
        fn a_written_link_parses_back_to_its_session(raw in "[a-z0-9_-]{1,128}|ses_[0-9a-f]{12}[A-Za-z0-9]{14}") {
            let link = DeepLink::Session(id(&raw));
            prop_assert_eq!(DeepLink::parse(&link.to_url()), Ok(link.clone()));
            prop_assert_eq!(DeepLink::parse(&format!("{ALIAS}://session/{raw}")), Ok(link));
        }

        #[test]
        fn any_text_without_our_schemes_is_foreign(raw in "\\PC*") {
            let lower = raw.to_ascii_lowercase();
            prop_assume!(!lower.starts_with("ccm://") && !lower.starts_with("claude-code-manager://"));
            prop_assert_eq!(DeepLink::parse(&raw), Err(DeepLinkError::Foreign));
        }

        #[test]
        fn parsing_never_accepts_an_invalid_id(rest in "\\PC*") {
            if let Ok(DeepLink::Session(id)) = DeepLink::parse(&format!("{SCHEME}://session/{rest}")) {
                prop_assert!(id.as_str().eq_ignore_ascii_case(rest.trim_end_matches('/')));
                prop_assert!(SessionId::new(id.as_str()).is_ok());
            }
        }
    }
}
