use std::path::PathBuf;

use polymark_core::{Converted, Input, Output, Result, cast, clean, report};
use serde_json::Value;

fn corpus() -> Value {
    let path = std::env::var_os("POLYMARK_CORPUS")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/cases.json"), PathBuf::from);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let corpus: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));

    assert_eq!(corpus["format"], 2, "{}: corpus format", path.display());
    corpus
}

fn input(case: &Value) -> String {
    let text = case["input"].as_str().expect("input");
    let repeat = case.get("repeat").map_or(1, |n| usize::try_from(n.as_u64().expect("repeat")).expect("usize"));

    let prefix = case["prefix"].as_str().unwrap_or("");
    let suffix = case["suffix"].as_str().unwrap_or("");
    format!("{prefix}{}{suffix}", text.repeat(repeat))
}

fn cases<'a>(corpus: &'a Value, kind: &str) -> &'a [Value] {
    let cases = corpus[kind].as_array().unwrap_or_else(|| panic!("{kind}: array expected"));

    assert!(!cases.is_empty(), "{kind}: no cases");
    cases
}

#[test]
fn cast_cases() {
    let corpus = corpus();

    for case in cases(&corpus, "cast") {
        let from = Input::parse(case["from"].as_str().expect("from")).expect("known input");
        let to = Output::parse(case["to"].as_str().expect("to")).expect("known output");
        assert_case(case, &cast(&input(case), from, to));
    }
}

#[test]
fn clean_cases() {
    let corpus = corpus();

    for case in cases(&corpus, "clean") {
        assert_case(case, &clean(&input(case)));
    }
}

fn assert_case(case: &Value, outcome: &Result<Converted>) {
    let got: Value = serde_json::from_str(&report(outcome)).expect("report JSON");
    assert_eq!(got, case["want"], "{}", case["name"]);
}
