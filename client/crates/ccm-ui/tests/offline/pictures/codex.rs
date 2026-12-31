//! Codex's picture cases: the sidebar with its mark beside Claude's and Antigravity's, the list narrowed to Codex, a Codex transcript
//! with its tool cards under its composer, a new session's first Codex turn streaming its calls, a fork's parent turns
//! above its marker, a fork whose parent is gone, the delete confirm saying where a Codex session goes beside a
//! Claude one, Codex's permission cards (a patch to approve, and a command with words typed in the box, which Codex's
//! answer cannot carry), its question card, the answer it leaves and a secret one typed into, a question it does not wait on (asked mid-turn, answered, and in a session opened again), a prompt on Codex's queue in the tray while a
//! turn runs, and the model panel of a session another client ran, at the effort its rollout records.

use base64::Engine;
use serde_json::json;

use super::Case;
use crate::support::{CMD, Replay, Seed, TestApp, click, click_with, reveal, settle};
use crate::test_app::lay_out_codex;
use crate::transcript::open;

pub const CASES: [Case; 25] = [
    Case { name: "codex-web-collapsed", seed: web, setup: web_calls, shows: &["tool-summary"], sidebar: false },
    Case {
        name: "codex-web-expanded",
        seed: web,
        setup: |app, size| {
            web_calls(app, size);
            crate::support::press_labelled(&mut app.rt, "Show the web__run call");
            settle(&mut app.rt);
        },
        shows: &["json", "result"],
        sidebar: false,
    },
    Case { name: "codex-agent-brief", seed: agent_brief, setup: expanded_brief, shows: &["composer"], sidebar: false },
    Case { name: "codex-sidebar", seed: three, setup: listed, shows: &["filter-provider"], sidebar: true },
    Case { name: "codex-filtered", seed: codex, setup: filtered, shows: &["filters-clear"], sidebar: true },
    Case { name: "codex-result-image", seed: recorded_image, setup: viewed_image, shows: &["result-images"], sidebar: false },
    Case { name: "codex-prompt-images", seed: prompt_images, setup: open_images, shows: &["images", "image-0", "image-1"], sidebar: false },
    Case {
        name: "codex-context",
        seed: codex,
        setup: |app, _| {
            open(app, "codex-mixed");
            crate::codex::context_update(app, 177_977);
        },
        shows: &["context", "tokens"],
        sidebar: false,
    },
    Case { name: "codex-transcript", seed: codex, setup: |app, _| open(app, "codex-mixed"), shows: &["composer"], sidebar: false },
    Case {
        name: "chat-codex-streaming",
        seed: streaming,
        setup: streamed,
        shows: &["composer", "activity-mark", "chat-action", "output-box", "result"],
        sidebar: false,
    },
    Case { name: "codex-fork", seed: codex, setup: fork, shows: &["fork-marker"], sidebar: false },
    Case { name: "codex-fork-orphan", seed: orphan, setup: |app, _| open(app, "codex-fork"), shows: &["fork-marker"], sidebar: false },
    Case {
        name: "delete-confirm-codex",
        seed: codex,
        setup: delete_confirm,
        shows: &["delete-dialog", "delete-trash", "delete-archive", "delete-confirm"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-codex",
        seed: || crate::chat::codex::seed(Replay::new("codex-wire/ask-patch-0.175.0")),
        setup: |app, _| asked(app, crate::chat::codex::PATCH_PROMPT),
        shows: &["chat-card", "card-title", "card-path", "card-diff", "card-option-2"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-codex-words",
        seed: || crate::chat::codex::seed(Replay::new("codex-wire/ask-command-0.175.0")),
        setup: words_typed,
        shows: &["chat-card", "card-title", "card-option-1", "card-keys-armed", "composer"],
        sidebar: false,
    },
    Case {
        name: "chat-question-codex",
        seed: || crate::chat::codex::seed(Replay::new("codex-wire/ask-question-0.175.0")),
        setup: |app, _| asked(app, crate::chat::codex::QUESTION_PROMPT),
        shows: &["chat-card", "card-header", "card-option-1", "card-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-ask-codex",
        seed: crate::chat::codex_ask::asking,
        setup: |app, _| crate::chat::codex_ask::asked(app),
        shows: &["chat-card", "card-asks", "card-close", "card-option-1", "ask-posted"],
        sidebar: false,
    },
    Case {
        name: "chat-ask-codex-answered",
        seed: crate::chat::codex_ask::asking,
        setup: ask_answered,
        shows: &["ask-posted", "composer"],
        sidebar: false,
    },
    Case {
        name: "chat-ask-codex-reopened",
        seed: || crate::chat::codex_ask::left_open().0,
        setup: |app, _| crate::chat::codex_ask::open_left(app, &crate::chat::codex_ask::left_open().1),
        shows: &["chat-card", "card-asks", "card-close", "ask-posted"],
        sidebar: false,
    },
    Case {
        name: "chat-ask-codex-several",
        seed: || crate::chat::codex_ask::left_open_two().0,
        setup: |app, _| crate::chat::codex_ask::open_left(app, &crate::chat::codex_ask::left_open_two().1),
        shows: &["chat-card", "card-asks", "card-pager", "card-close"],
        sidebar: false,
    },
    Case {
        name: "chat-question-codex-answered",
        seed: || crate::chat::codex_answers::answered(&["Rust (Recommended)", "user_note: 2024 edition"]),
        setup: |app, _| crate::chat::codex_answers::open(app),
        shows: &["ask-answer", "composer"],
        sidebar: false,
    },
    Case {
        name: "chat-question-codex-secret",
        seed: || crate::chat::codex::seed(crate::chat::codex_secret::secret_question()),
        setup: secret_typed,
        shows: &["chat-card", "card-header", "card-own", "composer"],
        sidebar: false,
    },
    Case {
        name: "chat-queue-codex",
        seed: || crate::chat::codex::seed(Replay::new("codex-wire/queue-drain-0.175.0").hold("ended", "turn/completed")),
        setup: queued,
        shows: &["queue-tray", "composer", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-model-codex-external",
        seed: crate::chat::external_effort::external,
        setup: external_panel,
        shows: &["model-chip", "chip-text", "model-menu", "model-strip", "level-high"],
        sidebar: false,
    },
    Case {
        name: "chat-model-codex-fast",
        seed: codex_fast_seed,
        setup: codex_fast_panel,
        shows: &["model-chip", "chip-text", "model-menu", "model-strip", "model-fast", "fast-on", "model-default"],
        sidebar: false,
    },
];

/// A Codex session with 0.179 `serviceTiers` ("priority" / Fast) listed on its models, panel open and Fast toggled on.
fn codex_fast_seed() -> Seed {
    use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
    let astra = ModelChoice {
        id: "gpt-6.3-astra".into(),
        label: "GPT-6.3-Astra".into(),
        efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into(), "max".into()],
        description: Some("Flagship reasoning model".into()),
        default_effort: Some("medium".into()),
        fast_description: Some("2x speed, increased usage".into()),
        ..ModelChoice::default()
    };
    let terra = ModelChoice {
        id: "gpt-6.1-terra".into(),
        label: "GPT-6.1 Terra".into(),
        efforts: vec!["low".into(), "medium".into(), "high".into()],
        description: Some("Fast general model".into()),
        default_effort: Some("low".into()),
        fast_description: Some("1.5x speed".into()),
        ..ModelChoice::default()
    };
    let info = ChatInfo {
        provider: ccm_domain::Provider::Codex,
        version: Some("0.179.0".into()),
        models: vec![astra, terra],
        default_model: Some("gpt-6.3-astra".into()),
        ..ChatInfo::default()
    };
    Seed::new().files(move |config, _| {
        let mut map = std::collections::BTreeMap::new();
        map.insert(ccm_domain::Provider::Codex, info.clone());
        let _ = ccm_core::persist::InfoStore::new(config.path().join("chat-info.json")).save(&map);
    })
}

fn codex_fast_panel(app: &mut TestApp, _: (f32, f32)) {
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| crate::support::elements(rt).has("start-title"));
    app.pump_until("Codex models loaded", |rt| rt.state.session().data().infos.contains_key(&ccm_domain::Provider::Codex));
    crate::support::click(&mut app.rt, "composer");
    crate::support::press(&mut app.rt, rune::Key::Text("p".into()), rune::Mods { alt: true, ..rune::Mods::default() });
    app.rt.state.session_mut().model_tab(ccm_domain::Provider::Codex);
    settle(&mut app.rt);
    crate::support::press(&mut app.rt, rune::Key::Text("f".into()), rune::Mods::default());
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().chat_chip(false), "GPT-6.3-Astra · medium · fast");
}

/// A Codex session another client ran at `high`, its panel open from ⌥P over the chip naming what it ran on.
fn external_panel(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::external_effort::shown(app);
    assert_eq!(app.rt.state.session().chat_chip(false), crate::chat::external_effort::RAN);
    crate::support::press(&mut app.rt, rune::Key::Text("p".into()), rune::Mods { alt: true, ..rune::Mods::default() });
    settle(&mut app.rt);
}

/// A new session's first Codex turn running, a second prompt waiting on Codex's queue in the tray.
fn queued(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::codex_queue::running_on(app, crate::chat::codex_queue::SLEEP_4);
    crate::chat::codex_queue::queue(app, crate::chat::codex_queue::TWO);
    app.hold("ended");
    settle(&mut app.rt);
}

/// A new session's first prompt on Codex asking to run a command, words for it typed in the box past the dwell.
fn words_typed(app: &mut TestApp, _: (f32, f32)) {
    asked(app, crate::chat::codex::COMMAND_PROMPT);
    crate::chat::past_dwell(app);
    crate::support::type_text(&mut app.rt, "use a temp dir instead");
    settle(&mut app.rt);
}

/// A new session's first prompt on Codex asking for a secret, the secret typed into the box.
fn secret_typed(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::codex::first_send(app, crate::chat::codex::QUESTION_PROMPT);
    app.pump_until("Codex's secret card", |rt| rt.find("card-own").is_some());
    crate::support::type_text(&mut app.rt, crate::chat::codex_secret::SECRET);
    settle(&mut app.rt);
}

/// A new session's first prompt sent on Codex, its card waiting.
fn asked(app: &mut TestApp, prompt: &str) {
    crate::chat::codex::first_send(app, prompt);
    app.pump_until("Codex's card", |rt| rt.find("card-option-0").is_some());
    settle(&mut app.rt);
}

/// An open question answered from its card, its turn over.
fn ask_answered(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::codex_ask::asked(app);
    crate::chat::past_dwell(app);
    click(&mut app.rt, "card-option-1");
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy() && c.live.blocks().is_empty()));
    settle(&mut app.rt);
}

fn codex() -> Seed {
    Seed::new().with_codex()
}

/// Every `codex app-server` playing the recorded tool turn, held before it completes.
fn streaming() -> Seed {
    crate::chat::codex::seed(Replay::new("codex-wire/turn-tools-0.175.0").hold("ended", "turn/completed"))
}

/// A new session's first prompt sent on Codex, its four calls streamed live under the composer.
fn streamed(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::codex::first_send(app, crate::chat::codex::TOOLS_PROMPT);
    app.hold("ended");
    app.pump_until("every call live", |rt| crate::chat::codex::live_tools(rt).len() == 4);
    crate::support::press_labelled(&mut app.rt, "Show the exec_command call");
    settle(&mut app.rt);
    crate::support::press_labelled(&mut app.rt, "Show the exec_command call");
    settle(&mut app.rt);
}

/// The Codex sessions beside one Claude session and the Antigravity ones, so each provider's mark shows in the first rows.
pub(super) fn three() -> Seed {
    Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let keep = ids["inbox/discovery"].clone();
        let mut files = Vec::new();
        collect_jsonl(&root.join("claude/projects"), &mut files);
        for f in files.into_iter().filter(|f| !f.to_string_lossy().contains(&keep)) {
            std::fs::remove_file(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
    })
}

fn collect_jsonl(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            collect_jsonl(&path, out);
        } else if path.extension().is_some_and(|x| x == "jsonl") {
            out.push(path);
        }
    }
}

/// The Codex sessions with the fork's parent's rollout gone.
fn orphan() -> Seed {
    Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let parent = ids["codex-parent"].clone();
        let day = root.join("codex/sessions/2026/12/07");
        for e in std::fs::read_dir(&day).unwrap_or_else(|e| panic!("{e}")).flatten() {
            if e.file_name().to_string_lossy().contains(&parent) {
                std::fs::remove_file(e.path()).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    })
}

/// The list as discovery left it.
fn listed(app: &mut TestApp, _: (f32, f32)) {
    settle(&mut app.rt);
}

fn filtered(app: &mut TestApp, _: (f32, f32)) {
    crate::session_filters::pick_provider(&mut app.rt, "Codex");
    settle(&mut app.rt);
}

/// The fork open at the marker under its parent's turns.
fn fork(app: &mut TestApp, _: (f32, f32)) {
    open(app, "codex-fork");
    reveal(&mut app.rt, "fork-marker");
    settle(&mut app.rt);
}

/// A Codex session and a Claude one picked for Delete, so the confirm says where each goes.
fn delete_confirm(app: &mut TestApp, _: (f32, f32)) {
    for name in ["codex-commands", "inbox/discovery"] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    settle(&mut app.rt);
}

fn rollout(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    let mut files = Vec::new();
    collect_jsonl(&root.join("codex/sessions"), &mut files);
    files.into_iter().find(|path| path.to_string_lossy().contains(id)).unwrap()
}

fn mixed_rollout(prepare: impl FnOnce(&std::path::Path, &str) -> Vec<String> + 'static) -> Seed {
    Seed::new().copy(move |root, ids| {
        lay_out_codex(root, ids);
        let path = rollout(root, &ids["codex-mixed"]);
        let raw = std::fs::read_to_string(&path).unwrap();
        let lines = prepare(root, &raw);
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    })
}

fn prompt_images() -> Seed {
    mixed_rollout(|root, raw| {
        let mut lines: Vec<_> = raw.lines().take_while(|l| !l.contains("UserMessage")).map(str::to_owned).collect();
        let mut record: serde_json::Value = serde_json::from_str(raw.lines().find(|l| l.contains("UserMessage")).unwrap()).unwrap();
        let local = root.join("clipboard.png");
        std::fs::write(&local, crate::test_app::screenshots::png(240, 120, 0)).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(crate::test_app::screenshots::png(240, 80, 1));
        record["payload"]["item"]["content"] = json!([
            {"type":"local_image","path":local},
            {"type":"text","text":"Compare the two screenshots."},
            {"type":"image","image_url":format!("data:image/png;base64,{data}")}
        ]);
        lines.push(record.to_string());
        lines
    })
}

/// A session ending at the image view. Its original file is gone, but the wrapper recorded a PNG.
fn recorded_image() -> Seed {
    mixed_rollout(|_, raw| {
        let mut lines: Vec<_> = raw.lines().take_while(|l| !l.contains("ImageView")).map(str::to_owned).collect();
        let view = raw.lines().find(|l| l.contains("ImageView")).unwrap();
        let mut record: serde_json::Value = serde_json::from_str(view).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(crate::test_app::screenshots::png(320, 160, 0));
        record["type"] = json!("response_item");
        record["payload"] = json!({"type":"custom_tool_call","name":"exec","call_id":"wrapper"});
        lines.push(record.to_string());
        lines.push(view.to_owned());
        record["payload"] = json!({"type":"custom_tool_call_output","call_id":"wrapper","output":[
            {"type":"input_image","image_url":format!("data:image/png;base64,{data}")}]});
        lines.push(record.to_string());
        lines
    })
}

fn open_images(app: &mut TestApp, _: (f32, f32)) {
    open(app, "codex-mixed");
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
}

fn viewed_image(app: &mut TestApp, size: (f32, f32)) {
    open_images(app, size);
    crate::support::press_labelled(&mut app.rt, "Show the view_image call");
    settle(&mut app.rt);
}

#[test]
fn saved_prompt_images_open_in_attachment_order() {
    let mut app = prompt_images().start();
    open_images(&mut app, ccm_ui::tokens::WINDOW);
    for (label, ratio) in [("Image 1, click to view", 2.0), ("Image 2, click to view", 3.0)] {
        crate::support::press_labelled(&mut app.rt, label);
        let [.., w, h] = crate::support::rect(&app.rt, "lightbox-image");
        assert!((w / h - ratio).abs() < 0.05, "{label} should open the matching saved prompt image, got {w}×{h}");
        crate::support::escape(&mut app.rt);
        settle(&mut app.rt);
    }
}

fn web_cases() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../crates/core/testdata/codex/web.json"))).unwrap()
}

/// Codex 0.177.1 starts each web search without its action. Hold the turn before the file can supply it.
fn web() -> Seed {
    let trace = "codex-wire/turn-tools-0.175.0";
    let wire = std::fs::read_to_string(format!("{}/{trace}.jsonl", crate::test_app::fixtures::FIXTURES)).unwrap();
    let reply = wire.lines().skip_while(|l| !l.contains("agentMessage")).take_while(|l| !l.contains("turn/completed")).collect::<Vec<_>>();
    let mut event: serde_json::Value = serde_json::from_str(reply[0]).unwrap();
    let mut lines = Vec::new();
    for (id, case) in web_cases().iter().enumerate() {
        for (method, mut item) in
            [("item/started", json!({"action":null, "query":"", "results":null})), ("item/completed", case["item"].clone())]
        {
            item["type"] = json!("webSearch");
            item["id"] = json!(id.to_string());
            event["msg"]["method"] = json!(method);
            event["msg"]["params"]["item"] = item;
            lines.push(event.to_string());
        }
    }
    let play =
        Replay::new(trace).edit(&reply.join("\n"), &lines.join("\n")).hold("search", "Rust Vec capacity").hold("ended", "turn/completed");
    crate::chat::codex::seed(play)
}

fn web_calls(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::codex::first_send(app, "Look up how a Rust Vec grows.");
    app.hold("search");
    app.pump_until("the pending web request", |rt| crate::support::elements(rt).has("tool-summary"));
    assert_eq!(crate::support::elements(&app.rt).text("tool-summary"), Some("Web request"));
    app.release("search");
    app.hold("ended");
    let count = web_cases().len();
    app.pump_until("all live web results", |rt| {
        rt.state.session().chat().is_some_and(|c| c.live.blocks().iter().filter(|b| b.result.is_some()).count() == count)
    });
    settle(&mut app.rt);
}

#[test]
fn web_calls_show_the_completed_action_and_open_its_input_and_results() {
    let mut app = web().start();
    web_calls(&mut app, crate::support::TALL);
    let cases = web_cases();
    let summaries = app
        .rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some("tool-summary"))
        .filter_map(|e| e.text)
        .collect::<Vec<_>>();
    assert_eq!(summaries, cases.iter().map(|c| c["summary"].as_str().unwrap()).collect::<Vec<_>>());
    for case in cases.into_iter().rev() {
        crate::support::press_last_labelled(&mut app.rt, "Show the web__run call");
        settle(&mut app.rt);
        let tree = crate::support::elements(&app.rt);
        assert_eq!(serde_json::from_str::<serde_json::Value>(tree.text("json").unwrap()).unwrap(), case["input"]);
        assert_eq!(tree.text("result"), case["output"].as_str());
    }
}

const BRIEF: &str = "Run the command echo child once and report its output.";

fn agent_brief() -> Seed {
    Seed::new().copy(|root, ids| {
        lay_out_codex(root, ids);
        let path = rollout(root, &ids["codex-spawn"]);
        let raw = std::fs::read_to_string(&path).unwrap();
        // Keep the recorded call and result paired, substituting a readable brief for the encrypted argument.
        let mut lines: Vec<_> = raw.lines().map(str::to_owned).collect();
        let line = lines.iter_mut().find(|line| line.contains(r#""name":"spawn_agent""#)).unwrap();
        let mut call: serde_json::Value = serde_json::from_str(line).unwrap();
        let mut args: serde_json::Value = serde_json::from_str(call["payload"]["arguments"].as_str().unwrap()).unwrap();
        args["message"] = json!(BRIEF);
        call["payload"]["arguments"] = json!(args.to_string());
        *line = call.to_string();
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    })
}

fn expanded_brief(app: &mut TestApp, _: (f32, f32)) {
    open(app, "codex-spawn");
    let shown = |app: &TestApp| app.rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(BRIEF));
    assert!(!shown(app), "the collapsed call names only the task");
    crate::support::press_labelled(&mut app.rt, "Show the spawn_agent call");
    settle(&mut app.rt);
    assert!(shown(app), "the expanded agent card must include its readable instructions");
}
