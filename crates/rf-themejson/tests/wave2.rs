//! Wave-2 behaviour of rf-themejson, checked against the reference PHP WordPress 7.1.5
//! (expected values captured with `/var/www/wprust/reference/wp-php`).

use rf_core::http::Request;
use rf_core::{Ctx, Value, json};
use rf_themejson::theme_env::{self, ThemeEnv, current_theme_supports, current_theme_supports_args};

/// PHP:
/// ```php
/// $_wp_theme_features = array("post-thumbnails"=>array(array("post")), "html5"=>array(array("script","style")),
///   "custom-logo"=>array(array("width"=>10,"flex-height"=>true,"flex-width"=>false)),
///   "custom-header"=>array(array("uploads"=>true)), "editor-styles"=>true, "align-wide"=>true);
/// add_filter("current_theme_supports-align-wide", function($v,$args,$stored) use (&$seen){
///   $seen[]=array($v,$args,$stored); return count($args)===0 ? "yes" : false; },10,3);
/// ```
/// → `[true,true,false,true,false,true,false,false,true,true,true,"yes",false,false]`,
/// `$seen` = `[[true,[],true],[true,["x"],true]]`.
#[test]
fn current_theme_supports_args_and_filter_match_php() {
    let app = rf_core::testing::offline_app();
    let ctx = Ctx::new(app, Request::get("/"));
    let features: Value = json!({"post-thumbnails":[["post"]],"html5":[["script","style"]],"custom-logo":[{"width":10,"flex-height":true,"flex-width":false}],"custom-header":[{"uploads":true}],"editor-styles":true,"align-wide":true});
    let mut env = ThemeEnv::default();
    for (k, v) in features.as_object().unwrap() {
        env.theme_supports.insert(k.clone(), v.clone());
    }
    theme_env::set_theme_env(&ctx, env);
    // Hook callbacks must be Send + Sync: the calls are recorded in request state.
    rf_core::hooks::add_filter(&ctx, "current_theme_supports-align-wide", "rf-test", 10, |ctx, v, args| {
        ctx.st::<Seen>().borrow_mut().0.push(json!([v, args[0], args[1]]));
        let n = args[0].as_array().map_or(0, Vec::len);
        if n == 0 { json!("yes") } else { json!(false) }
    });
    let x = json!("x");
    let r = vec![
        current_theme_supports(&ctx, "post-thumbnails"),
        current_theme_supports_args(&ctx, "post-thumbnails", &[json!("post")]),
        current_theme_supports_args(&ctx, "post-thumbnails", &[json!("page")]),
        current_theme_supports_args(&ctx, "html5", &[json!("script")]),
        current_theme_supports_args(&ctx, "html5", &[json!("gallery")]),
        current_theme_supports_args(&ctx, "custom-logo", &[json!("flex-height")]),
        current_theme_supports_args(&ctx, "custom-logo", &[json!("flex-width")]),
        current_theme_supports_args(&ctx, "custom-logo", &[json!("nope")]),
        current_theme_supports(&ctx, "custom-header-uploads"),
        current_theme_supports(&ctx, "editor-styles"),
        current_theme_supports_args(&ctx, "editor-styles", std::slice::from_ref(&x)),
        current_theme_supports(&ctx, "align-wide"),
        current_theme_supports_args(&ctx, "align-wide", std::slice::from_ref(&x)),
        current_theme_supports(&ctx, "menus"),
    ];
    // PHP returns the filter's raw value ("yes"); the Rust API returns its truthiness.
    assert_eq!(r, vec![true, true, false, true, false, true, false, false, true, true, true, true, false, false]);
    assert_eq!(Value::Array(ctx.st::<Seen>().borrow().0.clone()), json!([[true, [], true], [true, ["x"], true]]));
}

#[derive(Default)]
struct Seen(Vec<Value>);

/// default-filters.php: `wp_head` → `wp_print_font_faces` @50; `admin_print_styles` →
/// `wp_print_font_faces` @50 and `wp_print_font_faces_from_style_variations` @50.
#[test]
fn font_face_hooks_are_registered_by_rf_themejson() {
    let mut b = rf_core::testing::offline_builder();
    rf_themejson::register(&mut b);
    let app = b.build();
    let ctx = Ctx::new(app, Request::get("/"));
    let h = ctx.hooks.borrow();
    assert!(h.callback_ids("wp_head").contains(&("wp_print_font_faces".to_string(), 50)));
    let admin = h.callback_ids("admin_print_styles");
    assert!(admin.contains(&("wp_print_font_faces".to_string(), 50)));
    assert!(admin.contains(&("wp_print_font_faces_from_style_variations".to_string(), 50)));
}

/// The theme environment is built once per App and reused by later requests; a
/// `theme_root_uri` filter bypasses the cache.
#[test]
fn theme_env_is_cached_at_app_level() {
    let mut b = rf_core::testing::offline_builder();
    rf_themejson::register(&mut b);
    let app = b.build();
    let a = theme_env::theme_env(&Ctx::new(app.clone(), Request::get("/")));
    let b2 = theme_env::theme_env(&Ctx::new(app.clone(), Request::get("/")));
    assert_eq!(a.stylesheet_dir, b2.stylesheet_dir);
    assert_eq!(a.stylesheet_uri, b2.stylesheet_uri);
    let cache = app.get::<theme_env::ThemeEnvCache>().expect("ThemeEnvCache registered");
    assert_eq!(cache.len(), 1);
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    rf_core::hooks::add_filter(&ctx, "theme_root_uri", "rf-test", 10, |_, _, _| json!("https://cdn.example/themes"));
    let c = theme_env::theme_env(&ctx);
    assert!(c.stylesheet_uri.starts_with("https://cdn.example/themes"), "{}", c.stylesheet_uri);
    assert_eq!(cache.len(), 1);
}
