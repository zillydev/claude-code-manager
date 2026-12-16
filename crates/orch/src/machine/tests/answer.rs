use ccm_domain::backend::request::RequestAnswer;
use serde_json::json;

use super::{permission, question};
use crate::machine::resolve_answer;
use crate::protocol::AnswerSpec;

fn refusal(card: &ccm_domain::backend::request::RequestCard, spec: AnswerSpec) -> String {
    resolve_answer(card, spec).expect_err("the answer should be refused")
}

#[test]
fn a_refused_answer_names_the_cli_flags_that_answer_the_card() {
    let questions = question("q");
    let allow = refusal(&questions, AnswerSpec::Allow);
    assert!(
        allow.contains("--answers") && !allow.contains("--json"),
        "{allow}"
    );
    let bare = refusal(
        &questions,
        AnswerSpec::Json {
            value: json!("sqlite"),
        },
    );
    assert!(
        bare.starts_with("--answers takes {\"<question key or text>\": \"<pick>\"} (a multi-select question also takes")
            && !bare.contains("--json"),
        "{bare}"
    );
    let perm = refusal(
        &permission("p"),
        AnswerSpec::Json {
            value: json!({"Which db?": "sqlite"}),
        },
    );
    assert!(
        perm.contains("--answers")
            && perm.contains("\"type\":\"permit\"")
            && perm.ends_with("allow, deny"),
        "{perm}"
    );
}

#[test]
fn the_permit_shape_a_refusal_suggests_is_accepted() {
    let answer = resolve_answer(
        &permission("p"),
        AnswerSpec::Json {
            value: json!({"type": "permit", "option": "allow"}),
        },
    );
    assert_eq!(
        answer,
        Ok(RequestAnswer::Permit {
            option: "allow".into(),
            reason: None
        })
    );
}
