//! Differential tests: Interactivity API directive processing recorded from PHP WordPress 7.1.5.
#![allow(clippy::type_complexity)]
mod common;
use common::fixture;
use rf_core::{Ctx, Value, testing::offline_app};
use rf_html::interactivity::*;
use rf_html::json::{JsonFlags, normalize_php_arrays, php_json_encode};

fn setup(ctx: &Ctx, case: &Value) {
    for (ns, st) in case["state"].as_object().cloned().unwrap_or_default() {
        wp_interactivity_state(ctx, Some(&ns), Some(&normalize_php_arrays(st.clone())));
    }
    for (ns, cf) in case["config"].as_object().cloned().unwrap_or_default() {
        wp_interactivity_config(ctx, &ns, Some(&normalize_php_arrays(cf.clone())));
    }
    for d in case["derived"].as_array().unwrap() {
        let ns = d["ns"].as_str().unwrap();
        let path = d["path"].as_str().unwrap();
        if let Some(ret) = d.get("returns") {
            let ret = normalize_php_arrays(ret.clone());
            wp_interactivity_state_derived(ctx, ns, path, move |_| ret.clone());
        } else if let Some(key) = d.get("context_key").and_then(|v| v.as_str()) {
            let key = key.to_string();
            wp_interactivity_state_derived(ctx, ns, path, move |ctx| {
                wp_interactivity_get_context(ctx, None)
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null)
            });
        } else if let Some(key) = d.get("state_key").and_then(|v| v.as_str()) {
            let key = key.to_string();
            wp_interactivity_state_derived(ctx, ns, path, move |ctx| {
                wp_interactivity_state(ctx, None, None)
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null)
            });
        } else {
            wp_interactivity_state_derived(ctx, ns, path, |ctx| {
                wp_interactivity_get_element(ctx)
                    .and_then(|e| e["attributes"].get("id").cloned())
                    .unwrap_or(Value::Null)
            });
        }
    }
}

#[test]
fn interactivity_matches_wordpress() {
    run_fixture("iapi_cases.json", "iapi_expected.json");
}

/// Randomized directive markup (tests/gen/fuzz/iapi.py, see tests/gen/make_fuzz_fixtures.py).
#[test]
fn interactivity_fuzz_matches_wordpress() {
    run_fixture("fuzz_iapi_cases.json", "fuzz_iapi_expected.json");
}

fn run_fixture(cases: &str, expected: &str) {
    let cases = fixture(cases);
    let expected = fixture(expected);
    let app = offline_app();
    let mut failures = 0;
    for (i, (case, exp)) in cases
        .as_array()
        .unwrap()
        .iter()
        .zip(expected.as_array().unwrap())
        .enumerate()
    {
        let ctx = Ctx::cli(app.clone());
        // The reference install (wp_eval) is served at http://127.0.0.1:8082 and the runner's
        // REQUEST_URI is "/"; `get_self_link()` reads the `home` option.
        rf_core::hooks::add_filter(&ctx, "pre_option_home", "test", 10, |_, _, _| {
            Value::String("http://127.0.0.1:8082".into())
        });
        setup(&ctx, case);
        let html = wp_interactivity_process_directives(&ctx, case["html"].as_str().unwrap());
        let data = filter_script_module_interactivity_data(&ctx, Value::Array(vec![]));
        let json = if rf_core::php::truthy(&data) {
            php_json_encode(&data, JsonFlags::SCRIPT_MODULE_DATA)
        } else {
            String::new()
        };
        let got = serde_json::json!([html, json]);
        if &got != exp {
            failures += 1;
            if failures <= 12 {
                eprintln!("CASE {i}: {}", case["html"]);
                eprintln!("  expected: {}", exp);
                eprintln!("  got:      {}", got);
            }
        }
    }
    assert_eq!(failures, 0, "{failures} interactivity cases mismatched");
}

/// `data_wp_router_region_processor()`: the first router region seeds `core/router` state with
/// `get_self_link()` and registers, fills and enqueues the router animation style (through
/// rf-assets' bridge actions), exactly once per request.
#[test]
fn router_region_enqueues_animation_style_once() {
    use std::sync::{Arc, Mutex};
    let app = offline_app();
    let ctx = Ctx::cli(app);
    rf_core::hooks::add_filter(&ctx, "pre_option_home", "test", 10, |_, _, _| {
        Value::String("http://example.org".into())
    });
    let calls: Arc<Mutex<Vec<(String, Vec<Value>)>>> = Arc::default();
    for tag in [
        "rf_register_style",
        "rf_add_inline_style",
        "rf_enqueue_style",
        "rf_interactivity_router_region_processed",
    ] {
        let calls = calls.clone();
        rf_core::hooks::add_action(&ctx, tag, "test", 10, move |_, a| {
            calls.lock().unwrap().push((tag.to_string(), a.to_vec()));
        });
    }
    let html = r#"<div data-wp-interactive="x" data-wp-router-region="main">a</div><div data-wp-interactive="x" data-wp-router-region="other">b</div>"#;
    assert_eq!(wp_interactivity_process_directives(&ctx, html), html);
    let calls = calls.lock().unwrap();
    let tags: Vec<&str> = calls.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        tags,
        [
            "rf_register_style",
            "rf_add_inline_style",
            "rf_enqueue_style",
            "rf_interactivity_router_region_processed"
        ]
    );
    assert_eq!(calls[0].1[0], ROUTER_ANIMATIONS_STYLE_HANDLE);
    assert_eq!(calls[0].1[1], Value::Bool(false));
    assert_eq!(calls[1].1[1], get_router_animation_styles());
    assert_eq!(calls[2].1[0], ROUTER_ANIMATIONS_STYLE_HANDLE);
    assert!(
        ctx.st::<InteractivityApi>()
            .borrow()
            .has_processed_router_region()
    );
    let state = wp_interactivity_state(&ctx, Some("core/router"), None);
    assert_eq!(state["url"], "http://example.org/");
}
