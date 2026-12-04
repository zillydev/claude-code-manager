//! ↑'s take-back of the queue: the texts it withdrew land in the box together and in queue order, however their
//! `Returned`s arrive. Until each is back (or the CLI took it after all) they wait in the fold, and any other text
//! handed back meanwhile lands on its own.

use ccm_domain::backend::chat::PromptId;

/// Whether the take-back still waits: one of `taking` is neither among `unclaimed` nor `taken` by the CLI.
pub fn waiting(taking: &[(PromptId, String)], unclaimed: &[String], taken: impl Fn(&PromptId) -> bool) -> bool {
    taking.iter().any(|(id, text)| !taken(id) && !unclaimed.contains(text))
}

/// `unclaimed` split into what stays in the fold (one of each of `hold`) and what the box takes now.
pub fn split(unclaimed: Vec<String>, hold: &[String]) -> (Vec<String>, Vec<String>) {
    let mut held = hold.to_vec();
    unclaimed.into_iter().partition(|t| {
        let at = held.iter().position(|h| h == t);
        at.map(|at| held.remove(at)).is_some()
    })
}

/// `texts` in the order they land: the take-back's in queue order first, then the rest as they came.
pub fn ordered(mut texts: Vec<String>, taking: &[(PromptId, String)]) -> Vec<String> {
    texts.sort_by_key(|t| taking.iter().position(|(_, x)| x == t).unwrap_or(usize::MAX));
    texts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taking() -> Vec<(PromptId, String)> {
        ["one", "two", "three"].iter().enumerate().map(|(i, t)| (PromptId(format!("p{i}")), (*t).to_owned())).collect()
    }

    fn texts(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn an_unrelated_or_partial_arrival_keeps_the_take_back_waiting() {
        let none = |_: &PromptId| false;
        assert!(waiting(&taking(), &texts(&["unrelated"]), none), "nothing of the take-back is back");
        assert!(waiting(&taking(), &texts(&["two", "unrelated"]), none), "one of three is back");
        assert!(!waiting(&taking(), &texts(&["three", "one", "two"]), none), "all back, in any order");
        let took_two = |p: &PromptId| p.0 == "p1";
        assert!(!waiting(&taking(), &texts(&["three", "one"]), took_two), "the CLI took the other: it never comes back");
    }

    #[test]
    fn held_texts_stay_in_the_fold_and_the_rest_land_after_the_take_back_in_queue_order() {
        let hold = texts(&["one", "two", "three"]);
        let (kept, now) = split(texts(&["two", "unrelated", "two"]), &hold);
        assert_eq!((kept, now), (texts(&["two"]), texts(&["unrelated", "two"])), "one of each held text stays");
        let landed = ordered(texts(&["unrelated", "three", "one", "two"]), &taking());
        assert_eq!(landed, texts(&["one", "two", "three", "unrelated"]));
    }
}
