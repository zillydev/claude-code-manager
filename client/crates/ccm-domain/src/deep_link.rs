//! `ccm://` links the system hands the app (`App::on_open_url`). They come from outside the app, so
//! the parser accepts exactly the routes it knows and nothing else.

use std::fmt;

use crate::session::{InvalidSessionId, SessionId};

pub const SCHEME: &str = "ccm";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLink {
    /// `ccm://session/<id>`: show that session.
    Session(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLinkError {
    /// Not a `ccm://` link at all.
    NotCcm,
    /// A `ccm://` link to a route the app does not have.
    UnknownRoute(String),
    /// `ccm://session/` with no id.
    MissingId,
    InvalidId(InvalidSessionId),
}

impl fmt::Display for DeepLinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeepLinkError::NotCcm => write!(f, "not a {SCHEME}:// link"),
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
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME))
            .map(|(_, rest)| rest)
            .ok_or(DeepLinkError::NotCcm)?;
        let (route, arg) = rest.split_once('/').unwrap_or((rest, ""));
        match route {
            "session" if arg.is_empty() => Err(DeepLinkError::MissingId),
            "session" => SessionId::new(arg).map(DeepLink::Session).map_err(DeepLinkError::InvalidId),
            other => Err(DeepLinkError::UnknownRoute(other.to_owned())),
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

    #[test]
    fn a_session_link_names_its_session() {
        assert_eq!(DeepLink::parse("ccm://session/abc-1"), Ok(DeepLink::Session(id("abc-1"))));
        assert_eq!(DeepLink::parse("CCM://session/abc-1"), Ok(DeepLink::Session(id("abc-1"))), "schemes are case-insensitive");
    }

    #[test]
    fn everything_else_is_refused_with_its_reason() {
        assert_eq!(DeepLink::parse("https://session/abc"), Err(DeepLinkError::NotCcm));
        assert_eq!(DeepLink::parse("ccm:session/abc"), Err(DeepLinkError::NotCcm));
        assert_eq!(DeepLink::parse(""), Err(DeepLinkError::NotCcm));
        assert_eq!(DeepLink::parse("ccm://session"), Err(DeepLinkError::MissingId));
        assert_eq!(DeepLink::parse("ccm://session/"), Err(DeepLinkError::MissingId));
        assert_eq!(DeepLink::parse("ccm://settings/x"), Err(DeepLinkError::UnknownRoute("settings".to_owned())));
        assert_eq!(DeepLink::parse("ccm://session/a/b"), Err(DeepLinkError::InvalidId(InvalidSessionId("a/b".to_owned()))));
        assert_eq!(DeepLink::parse("ccm://session/a?x=1"), Err(DeepLinkError::InvalidId(InvalidSessionId("a?x=1".to_owned()))));
    }

    proptest! {
        #[test]
        fn a_session_url_parses_back_to_its_id(raw in "[A-Za-z0-9_-]{1,128}") {
            let link = DeepLink::Session(id(&raw));
            prop_assert_eq!(DeepLink::parse(&format!("{SCHEME}://session/{raw}")), Ok(link));
        }

        #[test]
        fn any_text_without_the_ccm_scheme_is_not_ccm(raw in "\\PC*") {
            prop_assume!(!raw.to_ascii_lowercase().starts_with("ccm://"));
            prop_assert_eq!(DeepLink::parse(&raw), Err(DeepLinkError::NotCcm));
        }

        #[test]
        fn parsing_never_accepts_an_invalid_id(rest in "\\PC*") {
            if let Ok(DeepLink::Session(id)) = DeepLink::parse(&format!("ccm://session/{rest}")) {
                prop_assert_eq!(id.as_str(), rest.as_str());
                prop_assert!(SessionId::new(rest.clone()).is_ok());
            }
        }
    }
}
