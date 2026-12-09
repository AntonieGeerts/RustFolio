//! Differential tests: WP_HTML_Processor behaviour recorded from PHP WordPress 7.1.5
//! (fragment parser, full parser, normalize, breadcrumbs, bookmarks, serialization).
mod common;
use common::*;
use rf_html::{AttributeValue, CommentType, HtmlProcessor, SetAttributeValue, TagQuery};
use serde_json::{Value, json};

fn opt_s(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

impl Target for HtmlProcessor {
    fn next_tag_q(&mut self, q: Option<TagQuery>) -> bool {
        HtmlProcessor::next_tag(self, q)
    }
    fn next_token(&mut self) -> bool {
        HtmlProcessor::next_token(self)
    }
    fn get_tag(&mut self) -> Option<String> {
        HtmlProcessor::get_tag(self)
    }
    fn get_token_type(&mut self) -> Option<String> {
        HtmlProcessor::get_token_type(self)
    }
    fn get_token_name(&mut self) -> Option<String> {
        HtmlProcessor::get_token_name(self)
    }
    fn is_tag_closer(&mut self) -> bool {
        HtmlProcessor::is_tag_closer(self)
    }
    fn has_self_closing_flag(&mut self) -> bool {
        HtmlProcessor::has_self_closing_flag(self)
    }
    fn get_modifiable_text(&mut self) -> String {
        HtmlProcessor::get_modifiable_text(self)
    }
    fn get_comment_type(&mut self) -> Option<CommentType> {
        HtmlProcessor::get_comment_type(self)
    }
    fn get_full_comment_text(&mut self) -> Option<String> {
        HtmlProcessor::get_full_comment_text(self)
    }
    fn get_attribute(&mut self, n: &str) -> Option<AttributeValue> {
        HtmlProcessor::get_attribute(self, n)
    }
    fn get_attribute_names_with_prefix(&mut self, p: &str) -> Option<Vec<String>> {
        HtmlProcessor::get_attribute_names_with_prefix(self, p)
    }
    fn set_attribute(&mut self, n: &str, v: SetAttributeValue) -> bool {
        HtmlProcessor::set_attribute(self, n, v)
    }
    fn remove_attribute(&mut self, n: &str) -> bool {
        HtmlProcessor::remove_attribute(self, n)
    }
    fn add_class(&mut self, c: &str) -> bool {
        HtmlProcessor::add_class(self, c)
    }
    fn remove_class(&mut self, c: &str) -> bool {
        HtmlProcessor::remove_class(self, c)
    }
    fn has_class(&mut self, c: &str) -> Option<bool> {
        HtmlProcessor::has_class(self, c)
    }
    fn class_list(&mut self) -> Option<Vec<String>> {
        HtmlProcessor::class_list(self)
    }
    fn set_bookmark(&mut self, n: &str) -> bool {
        HtmlProcessor::set_bookmark(self, n)
    }
    fn seek(&mut self, n: &str) -> bool {
        HtmlProcessor::seek(self, n)
    }
    fn release_bookmark(&mut self, n: &str) -> bool {
        HtmlProcessor::release_bookmark(self, n)
    }
    fn get_updated_html(&mut self) -> String {
        HtmlProcessor::get_updated_html(self)
    }
    fn set_modifiable_text(&mut self, t: &str) -> bool {
        HtmlProcessor::set_modifiable_text(self, t)
    }
    fn paused_at_incomplete_token(&mut self) -> bool {
        HtmlProcessor::paused_at_incomplete_token(self)
    }
    fn extra(&mut self) -> Vec<Value> {
        vec![
            json!(self.get_breadcrumbs()),
            json!(self.get_current_depth()),
            json!(self.get_namespace().as_str()),
        ]
    }
    fn last_error(&mut self) -> Value {
        self.get_last_error()
            .map(|e| json!(e))
            .unwrap_or(Value::Null)
    }
    fn other_op(&mut self, name: &str, args: &[Value]) -> Value {
        match name {
            "get_breadcrumbs" => json!(self.get_breadcrumbs()),
            "get_current_depth" => json!(self.get_current_depth()),
            "get_last_error" => self.last_error(),
            "get_namespace" => json!(self.get_namespace().as_str()),
            "has_bookmark" => json!(self.has_bookmark(args[0].as_str().unwrap())),
            "serialize" => opt_s(self.serialize()),
            "expects_closer" => self
                .expects_closer(None)
                .map(|b| json!(b))
                .unwrap_or(Value::Null),
            "get_qualified_tag_name" => opt_s(self.get_qualified_tag_name()),
            "get_qualified_attribute_name" => {
                opt_s(self.get_qualified_attribute_name(args[0].as_str().unwrap()))
            }
            "matches_breadcrumbs" => {
                let crumbs: Vec<&str> = args[0]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                json!(self.matches_breadcrumbs(&crumbs))
            }
            _ => panic!("unknown op {name}"),
        }
    }
}

#[test]
fn html_processor_matches_wordpress() {
    run_fixture("html_cases.json", "html_expected.json");
}

/// Randomized token soup and well-formed-ish documents (tests/gen/fuzz/, see
/// tests/gen/make_fuzz_fixtures.py) through the fragment and full parsers.
#[test]
fn html_processor_fuzz_matches_wordpress() {
    run_fixture("fuzz_html_cases.json", "fuzz_html_expected.json");
}

fn run_fixture(cases: &str, expected: &str) {
    let cases = fixture(cases);
    let expected = fixture(expected);
    compare_all(&cases, &expected, |c| {
        let html = c["html"].as_str().unwrap();
        let p = match c["kind"].as_str().unwrap() {
            "normalize" => return json!([HtmlProcessor::normalize(html)]),
            "full" => HtmlProcessor::create_full_parser(html, "UTF-8"),
            _ => HtmlProcessor::create_fragment(html),
        };
        let Some(mut p) = p else {
            return json!(["NULL-PROCESSOR"]);
        };
        Value::Array(run_ops(&mut p, c["ops"].as_array().unwrap()))
    });
}
