//! A caller's answer fitted to the card it answers, and the card as text an agent can answer from: questions with
//! numbered options, or a permission with its options. The card decides what an answer may say, so a pick that names
//! no option of a question that takes no typed text is refused here, before the CLI hears anything.

use ccm_domain::backend::request::{
    Answer, PermissionKind, Question, RequestAnswer, RequestBody, RequestCard,
};

use crate::protocol::{AnswerSpec, CardView};

/// `card` as text, named by `request` (`Session::request_id`).
pub fn card_view(card: &RequestCard, request: &str) -> CardView {
    match &card.body {
        RequestBody::Questions { questions } => {
            // Several questions: each line says which one it belongs to, as `answer` takes one pick per question.
            let tag = |n: usize| {
                if questions.len() > 1 {
                    format!("q{n}: ")
                } else {
                    String::new()
                }
            };
            let text = questions
                .iter()
                .enumerate()
                .map(|(n, q)| format!("{}{}", tag(n + 1), q.text))
                .collect::<Vec<_>>()
                .join("\n");
            let options = questions
                .iter()
                .enumerate()
                .flat_map(|(n, q)| {
                    let tag = tag(n + 1);
                    q.options
                        .iter()
                        .enumerate()
                        .map(move |(i, o)| format!("{tag}{}. {}", i + 1, o.label))
                })
                .collect();
            CardView {
                request: request.to_owned(),
                kind: "questions".into(),
                text,
                options,
            }
        }
        RequestBody::Permission(p) => {
            let options = p
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("{}. {}", i + 1, o.label))
                .collect();
            CardView {
                request: request.to_owned(),
                kind: "permission".into(),
                text: format!("{}: {}", p.tool, p.summary),
                options,
            }
        }
    }
}

pub fn resolve(card: &RequestCard, spec: AnswerSpec) -> Result<RequestAnswer, String> {
    match (spec, &card.body) {
        (AnswerSpec::Dismiss, _) => Ok(RequestAnswer::Dismiss {
            reason: None,
            interrupt: false,
        }),
        (AnswerSpec::Json { value }, body) => json(value, body),
        (AnswerSpec::Allow, RequestBody::Permission(p)) => {
            let allow = p
                .options
                .iter()
                .find(|o| o.kind == PermissionKind::AllowOnce)
                .or_else(|| p.options.iter().find(|o| allows(o.kind)));
            allow
                .map(|o| RequestAnswer::Permit {
                    option: o.id.clone(),
                    reason: None,
                })
                .ok_or_else(|| "the permission offers no allow".to_owned())
        }
        (AnswerSpec::Deny { reason }, RequestBody::Permission(p)) => {
            let deny = p
                .options
                .iter()
                .find(|o| o.kind == PermissionKind::RejectOnce)
                .or_else(|| p.options.iter().find(|o| !allows(o.kind)));
            let reason = reason.filter(|_| card.source.supports_deny_reason());
            deny.map(|o| RequestAnswer::Permit {
                option: o.id.clone(),
                reason,
            })
            .ok_or_else(|| "the permission offers no deny".to_owned())
        }
        (AnswerSpec::Choose { picks }, RequestBody::Permission(p)) => {
            let [pick] = picks.as_slice() else {
                return Err("a permission takes one pick".into());
            };
            let at = number(pick, p.options.len());
            let option = at.map(|i| &p.options[i]).or_else(|| {
                p.options
                    .iter()
                    .find(|o| o.id == *pick || o.label.eq_ignore_ascii_case(pick))
            });
            option
                .map(|o| RequestAnswer::Permit {
                    option: o.id.clone(),
                    reason: None,
                })
                .ok_or_else(|| {
                    format!(
                        "{pick} is not an option: {}",
                        labels(p.options.iter().map(|o| o.label.as_str()))
                    )
                })
        }
        (AnswerSpec::Choose { picks }, RequestBody::Questions { questions }) => {
            if picks.len() != questions.len() {
                return Err(format!(
                    "the card asks {} question(s); give one pick each",
                    questions.len()
                ));
            }
            let answers = questions
                .iter()
                .zip(&picks)
                .map(|(q, pick)| Ok((q.key.clone(), choose(q, pick)?)))
                .collect::<Result<_, String>>()?;
            Ok(RequestAnswer::Answers { answers })
        }
        (AnswerSpec::Text { text }, RequestBody::Questions { questions }) => {
            let [first, ..] = questions.as_slice() else {
                return Err("the card asks nothing".into());
            };
            typed(first, text).map(|a| RequestAnswer::Answers {
                answers: vec![(first.key.clone(), a)],
            })
        }
        (AnswerSpec::Text { .. }, RequestBody::Permission(_)) => {
            Err("a permission takes --allow, --deny or an option".into())
        }
        (AnswerSpec::Allow | AnswerSpec::Deny { .. }, RequestBody::Questions { .. }) => Err(
            "the card asks questions: answer with option picks, --text, --stdin or --answers"
                .into(),
        ),
    }
}

fn allows(kind: PermissionKind) -> bool {
    matches!(
        kind,
        PermissionKind::AllowOnce | PermissionKind::AllowAlways
    )
}

/// A 1-based option number within `len`, as a 0-based index.
fn number(pick: &str, len: usize) -> Option<usize> {
    pick.trim()
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=len).contains(n))
        .map(|n| n - 1)
}

/// One question's pick: options by number, label or value (comma-separated for multi-select), else typed text where
/// the question takes it.
fn choose(q: &Question, pick: &str) -> Result<Answer, String> {
    let parts: Vec<&str> = if q.multi_select {
        pick.split(',').map(str::trim).collect()
    } else {
        vec![pick.trim()]
    };
    let found: Option<Vec<String>> = parts
        .iter()
        .map(|p| {
            number(p, q.options.len())
                .map(|i| &q.options[i])
                .or_else(|| {
                    q.options
                        .iter()
                        .find(|o| o.value == *p || o.label.eq_ignore_ascii_case(p))
                })
                .map(|o| o.value.clone())
        })
        .collect();
    match found {
        Some(chosen) if !chosen.is_empty() => Ok(Answer {
            chosen,
            typed: None,
        }),
        _ => typed(q, pick.to_owned()),
    }
}

fn typed(q: &Question, text: String) -> Result<Answer, String> {
    if q.other.is_some() || q.options.is_empty() {
        Ok(Answer {
            chosen: Vec::new(),
            typed: Some(text),
        })
    } else {
        Err(format!(
            "\"{}\" takes one of: {}",
            q.text,
            labels(q.options.iter().map(|o| o.label.as_str()))
        ))
    }
}

fn labels<'a>(labels: impl Iterator<Item = &'a str>) -> String {
    labels
        .enumerate()
        .map(|(i, l)| format!("{}. {l}", i + 1))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A whole `RequestAnswer`, or `{"<question key or text>": "<pick>"}` fitted as picks are; a multi-select question
/// also takes `["<pick>", …]`.
fn json(value: serde_json::Value, body: &RequestBody) -> Result<RequestAnswer, String> {
    if let Ok(answer) = serde_json::from_value::<RequestAnswer>(value.clone()) {
        return Ok(answer);
    }
    let questions = match body {
        RequestBody::Questions { questions } => questions,
        RequestBody::Permission(p) => {
            return Err(format!(
                "--answers on a permission takes a RequestAnswer: {{\"type\":\"permit\",\"option\":\"<id>\"}} with an id of {}",
                p.options
                    .iter()
                    .map(|o| o.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    };
    let Some(map) = value.as_object() else {
        return Err(
            "--answers takes {\"<question key or text>\": \"<pick>\"} (a multi-select question also takes [\"<pick>\", …]) or a RequestAnswer"
                .into(),
        );
    };
    let mut answers = Vec::new();
    for (key, v) in map {
        let q = questions
            .iter()
            .find(|q| q.key == *key || q.text == *key)
            .ok_or_else(|| format!("the card asks no question {key}"))?;
        let pick = match v {
            serde_json::Value::Array(items) => items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
                .join(","),
            other => other
                .as_str()
                .map_or_else(|| other.to_string(), str::to_owned),
        };
        answers.push((q.key.clone(), choose(q, &pick)?));
    }
    Ok(RequestAnswer::Answers { answers })
}
