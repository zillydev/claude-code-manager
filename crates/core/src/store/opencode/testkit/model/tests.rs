use std::io::BufRead;

use super::super::http::ask;
use super::*;

/// The model, asked as OpenCode asks it.
struct Vendor(ScriptedModel);

impl Vendor {
    fn new() -> Vendor {
        Vendor(ScriptedModel::start().unwrap())
    }

    /// The status, each piece of the answer, and whether it came whole.
    fn ask(&self, tools: bool, messages: &[(&str, &str)]) -> (u16, Vec<Value>, bool) {
        let url = self.0.config()["providers"]["stub"]["settings"]["baseURL"].as_str().unwrap().to_owned();
        let to = url.strip_prefix("http://").unwrap().strip_suffix("/v1").unwrap().parse().unwrap();
        let messages: Vec<Value> = messages.iter().map(|(role, text)| json!({ "role": role, "content": [{ "type": "text", "text": text }] })).collect();
        let tools: Vec<Value> = if tools { vec![json!({ "type": "function" })] } else { Vec::new() };
        let body = json!({ "model": "m", "messages": messages, "tools": tools }).to_string();
        let answer = ask(to, "Bearer none", "POST", "/v1/chat/completions", body.as_bytes()).unwrap();
        let mut whole = true;
        let lines: Vec<String> = answer.body.lines().map_while(|line| line.map_err(|_| whole = false).ok()).collect();
        let said = lines.iter().map(|line| line.strip_prefix("data: ").unwrap_or(line)).filter(|line| !["", "[DONE]"].contains(line));
        (answer.status, said.map(|piece| serde_json::from_str(piece).unwrap()).collect(), whole)
    }

    fn says(&self, messages: &[(&str, &str)]) -> String {
        let (_, pieces, whole) = self.ask(true, messages);
        assert!(whole);
        pieces.iter().filter_map(|piece| piece["choices"][0]["delta"]["content"].as_str()).collect()
    }
}

#[test]
fn a_prompts_script_answers_one_request_after_another() {
    let vendor = Vendor::new();
    let call = Say::call("shell", json!({ "command": "ls" }));
    let first = format!("List it{}", script(&[&[Say::Reason("Hm. ".into()), Say::text("Well. "), call.clone(), call], &[Say::text("Listed.")]]));
    let (_, pieces, _) = vendor.ask(true, &[("system", "Be good"), ("user", &first)]);
    let delta = |n: usize| &pieces[n]["choices"][0]["delta"];
    assert_eq!((delta(0)["reasoning_content"].as_str(), delta(1)["content"].as_str()), (Some("Hm. "), Some("Well. ")));
    let calls = [&delta(2)["tool_calls"][0], &delta(3)["tool_calls"][0]];
    assert_eq!(calls.map(|c| (&c["index"], &c["function"])), [0, 1].map(|n| (json!(n), json!({ "name": "shell", "arguments": "{\"command\":\"ls\"}" }))).each_ref().map(|(n, f)| (n, f)));
    assert_ne!(calls[0]["id"], calls[1]["id"]);
    assert_eq!(pieces[4]["choices"][0]["finish_reason"], "tool_calls");
    assert!(pieces[4]["usage"]["prompt_tokens"].is_u64(), "OpenCode counts what the last piece says");

    let same = [("user", first.as_str()), ("assistant", ""), ("tool", "a b")];
    assert_eq!(vendor.says(&same), "Listed.");
    assert_eq!(vendor.says(&same), "done", "the script is at its end");
    let next = format!("Again{}", script(&[&[Say::text("Another.")]]));
    assert_eq!(vendor.says(&[("user", &first), ("user", &next), ("user", "with no script")]), "Another.", "the newest script counts");
    assert_eq!(vendor.says(&[("user", "with no script")]), "done");
    assert_eq!(vendor.0.asked().len(), 5);
}

#[test]
fn titles_and_summaries_use_up_no_answer_of_the_script() {
    let vendor = Vendor::new();
    let prompt = format!("Go{}", script(&[&[Say::text("Went.")]]));
    let texts = |pieces: Vec<Value>| pieces.iter().filter_map(|p| p["choices"][0]["delta"]["content"].as_str().map(str::to_owned)).collect::<String>();
    assert_eq!(texts(vendor.ask(false, &[("system", "You are a title generator"), ("user", &prompt)]).1), TITLE);
    assert_eq!(texts(vendor.ask(false, &[("system", "Sum up"), ("user", &prompt)]).1), SUMMARY);
    assert_eq!(vendor.says(&[("user", &prompt), ("user", "Write a summary of the conversation")]), SUMMARY);
    assert_eq!(vendor.says(&[("user", &prompt)]), "Went.");
}

#[test]
fn an_answer_can_be_slow_refused_or_cut_off() {
    let vendor = Vendor::new();
    let slow = script(&[&[Say::Slow { parts: 3, gap_ms: 20 }]]);
    let began = std::time::Instant::now();
    assert_eq!(vendor.says(&[("user", &slow)]), "part0 part1 part2 ");
    assert!(began.elapsed() >= Duration::from_millis(60));
    let bad = script(&[&[Say::Refuse { status: 429, message: "Slow down".into() }], &[Say::text("Half"), Say::Cut]]);
    let (status, said, _) = vendor.ask(true, &[("user", &bad)]);
    assert_eq!((status, said[0]["error"]["message"].as_str()), (429, Some("Slow down")));
    let (status, said, whole) = vendor.ask(true, &[("user", &bad)]);
    assert_eq!((status, said.len(), whole), (200, 1, false));
}
