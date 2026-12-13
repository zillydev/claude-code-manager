//! ↑'s take-back of the queue: the prompts it withdrew land in the box together and in queue order, however their
//! `Returned`s arrive. Until each is back (or the CLI took it after all) they wait in the fold, and any other prompt
//! handed back meanwhile lands on its own. A prompt is known by its text, as its queue row showed it.

use ccm_domain::backend::chat::{PromptId, ReturnedPrompt};

/// Whether the take-back still waits: one of `taking` is neither among `unclaimed` nor `taken` by the CLI.
pub fn waiting(taking: &[(PromptId, String)], unclaimed: &[String], taken: impl Fn(&PromptId) -> bool) -> bool {
    taking.iter().any(|(id, text)| !taken(id) && !unclaimed.contains(text))
}

/// `unclaimed` split into what stays in the fold (one of each of `hold`) and what the box takes now.
pub fn split(unclaimed: Vec<ReturnedPrompt>, hold: &[String]) -> (Vec<ReturnedPrompt>, Vec<ReturnedPrompt>) {
    let mut held = hold.to_vec();
    unclaimed.into_iter().partition(|r| {
        let at = held.iter().position(|h| *h == r.text);
        at.map(|at| held.remove(at)).is_some()
    })
}

/// `returned` in the order it lands: the take-back's in queue order first, then the rest as they came. Each of
/// `taking` places one returned prompt, so prompts sharing a text (images alone, all blank) keep their arrival order.
pub fn ordered(returned: Vec<ReturnedPrompt>, taking: &[(PromptId, String)]) -> Vec<ReturnedPrompt> {
    let mut open: Vec<Option<&str>> = taking.iter().map(|(_, t)| Some(t.as_str())).collect();
    let mut keyed: Vec<(usize, ReturnedPrompt)> = returned
        .into_iter()
        .map(|r| {
            let at = open.iter().position(|t| *t == Some(r.text.as_str()));
            if let Some(at) = at {
                open[at] = None;
            }
            (at.unwrap_or(usize::MAX), r)
        })
        .collect();
    keyed.sort_by_key(|(at, _)| *at);
    keyed.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use ccm_domain::backend::chat::ImageAttachment;

    use super::*;

    fn taking() -> Vec<(PromptId, String)> {
        ["one", "two", "three"].iter().enumerate().map(|(i, t)| (PromptId(format!("p{i}")), (*t).to_owned())).collect()
    }

    fn texts(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| (*s).to_owned()).collect()
    }

    fn back(t: &[&str]) -> Vec<ReturnedPrompt> {
        texts(t).into_iter().map(ReturnedPrompt::from).collect()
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
        let (kept, now) = split(back(&["two", "unrelated", "two"]), &hold);
        assert_eq!((kept, now), (back(&["two"]), back(&["unrelated", "two"])), "one of each held text stays");
        let landed = ordered(back(&["unrelated", "three", "one", "two"]), &taking());
        assert_eq!(landed, back(&["one", "two", "three", "unrelated"]));
    }

    #[test]
    fn prompts_sharing_a_text_each_take_one_place_and_keep_their_order() {
        let taking: Vec<(PromptId, String)> =
            ["", "cap", ""].iter().enumerate().map(|(i, t)| (PromptId(format!("p{i}")), (*t).to_owned())).collect();
        let shot = |n: &str| ImageAttachment { media_type: "image/png".into(), base64: n.into() };
        let with = |text: &str, n: &str| ReturnedPrompt { text: text.into(), images: vec![shot(n)] };
        let returned = vec![with("", "img1"), with("cap", "img2"), with("", "img3")];
        assert_eq!(ordered(returned.clone(), &taking), returned, "images alone are not reordered behind the caption");
    }
}
