//! The permission rules ccm keeps on a session while auto-approve is off. They are the session's, so its terminal asks
//! by them too; ccm takes back only what it can tell for its own.

use serde_json::{Value, json};

use crate::util::str_at;

/// What asks: everything that writes, runs or leaves the folder.
const ASKED: [&str; 3] = ["shell", "edit", "external_directory"];

fn ask(action: &str) -> Value {
    json!({"action": action, "resource": "*", "effect": "ask"})
}

/// ccm's rules for a session whose agent has `agent`'s. The last rule that matches wins and a session's come after its
/// agent's, so the agent's narrower ones are said again behind ccm's or a `deny` of the user's would become a question.
pub fn asking(agent: &[Value]) -> Vec<Value> {
    let catch_all = |r: &Value| str_at(r, "action") == Some("*") && str_at(r, "resource") == Some("*");
    let last = agent.iter().rposition(catch_all);
    if last.is_some_and(|at| str_at(&agent[at], "effect") == Some("deny")) {
        // An agent that may do nothing but what it names has nothing to ask about.
        return Vec::new();
    }
    let narrower = last.map_or(0, |at| at + 1);
    ASKED.map(ask).into_iter().chain(agent[narrower..].iter().cloned()).collect()
}

/// Whether ccm wrote `rules`.
fn is_ours(rules: &[Value]) -> bool {
    rules.len() >= ASKED.len() && rules.iter().zip(ASKED).all(|(rule, action)| *rule == ask(action))
}

/// What a session with the rules `now` must be given; `None` leaves them. `agent`: its agent's rules when it is to ask.
pub fn change(now: &[Value], agent: Option<&[Value]>) -> Option<Vec<Value>> {
    let want = agent.map(asking).unwrap_or_default();
    ((now.is_empty() || is_ours(now)) && want != now).then_some(want)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: &str, resource: &str, effect: &str) -> Value {
        json!({"action": action, "resource": resource, "effect": effect})
    }

    /// `GET /api/agent` in a folder whose settings deny `rm *`.
    fn build() -> Vec<Value> {
        vec![
            rule("shell", "old *", "deny"),
            rule("*", "*", "allow"),
            rule("read", "*.env", "ask"),
            rule("shell", "rm *", "deny"),
            rule("shell", "git status*", "allow"),
        ]
    }

    #[test]
    fn the_users_narrower_rules_still_win() {
        let rules = asking(&build());
        assert_eq!(rules[..3], [rule("shell", "*", "ask"), rule("edit", "*", "ask"), rule("external_directory", "*", "ask")]);
        assert_eq!(rules[3..], build()[2..], "what came before the catch-all is void already");
        assert_eq!(asking(&[rule("shell", "rm *", "deny")])[3..], [rule("shell", "rm *", "deny")], "an agent with no catch-all");
    }

    #[test]
    fn an_agent_denied_everything_is_not_turned_into_one_that_asks() {
        let locked = [rule("*", "*", "deny"), rule("read", "*", "allow")];
        assert_eq!(asking(&locked), Vec::<Value>::new());
    }

    #[test]
    fn only_an_empty_list_or_ccms_own_is_changed() {
        let ours = asking(&build());
        assert!(is_ours(&ours) && !is_ours(&build()) && !is_ours(&ours[..2]) && !is_ours(&[]));
        assert_eq!(change(&[], Some(&build())), Some(ours.clone()));
        assert_eq!(change(&ours, Some(&build())), None, "already so");
        assert_eq!(change(&ours, None), Some(Vec::new()), "auto-approve is on");
        assert_eq!(change(&[], None), None);
        let theirs = [rule("shell", "*", "ask")];
        assert_eq!((change(&theirs, Some(&build())), change(&theirs, None)), (None, None), "the user's own list stays");
    }
}
