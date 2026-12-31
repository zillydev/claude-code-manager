//! Which commands start an agent, and in which folder.
use super::{
    shell::Action,
    words::{option, resolve},
};
use crate::store::opencode::is_cli;
use std::path::Path;

/// `opencode`'s subcommands that start no agent.
const OPENCODE_QUIET: [&str; 16] = [
    "api",
    "auth",
    "debug",
    "login",
    "machine",
    "mcp",
    "models",
    "pair",
    "plugin",
    "reload",
    "service",
    "session",
    "stats",
    "uninstall",
    "update",
    "upgrade",
];

/// Where an `opencode` command line starts an agent.
enum OpenCode<'a> {
    Nowhere,
    Here,
    Folder(&'a str),
    Unknown,
}

fn opencode(args: &[String]) -> OpenCode<'_> {
    let values = [
        "--server",
        "--session",
        "-s",
        "--prompt",
        "-p",
        "--log-level",
    ];
    let Some((word, rest, literal)) = operand(args, &values) else {
        return OpenCode::Here;
    };
    match word {
        // After `--` a subcommand's name is a folder too.
        _ if literal => OpenCode::Folder(word),
        // A request can start a session, in the folder its body names.
        "api" if !reads(rest) => OpenCode::Unknown,
        _ if OPENCODE_QUIET.contains(&word) => OpenCode::Nowhere,
        "acp" | "mini" | "run" | "serve" => OpenCode::Here,
        _ => OpenCode::Folder(word),
    }
}

/// Whether an `opencode api` request, a method and a path or an operation's name, only reads.
fn reads(request: &[String]) -> bool {
    let values = [
        "--data",
        "-d",
        "--header",
        "-H",
        "--param",
        "--server",
        "--log-level",
    ];
    operand(request, &values).is_none_or(|(word, ..)| {
        let method = word.to_ascii_lowercase();
        matches!(method.as_str(), "get" | "head")
            || word.ends_with(".get")
            || word.ends_with(".list")
    })
}

/// The first word that is no flag or flag's value, the words after it, and whether `--` came before.
fn operand<'a>(mut args: &'a [String], values: &[&str]) -> Option<(&'a str, &'a [String], bool)> {
    let mut literal = false;
    while let Some((word, rest)) = args.split_first() {
        if literal || !word.starts_with('-') {
            return Some((word, rest, literal));
        }
        literal = word == "--";
        let n = option(args, values).map_or(1, |(_, n)| n);
        args = args.get(n..).unwrap_or_default();
    }
    None
}

/// The agent `cmd` starts when run in `cwd`, if it starts one.
pub(super) fn launch(
    cmd: &str,
    args: &[String],
    cwd: Option<&Path>,
    home: &Path,
) -> Option<Action> {
    let cmd = if is_cli(cmd) { "opencode" } else { cmd };
    if !matches!(cmd, "claude" | "codex" | "agy" | "opencode") || probe(cmd, args) {
        return None;
    }
    let mut dir = cwd.map(Path::to_owned);
    match cmd {
        "codex" | "agy" => {
            let mut args = args;
            while !args.is_empty() && args[0] != "--" {
                if let Some((to, n)) = option(args, &["-C", "--cd", "--cwd"]) {
                    dir = resolve(dir.as_deref(), to, home);
                    args = args.get(n..).unwrap_or_default();
                } else {
                    args = &args[1..];
                }
            }
        }
        "opencode" => match opencode(args) {
            OpenCode::Folder(to) => dir = resolve(cwd, to, home),
            OpenCode::Unknown => dir = None,
            OpenCode::Here | OpenCode::Nowhere => (),
        },
        _ => (),
    }
    Some(Action::Launch(dir))
}

fn probe(cmd: &str, args: &[String]) -> bool {
    if args.iter().take_while(|v| *v != "--").any(|v| {
        matches!(v.as_str(), "-h" | "--help" | "-V" | "--version")
            || cmd == "opencode" && (v == "-v" || v.split('=').next() == Some("--completions"))
    }) {
        return true;
    }
    if cmd == "opencode" {
        return matches!(opencode(args), OpenCode::Nowhere);
    }
    matches!(
        (
            cmd,
            args.first().map(String::as_str),
            args.get(1).map(String::as_str)
        ),
        ("agy", Some("usage" | "models"), _)
            | ("codex", Some("debug"), Some("models" | "prompt-input"))
            | (
                "codex",
                Some("app-server"),
                Some("generate-json-schema" | "generate-ts")
            )
    )
}
