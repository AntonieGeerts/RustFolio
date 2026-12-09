//! `wp_enqueue_code_editor()` / `wp_get_code_editor_settings()` (wp-includes/general-template.php).
//!
//! rf-widgets exposes a `wp_enqueue_code_editor` slot; the integrator may wire it to
//! [`wp_enqueue_code_editor`] (this crate cannot depend on rf-widgets).

use crate::util::*;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::{Ctx, Value};
use serde_json::{Map, json};

/// `JSON_HEX_TAG | JSON_UNESCAPED_SLASHES`.
pub fn json_hex_tag_unescaped_slashes(v: &Value) -> String {
    rf_core::util::php_json_encode(v, rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() })
}

fn merge(target: &mut Value, extra: Value) {
    if let (Some(t), Value::Object(e)) = (target.as_object_mut(), extra) {
        for (k, v) in e {
            t.insert(k, v);
        }
    }
}

/// `pathinfo( $file, PATHINFO_EXTENSION )`.
fn extension(file: &str) -> String {
    let base = file.rsplit('/').next().unwrap_or(file);
    match base.rfind('.') {
        Some(i) => base[i + 1..].to_string(),
        None => String::new(),
    }
}

/// `wp_get_code_editor_settings( $args )`.
pub fn wp_get_code_editor_settings(ctx: &Ctx, args: &Value) -> Value {
    let file = args.get("file").map(vs).unwrap_or_default();
    let mut settings = json!({
        "codemirror": {
            "indentUnit": 4,
            "indentWithTabs": true,
            "inputStyle": "contenteditable",
            "lineNumbers": true,
            "lineWrapping": true,
            "styleActiveLine": true,
            "continueComments": true,
            "extraKeys": {
                "Ctrl-Space": "autocomplete",
                "Ctrl-/": "toggleComment",
                "Cmd-/": "toggleComment",
                "Alt-F": "findPersistent",
                "Ctrl-F": "findPersistent",
                "Cmd-F": "findPersistent",
            },
            "direction": "ltr",
            "gutters": [],
        },
        "csslint": {
            "errors": true,
            "box-model": true,
            "display-property-grouping": true,
            "duplicate-properties": true,
            "known-properties": true,
            "outline-none": true,
        },
        "jshint": {
            "esversion": 11,
            "module": file.ends_with(".mjs"),
            "espreeModuleUrl": rf_core::util::add_query_arg(&[("ver", Some("9.6.1"))], &rf_core::links::includes_url(ctx, "js/codemirror/espree.min.js")),
            "boss": true,
            "curly": true,
            "eqeqeq": true,
            "eqnull": true,
            "expr": true,
            "immed": true,
            "noarg": true,
            "nonbsp": true,
            "quotmark": "single",
            "undef": true,
            "unused": true,
            "browser": true,
            "globals": {
                "_": false,
                "Backbone": false,
                "jQuery": false,
                "JSON": false,
                "wp": false,
                "export": false,
                "module": false,
                "require": false,
                "WorkerGlobalScope": false,
                "self": false,
                "OffscreenCanvas": false,
                "Promise": false,
            },
        },
        "htmlhint": {
            "tagname-lowercase": true,
            "attr-lowercase": true,
            "attr-value-double-quotes": false,
            "doctype-first": false,
            "tag-pair": true,
            "spec-char-escape": true,
            "id-unique": true,
            "src-not-empty": true,
            "attr-no-duplication": true,
            "alt-require": true,
            "space-tab-mixed-disabled": "tab",
            "attr-unsafe-chars": true,
        },
    });

    let mut ty = String::new();
    if let Some(t) = args.get("type").filter(|v| !v.is_null()) {
        ty = vs(t);
        if ty == "application/x-patch" || ty == "text/x-patch" {
            ty = "text/x-diff".into();
        }
    } else if args.get("file").is_some_and(|v| !v.is_null()) && file.rsplit('/').next().unwrap_or("").contains('.') {
        let ext = extension(&file).to_lowercase();
        for (exts, mime) in rf_formatting::sanitize::wp_get_mime_types(ctx) {
            if regex::Regex::new(&format!("(?i)^({exts})$")).is_ok_and(|re| re.is_match(&ext)) {
                ty = mime;
                break;
            }
        }
        if ty.is_empty() {
            ty = match ext.as_str() {
                "conf" => "text/nginx",
                "css" => "text/css",
                "diff" | "patch" => "text/x-diff",
                "html" | "htm" => "text/html",
                "http" => "message/http",
                "js" | "mjs" => "text/javascript",
                "json" => "application/json",
                "jsx" => "text/jsx",
                "less" => "text/x-less",
                "md" => "text/x-gfm",
                "php" | "phtml" | "php3" | "php4" | "php5" | "php7" | "phps" => "application/x-httpd-php",
                "scss" => "text/x-scss",
                "sass" => "text/x-sass",
                "sh" | "bash" => "text/x-sh",
                "sql" => "text/x-sql",
                "svg" => "application/svg+xml",
                "xml" => "text/xml",
                "yml" | "yaml" => "text/x-yaml",
                _ => "text/plain",
            }
            .to_string();
        }
    }

    let cm = &mut settings["codemirror"];
    if ["text/css", "text/x-scss", "text/x-less", "text/x-sass"].contains(&ty.as_str()) {
        merge(cm, json!({"mode": ty, "lint": false, "autoCloseBrackets": true, "matchBrackets": true}));
    } else if ty == "text/x-diff" {
        merge(cm, json!({"mode": "diff"}));
    } else if ty == "text/html" {
        merge(cm, json!({"mode": "htmlmixed", "lint": true, "autoCloseBrackets": true, "autoCloseTags": true, "matchTags": {"bothTags": true}}));
        if !can(ctx, "unfiltered_html") {
            settings["htmlhint"]["kses"] = rf_formatting::kses::wp_kses_allowed_html(ctx, "post");
        }
    } else if ty == "text/x-gfm" {
        merge(cm, json!({"mode": "gfm", "highlightFormatting": true}));
    } else if ty == "application/javascript" || ty == "text/javascript" {
        merge(cm, json!({"mode": "javascript", "lint": true, "autoCloseBrackets": true, "matchBrackets": true}));
    } else if ty.contains("json") {
        merge(cm, json!({"mode": {"name": "javascript"}, "lint": true, "autoCloseBrackets": true, "matchBrackets": true}));
        if ty == "application/ld+json" {
            cm["mode"]["jsonld"] = json!(true);
        } else {
            cm["mode"]["json"] = json!(true);
        }
    } else if ty.contains("jsx") {
        merge(cm, json!({"mode": "jsx", "autoCloseBrackets": true, "matchBrackets": true}));
    } else if ty == "text/x-markdown" {
        merge(cm, json!({"mode": "markdown", "highlightFormatting": true}));
    } else if ty == "text/nginx" {
        merge(cm, json!({"mode": "nginx"}));
    } else if ty == "application/x-httpd-php" {
        merge(cm, json!({"mode": "php", "autoCloseBrackets": true, "autoCloseTags": true, "matchBrackets": true, "matchTags": {"bothTags": true}}));
    } else if ty == "text/x-sql" || ty == "text/x-mysql" {
        merge(cm, json!({"mode": "sql", "autoCloseBrackets": true, "matchBrackets": true}));
    } else if ty.contains("xml") {
        merge(cm, json!({"mode": "xml", "autoCloseBrackets": true, "autoCloseTags": true, "matchTags": {"bothTags": true}}));
    } else if ty == "text/x-yaml" {
        merge(cm, json!({"mode": "yaml"}));
    } else {
        cm["mode"] = json!(ty);
    }

    if rf_core::php::truthy(&settings["codemirror"]["lint"])
        && let Some(g) = settings["codemirror"]["gutters"].as_array_mut() {
            g.push(json!("CodeMirror-lint-markers"));
        }

    for key in ["codemirror", "csslint", "jshint", "htmlhint"] {
        if let Some(v) = args.get(key) {
            match v {
                Value::Object(_) => merge(&mut settings[key], v.clone()),
                Value::Array(a) => {
                    // `array_merge()` with a list renumbers numeric keys: append.
                    let mut m: Map<String, Value> = settings[key].as_object().cloned().unwrap_or_default();
                    let start = m.keys().filter_map(|k| k.parse::<usize>().ok()).max().map(|n| n + 1).unwrap_or(0);
                    for (next, x) in (start..).zip(a) {
                        m.insert(next.to_string(), x.clone());
                    }
                    settings[key] = Value::Object(m);
                }
                _ => {}
            }
        }
    }

    apply_filters(ctx, "wp_code_editor_settings", settings, std::slice::from_ref(args))
}

/// `wp_enqueue_code_editor( $args )`: the settings, or `false`.
pub fn wp_enqueue_code_editor(ctx: &Ctx, args: &Value) -> Value {
    let uid = current_user_id(ctx);
    if uid > 0 && vs(&rf_models::users::get_user_meta(ctx, uid, "syntax_highlighting", true)) == "false" {
        return json!(false);
    }
    let settings = wp_get_code_editor_settings(ctx, args);
    if !rf_core::php::truthy(&settings) || !rf_core::php::truthy(settings.get("codemirror").unwrap_or(&Value::Null)) {
        return json!(false);
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "code-editor");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "code-editor");
    if let Some(mode) = settings["codemirror"].get("mode") {
        let name = match mode {
            Value::String(s) => s.clone(),
            m => m.get("name").map(vs).unwrap_or_default(),
        };
        if rf_core::php::truthy(settings["codemirror"].get("lint").unwrap_or(&Value::Null)) {
            match name.as_str() {
                "css" | "text/css" | "text/x-scss" | "text/x-less" => rf_assets::scripts::wp_enqueue_script_handle(ctx, "csslint"),
                "htmlmixed" | "text/html" | "php" | "application/x-httpd-php" | "text/x-php" => {
                    rf_assets::scripts::wp_enqueue_script_handle(ctx, "htmlhint");
                    rf_assets::scripts::wp_enqueue_script_handle(ctx, "csslint");
                    if !can(ctx, "unfiltered_html") {
                        rf_assets::scripts::wp_enqueue_script_handle(ctx, "htmlhint-kses");
                    }
                }
                "javascript" | "application/ecmascript" | "application/json" | "application/javascript" | "application/ld+json" | "text/typescript"
                | "application/typescript" => rf_assets::scripts::wp_enqueue_script_handle(ctx, "jsonlint"),
                _ => {}
            }
        }
    }
    rf_assets::scripts::wp_add_inline_script(ctx, "code-editor", &format!("jQuery.extend( wp.codeEditor.defaultSettings, {} );", json_hex_tag_unescaped_slashes(&settings)), "after");
    do_action(ctx, "wp_enqueue_code_editor", std::slice::from_ref(&settings));
    settings
}
