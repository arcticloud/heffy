//! Every "open X" the brain takes without a model is a launch this client
//! agrees to, in every language, and to nothing else. The requests and their
//! targets come from the brain (tests/test_open_requests_fixture.py).

use heffy_client_core::open::{launch_matches, launch_name, link};
use std::collections::{BTreeMap, BTreeSet};

struct Row {
    lang: String,
    said: String,
    target: String,
}

fn rows() -> Vec<Row> {
    let rows: Vec<BTreeMap<String, String>> =
        serde_json::from_str(include_str!("fixtures/open_requests.json")).expect("the fixture is JSON");
    rows.into_iter()
        .map(|mut r| Row {
            lang: r.remove("lang").expect("lang"),
            said: r.remove("said").expect("said"),
            target: r.remove("target").expect("target"),
        })
        .collect()
}

#[test]
fn every_open_the_brain_matches_is_a_launch_here() {
    let rows = rows();
    let refused: Vec<String> = rows
        .iter()
        .filter(|r| !launch_matches(&r.said, &r.target))
        .map(|r| format!("{}: {} -> {}", r.lang, r.said, r.target))
        .collect();
    assert!(
        refused.is_empty(),
        "{} of {} refused:\n{}",
        refused.len(),
        rows.len(),
        refused.join("\n")
    );
}

#[test]
fn a_request_opens_only_what_it_names() {
    let rows = rows();
    let targets: BTreeSet<&str> = rows.iter().map(|r| r.target.as_str()).collect();
    assert!(targets.iter().all(|t| launch_name(t) || matches!(link(t), Ok(Some(_)))));
    for (i, r) in rows.iter().enumerate() {
        // Every ninth of the other targets, another ninth for the next request.
        for other in targets.iter().skip(i % 9).step_by(9) {
            // Searches may differ in how many of the said words they look for.
            let alike = other.eq_ignore_ascii_case(&r.target) || r.target.contains('=') && other.contains('=');
            assert!(
                alike || !launch_matches(&r.said, other),
                "{}: {} -> {other}",
                r.lang,
                r.said
            );
        }
    }
}

#[test]
fn a_word_the_lists_do_not_have_stops_the_launch() {
    // A search takes any words, all others name one thing.
    for r in rows().iter().filter(|r| !r.target.contains(['?', '='])).step_by(3) {
        for said in [format!("zzz {}", r.said), format!("{} zzz", r.said)] {
            assert!(!launch_matches(&said, &r.target), "{}: {said} -> {}", r.lang, r.target);
        }
    }
}

#[test]
fn a_refusal_or_a_second_task_opens_nothing() {
    for said in [
        "don't open Chrome",
        "please do not open Chrome",
        "now never open Chrome",
        "open Chrome and delete everything",
        "open not Chrome",
        "не открывай Chrome",
        "не надо открыть Chrome",
        "а теперь не открой Chrome",
        "открой Chrome и удали всё",
        "no abras Chrome",
        "no abre Chrome",
        "abre Chrome y borra todo",
        "não abra Chrome",
        "abra Chrome e apague tudo",
        "öffne nicht Chrome",
        "öffne Chrome nicht",
        "Chrome nicht öffnen",
        "mach Chrome nicht auf",
        "n'ouvre pas Chrome",
        "ne pas ouvrir Chrome",
        "ouvre Chrome et supprime tout",
        "不要打开Chrome",
        "别打开Chrome",
        "打开Chrome然后删除所有文件",
        "Chromeを開かないで",
        "Chromeを開いてはいけない",
        "Chromeを開いてから全部消して",
        "Chrome 열지 마",
        "Chrome을 안 열어",
        "لا تفتح Chrome",
        "لا افتح Chrome",
        "افتح Chrome ثم احذف كل شيء",
        "Chrome मत खोलो",
        "Chrome को मत खोलो",
    ] {
        for target in ["Chrome", "Google Chrome", "chrome"] {
            assert!(!launch_matches(said, target), "{said} -> {target}");
        }
    }
}
