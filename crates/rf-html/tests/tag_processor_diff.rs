//! Differential tests: WP_HTML_Tag_Processor behaviour recorded from PHP WordPress 7.1.5.
mod common;
use common::*;
use rf_html::TagProcessor;

#[test]
fn tag_processor_matches_wordpress() {
    let cases = fixture("tag_cases.json");
    let expected = fixture("tag_expected.json");
    compare_all(&cases, &expected, |c| {
        let mut p = TagProcessor::new(c["html"].as_str().unwrap());
        serde_json::Value::Array(run_ops(&mut p, c["ops"].as_array().unwrap()))
    });
}

/// Randomized markup and operation scripts (tests/gen/fuzz/, see tests/gen/make_fuzz_fixtures.py):
/// token soup, attribute/class updates with tricky names and URLs, character references.
#[test]
fn tag_processor_fuzz_matches_wordpress() {
    let cases = fixture("fuzz_tag_cases.json");
    let expected = fixture("fuzz_tag_expected.json");
    compare_all(&cases, &expected, |c| {
        let mut p = TagProcessor::new(c["html"].as_str().unwrap());
        serde_json::Value::Array(run_ops(&mut p, c["ops"].as_array().unwrap()))
    });
}
