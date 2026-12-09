//! Shared differential-test interpreter: replays op scripts (see tests/gen/*.py) against the
//! Rust processors and compares with results recorded from PHP WordPress (tests/fixtures).
#![allow(dead_code)]

use rf_html::*;
use serde_json::{Value, json};

pub fn fixture(name: &str) -> Value {
    // `RF_FIXTURE_DIR` lets ad-hoc (e.g. fuzz-generated) case files be replayed.
    let dir = std::env::var("RF_FIXTURE_DIR")
        .unwrap_or_else(|_| format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR")));
    let p = format!("{dir}/{name}");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixture")).expect("json")
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn opt_s(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

fn attr(v: Option<AttributeValue>) -> Value {
    match v {
        None => Value::Null,
        Some(a) => a.to_value(),
    }
}

pub fn query(v: Option<&Value>) -> Option<TagQuery> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => t.as_str().into_tag_query(),
        Some(Value::Object(m)) => {
            let mut q = TagQuery::new();
            if let Some(Value::String(t)) = m.get("tag_name") {
                q.tag_name = Some(t.clone());
            }
            if let Some(Value::String(t)) = m.get("class_name") {
                q.class_name = Some(t.clone());
            }
            if let Some(Value::Number(n)) = m.get("match_offset") {
                q.match_offset = n.as_i64();
            }
            if let Some(Value::String(t)) = m.get("tag_closers") {
                q.visit_closers = t == "visit";
            }
            if let Some(Value::Array(b)) = m.get("breadcrumbs") {
                q.breadcrumbs = Some(b.iter().map(s).collect());
            }
            Some(q)
        }
        _ => None,
    }
}

fn set_value(v: &Value) -> SetAttributeValue {
    match v {
        Value::Bool(b) => SetAttributeValue::Bool(*b),
        other => SetAttributeValue::Str(s(other)),
    }
}

/// The processor API surface exercised by the op scripts.
pub trait Target {
    fn next_tag_q(&mut self, q: Option<TagQuery>) -> bool;
    fn next_token(&mut self) -> bool;
    fn get_tag(&mut self) -> Option<String>;
    fn get_token_type(&mut self) -> Option<String>;
    fn get_token_name(&mut self) -> Option<String>;
    fn is_tag_closer(&mut self) -> bool;
    fn has_self_closing_flag(&mut self) -> bool;
    fn get_modifiable_text(&mut self) -> String;
    fn get_comment_type(&mut self) -> Option<CommentType>;
    fn get_full_comment_text(&mut self) -> Option<String>;
    fn get_attribute(&mut self, n: &str) -> Option<AttributeValue>;
    fn get_attribute_names_with_prefix(&mut self, p: &str) -> Option<Vec<String>>;
    fn set_attribute(&mut self, n: &str, v: SetAttributeValue) -> bool;
    fn remove_attribute(&mut self, n: &str) -> bool;
    fn add_class(&mut self, c: &str) -> bool;
    fn remove_class(&mut self, c: &str) -> bool;
    fn has_class(&mut self, c: &str) -> Option<bool>;
    fn class_list(&mut self) -> Option<Vec<String>>;
    fn set_bookmark(&mut self, n: &str) -> bool;
    fn seek(&mut self, n: &str) -> bool;
    fn release_bookmark(&mut self, n: &str) -> bool;
    fn get_updated_html(&mut self) -> String;
    fn set_modifiable_text(&mut self, t: &str) -> bool;
    fn paused_at_incomplete_token(&mut self) -> bool;
    fn extra(&mut self) -> Vec<Value> {
        vec![]
    }
    fn last_error(&mut self) -> Value {
        Value::Null
    }
    fn other_op(&mut self, name: &str, _args: &[Value]) -> Value {
        panic!("unknown op {name}")
    }
}

impl Target for TagProcessor {
    fn next_tag_q(&mut self, q: Option<TagQuery>) -> bool {
        TagProcessor::next_tag(self, q)
    }
    fn next_token(&mut self) -> bool {
        TagProcessor::next_token(self)
    }
    fn get_tag(&mut self) -> Option<String> {
        TagProcessor::get_tag(self)
    }
    fn get_token_type(&mut self) -> Option<String> {
        TagProcessor::get_token_type(self)
    }
    fn get_token_name(&mut self) -> Option<String> {
        TagProcessor::get_token_name(self)
    }
    fn is_tag_closer(&mut self) -> bool {
        TagProcessor::is_tag_closer(self)
    }
    fn has_self_closing_flag(&mut self) -> bool {
        TagProcessor::has_self_closing_flag(self)
    }
    fn get_modifiable_text(&mut self) -> String {
        TagProcessor::get_modifiable_text(self)
    }
    fn get_comment_type(&mut self) -> Option<CommentType> {
        TagProcessor::get_comment_type(self)
    }
    fn get_full_comment_text(&mut self) -> Option<String> {
        TagProcessor::get_full_comment_text(self)
    }
    fn get_attribute(&mut self, n: &str) -> Option<AttributeValue> {
        TagProcessor::get_attribute(self, n)
    }
    fn get_attribute_names_with_prefix(&mut self, p: &str) -> Option<Vec<String>> {
        TagProcessor::get_attribute_names_with_prefix(self, p)
    }
    fn set_attribute(&mut self, n: &str, v: SetAttributeValue) -> bool {
        TagProcessor::set_attribute(self, n, v)
    }
    fn remove_attribute(&mut self, n: &str) -> bool {
        TagProcessor::remove_attribute(self, n)
    }
    fn add_class(&mut self, c: &str) -> bool {
        TagProcessor::add_class(self, c)
    }
    fn remove_class(&mut self, c: &str) -> bool {
        TagProcessor::remove_class(self, c)
    }
    fn has_class(&mut self, c: &str) -> Option<bool> {
        TagProcessor::has_class(self, c)
    }
    fn class_list(&mut self) -> Option<Vec<String>> {
        Some(TagProcessor::class_list(self))
    }
    fn set_bookmark(&mut self, n: &str) -> bool {
        TagProcessor::set_bookmark(self, n)
    }
    fn seek(&mut self, n: &str) -> bool {
        TagProcessor::seek(self, n)
    }
    fn release_bookmark(&mut self, n: &str) -> bool {
        TagProcessor::release_bookmark(self, n)
    }
    fn get_updated_html(&mut self) -> String {
        TagProcessor::get_updated_html(self)
    }
    fn set_modifiable_text(&mut self, t: &str) -> bool {
        TagProcessor::set_modifiable_text(self, t)
    }
    fn paused_at_incomplete_token(&mut self) -> bool {
        TagProcessor::paused_at_incomplete_token(self)
    }
    fn other_op(&mut self, name: &str, args: &[Value]) -> Value {
        match name {
            "get_doctype_info" => match TagProcessor::get_doctype_info(self) {
                Some(d) => json!([
                    d.name,
                    d.public_identifier,
                    d.system_identifier,
                    d.indicated_compatibility_mode
                ]),
                None => Value::Null,
            },
            "get_qualified_tag_name" => opt_s(TagProcessor::get_qualified_tag_name(self)),
            "get_qualified_attribute_name" => opt_s(TagProcessor::get_qualified_attribute_name(
                self,
                &s(&args[0]),
            )),
            "change_parsing_namespace" => {
                json!(TagProcessor::change_parsing_namespace(self, &s(&args[0])))
            }
            "get_namespace" => json!(TagProcessor::get_namespace(self).as_str()),
            _ => panic!("unknown op {name}"),
        }
    }
}

pub fn dump_token<T: Target>(p: &mut T) -> Value {
    let mut attrs = Vec::new();
    if let Some(names) = p.get_attribute_names_with_prefix("") {
        for n in names {
            let v = attr(p.get_attribute(&n));
            attrs.push(json!([n, v]));
        }
    }
    let mut row = vec![
        opt_s(p.get_token_type()),
        opt_s(p.get_token_name()),
        json!(p.is_tag_closer()),
        json!(p.get_modifiable_text()),
        p.get_comment_type()
            .map(|c| json!(c.as_str()))
            .unwrap_or(Value::Null),
        Value::Array(attrs),
        json!(p.has_self_closing_flag()),
        opt_s(p.get_full_comment_text()),
    ];
    row.extend(p.extra());
    Value::Array(row)
}

pub fn run_ops<T: Target>(p: &mut T, ops: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for op in ops {
        let op = op.as_array().unwrap();
        let name = op[0].as_str().unwrap();
        let args = &op[1..];
        let v = match name {
            "dump" => {
                let mut rows = Vec::new();
                while p.next_token() {
                    rows.push(dump_token(p));
                }
                let paused = p.paused_at_incomplete_token();
                let err = p.last_error();
                rows.push(json!(["END", paused, err]));
                Value::Array(rows)
            }
            "token" => dump_token(p),
            "next_tag_loop" => {
                let q = query(args.first());
                let mut rows = Vec::new();
                while p.next_tag_q(q.clone()) {
                    rows.push(dump_token(p));
                }
                Value::Array(rows)
            }
            "next_tag" => json!(p.next_tag_q(query(args.first()))),
            "next_token" => json!(p.next_token()),
            "get_tag" => opt_s(p.get_tag()),
            "get_token_type" => opt_s(p.get_token_type()),
            "get_token_name" => opt_s(p.get_token_name()),
            "is_tag_closer" => json!(p.is_tag_closer()),
            "has_self_closing_flag" => json!(p.has_self_closing_flag()),
            "get_modifiable_text" => json!(p.get_modifiable_text()),
            "get_comment_type" => p
                .get_comment_type()
                .map(|c| json!(c.as_str()))
                .unwrap_or(Value::Null),
            "get_full_comment_text" => opt_s(p.get_full_comment_text()),
            "get_attribute" => attr(p.get_attribute(&s(&args[0]))),
            "get_attribute_names_with_prefix" => p
                .get_attribute_names_with_prefix(&s(&args[0]))
                .map(|v| json!(v))
                .unwrap_or(Value::Null),
            "set_attribute" => json!(p.set_attribute(&s(&args[0]), set_value(&args[1]))),
            "remove_attribute" => json!(p.remove_attribute(&s(&args[0]))),
            "add_class" => json!(p.add_class(&s(&args[0]))),
            "remove_class" => json!(p.remove_class(&s(&args[0]))),
            "has_class" => p
                .has_class(&s(&args[0]))
                .map(|b| json!(b))
                .unwrap_or(Value::Null),
            "class_list" => p.class_list().map(|v| json!(v)).unwrap_or(Value::Null),
            "set_bookmark" => json!(p.set_bookmark(&s(&args[0]))),
            "seek" => json!(p.seek(&s(&args[0]))),
            "release_bookmark" => json!(p.release_bookmark(&s(&args[0]))),
            "get_updated_html" => json!(p.get_updated_html()),
            "set_modifiable_text" => json!(p.set_modifiable_text(&s(&args[0]))),
            "paused_at_incomplete_token" => json!(p.paused_at_incomplete_token()),
            other => p.other_op(other, args),
        };
        out.push(v);
    }
    out.push(json!(p.get_updated_html()));
    out
}

/// Compares and reports all mismatching cases (panics at the end if any).
pub fn compare_all(cases: &Value, expected: &Value, mut run: impl FnMut(&Value) -> Value) {
    let cases = cases.as_array().unwrap();
    let expected = expected.as_array().unwrap();
    assert_eq!(cases.len(), expected.len());
    let mut failures = 0;
    for (i, (c, e)) in cases.iter().zip(expected).enumerate() {
        let got = run(c);
        if &got != e {
            failures += 1;
            if failures <= 15 {
                eprintln!("CASE {i} MISMATCH html={:?} ops={}", c["html"], c["ops"]);
                eprintln!("  expected: {}", e);
                eprintln!("  got:      {}", got);
            }
        }
    }
    assert_eq!(
        failures,
        0,
        "{failures} of {} cases mismatched",
        cases.len()
    );
}
