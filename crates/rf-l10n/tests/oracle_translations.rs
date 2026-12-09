//! Translation loading tests against outputs captured from the reference PHP WordPress
//! (`tests/fixtures/translations.json`). The `.mo` fixtures were produced by PHP's
//! `WP_Translation_File::transform()` from the `.l10n.php` sources in `fixtures/src`.

use rf_core::{AppBuilder, Config, Ctx, Value, json};
use rf_l10n::*;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn oracle() -> Value {
    serde_json::from_str(include_str!("fixtures/translations.json")).unwrap()
}

fn sv(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

fn langs() -> String {
    fixtures().join("languages").to_string_lossy().into_owned()
}

#[test]
fn explicit_loading_matches_php() {
    let o = oracle();
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    let d = langs();

    assert_eq!(json!(load_textdomain(&ctx, "rftest", &format!("{d}/plugins/rftest-cs_CZ.mo"), Some("cs_CZ"))), o["load_rftest"]);
    let got = vec![
        __(&ctx, "Hello", "rftest"),
        _x(&ctx, "Post", "noun", "rftest"),
        _x(&ctx, "Post", "verb", "rftest"),
        __(&ctx, "Post", "rftest"),
        _x(&ctx, "Post", "other", "rftest"),
        __(&ctx, "Missing", "rftest"),
        esc_html__(&ctx, "Quote \"this\" & <that>", "rftest"),
        esc_attr__(&ctx, "Quote \"this\" & <that>", "rftest"),
        esc_html__(&ctx, "Already &amp; escaped", "rftest"),
        esc_html_x(&ctx, "Post", "verb", "rftest"),
        esc_attr_x(&ctx, "Post", "noun", "rftest"),
    ];
    assert_eq!(json!(got), o["rftest"]);

    let mut rows = Vec::new();
    for n in [0, 1, 2, 3, 4, 5, 21, 22, 101] {
        rows.push(json!([
            _n(&ctx, "%s file", "%s files", n, "rftest"),
            _nx(&ctx, "%s item", "%s items", n, "context", "rftest"),
            _n(&ctx, "Only singular", "Only plurals", n, "rftest"),
            _n(&ctx, "%s missing", "%s missings", n, "rftest"),
        ]));
    }
    assert_eq!(json!(rows), o["rftest_n"]);

    let misc = json!([
        is_textdomain_loaded(&ctx, "rftest"),
        has_translation(&ctx, "Hello", "rftest", None),
        has_translation(&ctx, "Nope", "rftest", None),
        translate_nooped_plural(&ctx, &_n_noop("%s file", "%s files", Some("rftest")), 3, "default"),
        translate_nooped_plural(&ctx, &_nx_noop("%s item", "%s items", "context", None), 2, "rftest"),
        translate_nooped_plural(&ctx, &_n_noop("%s file", "%s files", None), 7, "rftest"),
    ]);
    assert_eq!(misc, o["rftest_misc"]);

    let headers = get_translation_headers(&ctx, "rftest");
    assert_eq!(serde_json::to_value(&headers).unwrap(), o["rftest_headers"]);
    let entries: Vec<Value> = get_translation_entries(&ctx, "rftest")
        .into_iter()
        .map(|e| json!([e.context, e.singular, e.translations, e.is_plural]))
        .collect();
    assert_eq!(json!(entries), o["rftest_entries"]);

    let unload = json!([
        unload_textdomain(&ctx, "rftest", false),
        __(&ctx, "Hello", "rftest"),
        is_textdomain_loaded(&ctx, "rftest"),
        unload_textdomain(&ctx, "rftest", false),
        load_textdomain(&ctx, "rftest", &format!("{d}/plugins/rftest-cs_CZ.mo"), Some("cs_CZ")),
        __(&ctx, "Hello", "rftest"),
    ]);
    assert_eq!(unload, o["unload"]);

    assert_eq!(json!(load_textdomain(&ctx, "rfmo", &format!("{d}/plugins/rfmo-fr_FR.mo"), Some("fr_FR"))), o["load_rfmo"]);
    let rfmo_n: Vec<String> = (0..4).map(|n| _n(&ctx, "%s comment", "%s comments", n, "rfmo")).collect();
    assert_eq!(json!(rfmo_n), o["rfmo_n"]);
    let rfmo = json!([
        __(&ctx, "Hello", "rfmo"),
        __(&ctx, "Save", "rfmo"),
        __(&ctx, "Hello", "rftest"),
        serde_json::to_value(get_translation_headers(&ctx, "rfmo")).unwrap(),
    ]);
    assert_eq!(rfmo, o["rfmo"]);
    let bad = json!([load_textdomain(&ctx, "rfbad", &format!("{d}/plugins/nope-xx.mo"), Some("fr_FR")), is_textdomain_loaded(&ctx, "rfbad")]);
    assert_eq!(bad, o["load_bad"]);
    assert_eq!(json!(get_available_languages(&ctx, Some(&d))), o["available"]);

    // Polish core strings: WP_Locale, declension, number formats, plural forms.
    assert_eq!(json!(load_textdomain(&ctx, "default", &format!("{d}/pl_PL.mo"), Some("pl_PL"))), o["load_pl"]);
    rf_l10n::locale::reset_wp_locale(&ctx);
    let l = wp_locale(&ctx);
    let locale_dump = json!([
        l.weekday,
        l.weekday_initial,
        l.weekday_abbrev,
        l.month,
        l.month_genitive,
        l.month_abbrev,
        l.meridiem,
        {"thousands_sep": l.number_format.thousands_sep, "decimal_point": l.number_format.decimal_point},
        l.text_direction,
        l.list_item_separator,
        l.word_count_type,
    ]);
    assert_eq!(locale_dump, o["pl_locale"]);
    rf_core::hooks::add_filter(&ctx, "pre_option_timezone_string", "t", 10, |_, _, _| json!("Europe/Warsaw"));
    for row in o["pl_dates"].as_array().unwrap() {
        let (f, ts) = (sv(&row[0]), row[1].as_i64().unwrap());
        assert_eq!(wp_date(&ctx, &f, Some(ts), None), sv(&row[2]), "wp_date({f:?}, {ts})");
    }
    let nofmt = json!([
        wp_maybe_decline_date(&ctx, "14 listopad 2023", ""),
        wp_maybe_decline_date(&ctx, "listopad 14", ""),
        wp_maybe_decline_date(&ctx, "listopad 2023", ""),
    ]);
    assert_eq!(nofmt, o["pl_dates_nofmt"]);
    // Captured from wp-php: when the "day before month" pass ran, PHP's `$months` holds
    // regex patterns, so the "month before day" pass cannot match any more.
    let warsaw = TimeZone::new("Europe/Warsaw").unwrap();
    assert_eq!(wp_date(&ctx, "j F Y, F j", Some(1_700_000_000), Some(&warsaw)), "14 listopada 2023, listopada 14");
    assert_eq!(wp_date(&ctx, "F j, j F", Some(1_700_000_000), Some(&warsaw)), "listopad 14, 14 listopada");
    assert_eq!(wp_date(&ctx, "F j", Some(1_700_000_000), Some(&warsaw)), "14 listopada");
    assert_eq!(wp_maybe_decline_date(&ctx, "listopad 14, 14 listopad", ""), "listopad 14, 14 listopada");
    rf_core::hooks::remove_filter(&ctx, "pre_option_timezone_string", "t", None);
    let nums = json!([
        number_format_i18n(&ctx, 1234567.891, 2),
        size_format(&ctx, 1536.0, 1),
        size_format(&ctx, 5.0 * 1048576.0, 0),
        human_time_diff(&ctx, 0, Some(3 * 60)),
        human_time_diff(&ctx, 0, Some(22 * 60)),
        human_time_diff(&ctx, 0, Some(5 * 3600)),
        human_time_diff(&ctx, 0, Some(1)),
        human_time_diff(&ctx, 0, Some(2 * 86400)),
        human_readable_duration(&ctx, "01:02:03"),
        wp_get_list_item_separator(&ctx),
        wp_get_word_count_type(&ctx),
        is_rtl(&ctx),
    ]);
    assert_eq!(nums, o["pl_numbers"]);

    // Arabic: RTL, six plural forms, untranslated number format falls back.
    assert_eq!(json!(load_textdomain(&ctx, "default", &format!("{d}/ar.mo"), Some("ar"))), o["load_ar"]);
    rf_l10n::locale::reset_wp_locale(&ctx);
    assert_eq!(json!([is_rtl(&ctx), wp_get_list_item_separator(&ctx), number_format_i18n(&ctx, 1234.5, 1)]), o["ar"]);
    let ar_n: Vec<String> = [0, 1, 2, 3, 10, 11, 99, 100, 102].iter().map(|n| _n(&ctx, "%s item", "%s items", *n, "default")).collect();
    assert_eq!(json!(ar_n), o["ar_n"]);
}

#[test]
fn mo_export_is_byte_identical_to_php() {
    let src = fixtures().join("src/rftest-cs_CZ.l10n.php");
    let php_mo = std::fs::read(fixtures().join("languages/plugins/rftest-cs_CZ.mo")).unwrap();
    let ours = TranslationFile::transform(src.to_str().unwrap(), "mo").unwrap();
    assert_eq!(ours, php_mo);
    let php_src = std::fs::read_to_string(fixtures().join("src/rftest-roundtrip.l10n.php")).unwrap();
    let ours = TranslationFile::transform(fixtures().join("languages/plugins/rftest-cs_CZ.mo").to_str().unwrap(), "php").unwrap();
    assert_eq!(String::from_utf8(ours).unwrap(), php_src);
}

fn jit_app() -> std::sync::Arc<rf_core::App> {
    let src = format!("define('DB_NAME','none');define('WP_LANG_DIR','{}');", langs());
    let cfg = Config::parse_wp_config(&src, rf_core::testing::web_root());
    let mut b = AppBuilder::new(cfg, None);
    rf_l10n::register(&mut b);
    b.build()
}

#[test]
fn boot_preload_jit_and_locale_switching() {
    let app = jit_app();
    let reg = app.get::<L10nRegistry>().unwrap();
    assert!(reg.files.len() >= 6, "language packs are parsed at boot");

    let ctx = Ctx::cli(app.clone());
    rf_core::hooks::add_filter(&ctx, "pre_option_WPLANG", "t", 10, |_, _, _| json!("pl_PL"));
    assert_eq!(get_locale(&ctx), "pl_PL");
    assert_eq!(determine_locale(&ctx), "pl_PL");
    // Core strings come from WP_LANG_DIR/pl_PL.l10n.php (load_default_textdomain at boot).
    assert_eq!(__(&ctx, "January", "default"), "styczeń");
    assert_eq!(_n(&ctx, "%s minute", "%s minutes", 5, "default"), "%s minut");
    assert!(is_textdomain_loaded(&ctx, "default"));
    // A plugin domain without files for pl_PL stays untranslated (NOOP).
    assert_eq!(__(&ctx, "Hello", "rftest"), "Hello");
    assert_eq!(get_translations_for_domain(&ctx, "rftest"), DomainTranslations::Noop);
    assert!(!is_textdomain_loaded(&ctx, "rftest"));

    // Switch to a locale that is not installed: refused.
    assert!(!switch_to_locale(&ctx, "de_DE"));
    // Switch to Arabic and back.
    assert!(switch_to_locale(&ctx, "ar"));
    assert!(is_locale_switched(&ctx));
    assert_eq!(get_locale(&ctx), "ar");
    assert!(is_rtl(&ctx));
    assert_eq!(_n(&ctx, "%s item", "%s items", 2, "default"), "2 %s");
    assert_eq!(restore_previous_locale(&ctx).as_deref(), Some("pl_PL"));
    assert!(!is_locale_switched(&ctx));
    assert!(!is_rtl(&ctx));
    assert_eq!(__(&ctx, "February", "default"), "luty");
    assert_eq!(restore_previous_locale(&ctx), None);

    // Just-in-time loading for a cs_CZ site.
    let ctx = Ctx::cli(app.clone());
    rf_core::hooks::add_filter(&ctx, "pre_option_WPLANG", "t", 10, |_, _, _| json!("cs_CZ"));
    rf_core::hooks::do_action(&ctx, "after_setup_theme", &[]);
    assert_eq!(__(&ctx, "Hello", "rftest"), "Ahoj");
    assert!(is_textdomain_loaded(&ctx, "rftest"));
    assert_eq!(_n(&ctx, "%s file", "%s files", 3, "rftest"), "%s soubory");
    // en_US core: nothing loaded for "default".
    assert_eq!(__(&ctx, "January", "default"), "January");

    // Installed translations: rfmo (mo + po) and rftest (l10n.php without po).
    let installed = wp_get_installed_translations(&ctx, "plugins");
    assert_eq!(installed["rfmo"]["fr_FR"]["PO-Revision-Date"], "2024-05-06 07:08:09+0000");
    assert_eq!(installed["rfmo"]["fr_FR"]["X-Generator"], "GlotPress/4.0.1");
    assert_eq!(installed["rftest"]["cs_CZ"]["Project-Id-Version"], "RF Test Plugin 1.0");
    assert_eq!(installed["rftest"]["cs_CZ"]["POT-Creation-Date"], "");
    assert_eq!(installed.len(), 2);
    let core = wp_get_installed_translations(&ctx, "core");
    assert_eq!(core["default"].keys().collect::<Vec<_>>(), vec!["ar", "pl_PL"]);
    assert!(wp_get_installed_translations(&ctx, "bogus").is_empty());

    // load_plugin_textdomain with a custom path.
    let ctx = Ctx::cli(app);
    rf_core::hooks::add_filter(&ctx, "pre_option_WPLANG", "t", 10, |_, _, _| json!("fr_FR"));
    rf_core::hooks::do_action(&ctx, "after_setup_theme", &[]);
    assert!(load_plugin_textdomain(&ctx, "rfmo", None, None));
    assert_eq!(__(&ctx, "Save", "rfmo"), "Enregistrer");
}

#[test]
fn en_us_fast_path_and_filters() {
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    assert_eq!(get_locale(&ctx), "en_US");
    assert_eq!(__(&ctx, "Hello", "default"), "Hello");
    assert_eq!(_x(&ctx, "Post", "verb", "default"), "Post");
    assert_eq!(_n(&ctx, "%s file", "%s files", 1, "default"), "%s file");
    assert_eq!(_n(&ctx, "%s file", "%s files", 0, "default"), "%s files");
    assert_eq!(_nx(&ctx, "%s file", "%s files", 2, "ctx", "x"), "%s files");
    assert_eq!(esc_html__(&ctx, "<b>&amp;</b>", "default"), "&lt;b&gt;&amp;&lt;/b&gt;");
    assert_eq!(esc_attr_e(&ctx, "a\"b", "default"), "a&quot;b");
    assert_eq!(_e(&ctx, "x", "default"), "x");
    assert!(!is_rtl(&ctx));
    assert_eq!(wp_get_list_item_separator(&ctx), ", ");
    assert_eq!(wp_get_word_count_type(&ctx), "words");
    let l = wp_locale(&ctx);
    assert_eq!(l.get_month(3), "March");
    assert_eq!(l.get_month("13"), "");
    assert_eq!(l.get_month_abbrev("March"), "Mar");
    assert_eq!(l.get_weekday(0), "Sunday");
    assert_eq!(l.get_weekday_initial("Thursday"), "T");
    assert_eq!(l.get_meridiem("PM"), "PM");
    assert_eq!(zeroise(7, 3), "007");

    rf_core::hooks::add_filter(&ctx, "gettext", "t", 10, |_, v, args| {
        json!(format!("{}|{}|{}", v.as_str().unwrap(), args[0].as_str().unwrap(), args[1].as_str().unwrap()))
    });
    rf_core::hooks::add_filter(&ctx, "gettext_mydomain", "t", 10, |_, v, _| json!(format!("[{}]", v.as_str().unwrap())));
    assert_eq!(__(&ctx, "Hi", "mydomain"), "[Hi|Hi|mydomain]");
    rf_core::hooks::add_filter(&ctx, "ngettext", "t", 10, |_, v, args| json!(format!("{}#{}", v.as_str().unwrap(), args[2])));
    assert_eq!(_n(&ctx, "a", "b", 5, "default"), "b#5");
    rf_core::hooks::add_filter(&ctx, "gettext_with_context", "t", 10, |_, _, args| json!(format!("{}@{}", args[0].as_str().unwrap(), args[1].as_str().unwrap())));
    assert_eq!(_x(&ctx, "Read", "verb", "default"), "Read@verb");
    rf_core::hooks::add_filter(&ctx, "locale", "t", 10, |_, _, _| json!("xx_YY"));
    assert_eq!(get_locale(&ctx), "xx_YY");

    // translate_user_role strips "|User role" style suffixes.
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    assert_eq!(translate_user_role(&ctx, "Editor|role", "default"), "Editor");
    assert_eq!(before_last_bar("a|b|c"), "a|b");
    assert_eq!(_n_noop("a", "b", Some("d")).to_value(), json!({"0":"a","1":"b","singular":"a","plural":"b","context":null,"domain":"d"}));
}

#[test]
fn i18n_schema_translation() {
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    rf_core::hooks::add_filter(&ctx, "gettext_with_context_dom", "t", 10, |_, v, args| {
        json!(format!("{}<{}>", v.as_str().unwrap(), args[1].as_str().unwrap()))
    });
    let schema = json!({"title": "block title", "keywords": ["block keyword"], "styles": [{"label": "block style label"}], "variations": {"*": {"title": "var"}}});
    let settings = json!({"title": "Hello", "keywords": ["a", "b"], "styles": [{"name": "x", "label": "Rounded"}], "variations": {"one": {"title": "T1", "other": 1}}, "untouched": "z"});
    let out = translate_settings_using_i18n_schema(&ctx, &schema, &settings, "dom");
    assert_eq!(
        out,
        json!({"title": "Hello<block title>", "keywords": ["a<block keyword>", "b<block keyword>"], "styles": [{"name": "x", "label": "Rounded<block style label>"}], "variations": {"one": {"title": "T1<var>", "other": 1}}, "untouched": "z"})
    );
    assert_eq!(translate_settings_using_i18n_schema(&ctx, &schema, &settings, ""), settings);
}

#[test]
fn script_translations() {
    let dir = std::env::temp_dir().join(format!("rf-l10n-js-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    rf_core::hooks::add_filter(&ctx, "pre_option_siteurl", "t", 10, |_, _, _| json!("http://example.org"));
    rf_core::hooks::add_filter(&ctx, "pre_option_home", "t", 10, |_, _, _| json!("http://example.org"));
    let json_body = r#"{"locale_data":{"messages":{"":{"domain":"messages"}}}}"#;
    std::fs::write(dir.join("en_US-myscript.json"), json_body).unwrap();
    let p = dir.to_string_lossy().into_owned();
    assert_eq!(load_script_textdomain(&ctx, "myscript", "/wp-includes/js/x.js", "default", &p).as_deref(), Some(json_body));
    // md5 of the path relative to the site root ("wp-includes/js/dist/a.js").
    let md5name = rf_l10n::script_i18n::script_translation_filename("default", "en_US", "wp-includes/js/dist/a.min.js");
    std::fs::write(dir.join(&md5name), "{\"md5\":1}").unwrap();
    assert_eq!(load_script_textdomain(&ctx, "other", "/wp-includes/js/dist/a.min.js", "default", &p).as_deref(), Some("{\"md5\":1}"));
    assert_eq!(load_script_textdomain(&ctx, "none", "/wp-includes/js/dist/b.js", "default", &p), None);
    assert_eq!(load_script_textdomain(&ctx, "ext", "https://cdn.example.com/x.js", "default", &p), None);
    rf_core::hooks::add_filter(&ctx, "pre_load_script_translations", "t", 10, |_, _, args| {
        if args[1] == json!("forced") { json!("{}") } else { Value::Null }
    });
    assert_eq!(load_script_textdomain(&ctx, "forced", "/x.js", "default", &p).as_deref(), Some("{}"));
    let _ = std::fs::remove_dir_all(&dir);
}
