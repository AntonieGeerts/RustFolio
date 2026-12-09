//! template.php loading helpers: the template-enhancement output buffer
//! (`wp_before_include_template` → `wp_start_template_enhancement_output_buffer`),
//! `load_template()` actions, `locate_template()` through the resolver slot and the
//! `template_include` filter of the loader.

use rf_core::hooks::{add_action, add_filter};
use rf_core::{Ctx, Request, Value, json};
use rf_query::template::{
    TemplateChoice, TemplateResolver, include_template, load_template, locate_template,
    set_template_resolver, template_loader, wp_finalize_template_enhancement_output_buffer,
    wp_should_output_buffer_template_for_enhancement,
};
use std::sync::{Arc, Mutex};

struct Files;
impl TemplateResolver for Files {
    fn locate_template(&self, _ctx: &Ctx, names: &[String]) -> String {
        names
            .iter()
            .find(|n| n.as_str() == "index.php" || n.as_str() == "single.php")
            .map(|n| format!("/themes/t/{n}"))
            .unwrap_or_default()
    }
}

fn app() -> Arc<rf_core::App> {
    let mut b = rf_core::testing::offline_builder();
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_query::register(&mut b);
    set_template_resolver(&mut b, Arc::new(Files));
    b.build()
}

#[test]
fn enhancement_buffer_only_starts_with_filters() {
    let app = app();
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    assert!(!wp_should_output_buffer_template_for_enhancement(&ctx));
    include_template(&ctx, "/themes/t/index.php", |c| c.echo("plain"));
    assert_eq!(ctx.ob_level(), 0);
    assert_eq!(ctx.take_output(), "plain");

    let ctx = Ctx::new(app, Request::get("/"));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    add_filter(
        &ctx,
        "wp_template_enhancement_output_buffer",
        "t",
        10,
        |_, v, args| {
            json!(format!(
                "{}|{}",
                v.as_str().unwrap().to_uppercase(),
                args[0].as_str().unwrap()
            ))
        },
    );
    let s2 = seen.clone();
    add_action(
        &ctx,
        "wp_finalized_template_enhancement_output_buffer",
        "t",
        10,
        move |_, a| s2.lock().unwrap().push(a[0].as_str().unwrap().to_string()),
    );
    let s3 = seen.clone();
    add_action(
        &ctx,
        "wp_template_enhancement_output_buffer_started",
        "t",
        10,
        move |_, _| s3.lock().unwrap().push("started".into()),
    );
    include_template(&ctx, "/themes/t/index.php", |c| c.echo("<p>hi</p>"));
    assert_eq!(ctx.ob_level(), 1);
    assert_eq!(ctx.take_output(), "<P>HI</P>|<p>hi</p>");
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["started", "<P>HI</P>|<p>hi</p>"]
    );
}

#[test]
fn enhancement_buffer_skips_non_html_and_cleaning() {
    let app = app();
    let ctx = Ctx::new(app, Request::get("/"));
    add_filter(
        &ctx,
        "wp_template_enhancement_output_buffer",
        "t",
        10,
        |_, _, _| json!("FILTERED"),
    );
    assert_eq!(
        wp_finalize_template_enhancement_output_buffer(&ctx, "x", true),
        "x"
    );
    assert_eq!(
        wp_finalize_template_enhancement_output_buffer(&ctx, "x", false),
        "FILTERED"
    );
    ctx.header("Content-Type", "application/xhtml+xml ; charset=utf-8");
    assert_eq!(
        wp_finalize_template_enhancement_output_buffer(&ctx, "x", false),
        "FILTERED"
    );
    ctx.header("Content-Type", "application/json; charset=utf-8");
    assert_eq!(
        wp_finalize_template_enhancement_output_buffer(&ctx, "x", false),
        "x"
    );
}

#[test]
fn load_and_locate_template() {
    let app = app();
    let ctx = Ctx::new(app, Request::get("/"));
    assert_eq!(
        locate_template(&ctx, &["".into(), "page.php".into(), "index.php".into()]),
        "/themes/t/index.php"
    );
    let log = Arc::new(Mutex::new(Vec::<Value>::new()));
    for hook in ["wp_before_load_template", "wp_after_load_template"] {
        let l = log.clone();
        add_action(&ctx, hook, "t", 10, move |_, a| {
            l.lock().unwrap().push(json!([hook, a]))
        });
    }
    load_template(&ctx, "/themes/t/x.php", false, &json!({"a": 1}), |c| {
        c.echo("body")
    });
    assert_eq!(ctx.take_output(), "body");
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            json!(["wp_before_load_template", ["/themes/t/x.php", false, {"a": 1}]]),
            json!(["wp_after_load_template", ["/themes/t/x.php", false, {"a": 1}]]),
        ]
    );
    // No main query: every conditional is false, so the loader falls back to index.php
    // and then applies template_include.
    assert_eq!(
        template_loader(&ctx),
        TemplateChoice::Template("/themes/t/index.php".into())
    );
    add_filter(&ctx, "template_include", "t", 10, |_, v, _| {
        json!(format!("{}.inc", v.as_str().unwrap()))
    });
    assert_eq!(
        template_loader(&ctx),
        TemplateChoice::Template("/themes/t/index.php.inc".into())
    );
}
