//! What a query leaves of the list OpenCode 2.6.7 gives for its own two vendors, what it marks, and how it is typed.

use super::super::tests::own_vendors;
use super::super::{Menu, menu_rows};
use super::*;

/// The names `query` leaves, in the list's order.
fn found(query: &str) -> Vec<String> {
    let rows = menu_rows(&own_vendors(), None);
    let menu = Menu { query: query.to_owned(), ..Menu::default() };
    menu.listed(&rows, None).into_iter().map(|at| rows[at].label.clone()).collect()
}

fn marked<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
    hits(text, query).into_iter().map(|hit| &text[hit]).collect()
}

#[test]
fn a_query_finds_the_starts_of_words_never_their_insides() {
    let deepseek = ["DeepSeek V4 Pro", "DeepSeek V4.1 Flash", "DeepSeek V4.1 Flash Fast", "DeepSeek V4.1 Flash Free"];
    assert_eq!(found("de"), deepseek, "not every id by its `opencode`");
    assert_eq!(found("6"), ["GPT 6 Luna"], "no 5.6, no V2.6");
    assert_eq!(found("max"), ["Qwen3.8 Max", "Qwen4 Max"], "no MiniMax");
    assert_eq!(found("4.1"), deepseek[1..], "a word starts where a letter meets a digit");
    assert_eq!(found("mistral"), [""; 0]);
}

#[test]
fn every_part_of_a_query_counts_whatever_it_is_split_by() {
    let kimi = ["Kimi K3.1 Pro", "Kimi K3.1 Pro Fast"];
    for query in ["kimi pro", "KIMI-PRO", "pro kimi ", "opencode-go/kimi-k3.1-pro", "go kimi 3.1"] {
        assert_eq!(found(query), kimi, "{query}");
    }
    assert_eq!(found("zen").len(), 9, "a vendor's name finds all it serves");
    assert_eq!(found("zen kimi"), [""; 0]);
    assert_eq!(found("-").len(), own_vendors().len(), "nothing to look for yet");
}

#[test]
fn what_is_found_is_marked_wherever_a_word_starts_with_it() {
    assert_eq!(marked("DeepSeek V4.1 Flash Fast", "f"), ["F", "F"]);
    assert_eq!(marked("OpenCode Zen", "zen flash"), ["Zen"]);
    assert_eq!(marked("opencode-go/kimi-k3.1-pro", "kimi 3.1"), ["kimi", "3.1"]);
    assert_eq!(marked("Kimi K3", "k ki"), ["Ki", "K"], "one mark where two parts meet");
    assert_eq!(marked("MiniMax M3", "max"), [""; 0]);
    assert_eq!(marked("Ünï İstanbul", "ÜNÏ"), ["Ünï"], "marks fall between characters");
}

#[test]
fn an_id_explains_a_row_only_when_name_and_vendor_do_not() {
    let rows = menu_rows(&own_vendors(), None);
    let pickle = rows.iter().find(|r| r.value == "opencode/big-pickle").unwrap();
    let explained = |query: &str| (finds(pickle, query), found_by_id(pickle, query));
    assert_eq!(explained("pickle zen"), (true, false));
    assert_eq!(explained(""), (true, false));
    let custom = menu_rows(&own_vendors(), Some("openrouter/z-ai/glm-5.2")).swap_remove(0);
    assert_eq!((finds(&custom, "openrouter glm"), found_by_id(&custom, "openrouter glm")), (true, true));
}

#[test]
fn a_query_is_one_line_however_it_comes() {
    assert_eq!(typed("kimi", " "), "kimi ");
    assert_eq!(typed("kimi ", " "), "kimi ", "one space is enough");
    assert_eq!(typed("", " "), "", "a space alone looks for nothing");
    assert_eq!(typed("", "\n opencode-go/kimi-k3\r\n"), "opencode-go/kimi-k3 ");
    assert_eq!(typed("a", &"é".repeat(5000)).chars().count(), QUERY_MAX);
}

#[test]
fn erasing_takes_a_character_a_word_or_everything() {
    assert_eq!(erased("kimi é", Erase::Char), "kimi ");
    assert_eq!(erased("opencode-go/kimi", Erase::Word), "opencode-go/");
    assert_eq!(erased("opencode-go/ ", Erase::Word), "opencode-");
    assert_eq!(erased("kimi", Erase::Word), "");
    assert_eq!(erased("kimi pro", Erase::All), "");
    assert_eq!(erased("", Erase::Char), "");
}
