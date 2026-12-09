//! Differential tests: rf-core against PHP WordPress 7.1.5 run through the wp-php oracle
//! on copies of `wp_ref` (`RF_WP_DB=<copy> wp-php '…'`). PHP and Rust each get their own
//! copy so both start from identical data. Tests skip when PHP is unavailable.

use rf_core::options::*;
use rf_core::{Ctx, Value, WpError, json, testing};
use std::process::Command;

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Run PHP inside WordPress on database `db`; `None` when the oracle is unavailable.
fn wp_php(db: &str, code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    let out = Command::new(WP_PHP).env("RF_WP_DB", db).arg(code).output().ok()?;
    if !out.status.success() {
        eprintln!("wp-php failed: {}", String::from_utf8_lossy(&out.stderr));
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A fresh copy of wp_ref for PHP; `None` (skip) when PHP is unavailable.
fn php_db(name: &str) -> Option<String> {
    drop(testing::test_builder(name));
    wp_php(name, "echo 1;").filter(|o| o == "1").map(|_| name.to_string()).or_else(|| {
        eprintln!("skipping: wp-php oracle unavailable");
        None
    })
}

fn php_json(db: &str, code: &str) -> Value {
    let out = wp_php(db, code).expect("wp-php");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("bad JSON from PHP ({e}): {out}"))
}

#[test]
fn typed_option_cache_matches_php() {
    let Some(pdb) = php_db("rf_test_core_typed_php") else { return };
    let code = r#"$r = array();
        update_option('use_smilies', false); $r[] = get_option('use_smilies');
        add_option('rf_na', 'x', '', false); update_option('rf_na', false); $r[] = get_option('rf_na');
        update_option('rf_int', 5); $r[] = get_option('rf_int');
        update_option('rf_arr', array('a' => 1)); $r[] = get_option('rf_arr');
        update_option('rf_true', true); $r[] = get_option('rf_true');
        update_option('rf_float', 1.5); $r[] = get_option('rf_float');
        update_option('rf_ser', 's:1:"x";'); $r[] = get_option('rf_ser');
        add_option('rf_na_int', 7, '', false); $r[] = get_option('rf_na_int');
        update_option('use_smilies', 0); $r[] = get_option('use_smilies');
        echo json_encode($r);"#;
    let php = php_json(&pdb, code);
    let php_next = php_json(&pdb, "echo json_encode(array(get_option('use_smilies'), get_option('rf_na'), get_option('rf_int'), get_option('rf_arr'), get_option('rf_true'), get_option('rf_float'), get_option('rf_ser'), get_option('rf_na_int')));");

    let app = testing::test_app("rf_test_core_typed_rs");
    let ctx = Ctx::cli(app.clone());
    let mut r = vec![];
    update_option(&ctx, "use_smilies", json!(false), None).unwrap();
    r.push(get_option(&ctx, "use_smilies"));
    add_option(&ctx, "rf_na", json!("x"), Some(false)).unwrap();
    update_option(&ctx, "rf_na", json!(false), None).unwrap();
    r.push(get_option(&ctx, "rf_na"));
    for (k, v) in [("rf_int", json!(5)), ("rf_arr", json!({"a": 1})), ("rf_true", json!(true)), ("rf_float", json!(1.5)), ("rf_ser", json!("s:1:\"x\";"))] {
        update_option(&ctx, k, v, None).unwrap();
        r.push(get_option(&ctx, k));
    }
    add_option(&ctx, "rf_na_int", json!(7), Some(false)).unwrap();
    r.push(get_option(&ctx, "rf_na_int"));
    update_option(&ctx, "use_smilies", json!(0), None).unwrap();
    r.push(get_option(&ctx, "use_smilies"));
    assert_eq!(Value::Array(r), php, "same request");
    assert_eq!(php[0], json!(false), "use_smilies=false reads back as false");

    let ctx = Ctx::cli(app);
    let next: Vec<Value> = ["use_smilies", "rf_na", "rf_int", "rf_arr", "rf_true", "rf_float", "rf_ser", "rf_na_int"].iter().map(|k| get_option(&ctx, k)).collect();
    assert_eq!(Value::Array(next), php_next, "next request");
}

#[test]
fn settings_registry_matches_php() {
    let Some(pdb) = php_db("rf_test_core_settings_php") else { return };
    let code = r#"$r = array();
        register_setting('general', 'rf_s', array('type' => 'boolean', 'default' => true, 'show_in_rest' => true, 'description' => 'd'));
        register_setting('misc', 'rf_m', array('sanitize_callback' => function ($v) { return strtoupper($v); }));
        $r[] = get_option('rf_s'); $r[] = get_option('rf_s', 'pd');
        $s = get_registered_settings(); $r[] = $s['rf_s']; $r[] = $s['rf_m']['group'];
        update_option('rf_m', 'abc'); $r[] = get_option('rf_m');
        unregister_setting('general', 'rf_s'); unregister_setting('misc', 'rf_m');
        $r[] = get_option('rf_s'); $s = get_registered_settings(); $r[] = isset($s['rf_s']); $r[] = isset($s['rf_m']);
        update_option('rf_m', 'xyz'); $r[] = get_option('rf_m');
        echo json_encode($r);"#;
    let php = php_json(&pdb, code);

    let ctx = Ctx::cli(testing::test_app("rf_test_core_settings_rs"));
    let mut r = vec![];
    register_setting(&ctx, "general", "rf_s", json!({"type": "boolean", "default": true, "show_in_rest": true, "description": "d"}));
    register_setting_with(&ctx, "misc", "rf_m", json!({}), Some(std::sync::Arc::new(|_, v, _| json!(rf_core::php::to_php_string(&v).to_uppercase()))));
    r.push(get_option(&ctx, "rf_s"));
    r.push(get_option_or(&ctx, "rf_s", json!("pd")));
    let s = get_registered_settings(&ctx);
    r.push(s["rf_s"].clone());
    r.push(s["rf_m"]["group"].clone());
    update_option(&ctx, "rf_m", json!("abc"), None).unwrap();
    r.push(get_option(&ctx, "rf_m"));
    unregister_setting(&ctx, "general", "rf_s");
    unregister_setting(&ctx, "misc", "rf_m");
    r.push(get_option(&ctx, "rf_s"));
    let s = get_registered_settings(&ctx);
    r.push(json!(s.contains_key("rf_s")));
    r.push(json!(s.contains_key("rf_m")));
    update_option(&ctx, "rf_m", json!("xyz"), None).unwrap();
    r.push(get_option(&ctx, "rf_m"));
    assert_eq!(Value::Array(r), php);
    assert_eq!(get_registered_allowed_options(&ctx)["general"], Vec::<String>::new());
}

#[test]
fn bloginfo_matches_php() {
    let Some(pdb) = php_db("rf_test_core_bloginfo_php") else { return };
    let keys = [
        "", "url", "wpurl", "description", "rdf_url", "rss_url", "rss2_url", "atom_url", "comments_atom_url", "comments_rss2_url",
        "pingback_url", "stylesheet_url", "stylesheet_directory", "template_directory", "template_url", "admin_email", "charset",
        "html_type", "version", "language", "text_direction", "name", "home", "siteurl", "unknown",
    ];
    let keys_php = keys.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(",");
    let rust_all = |ctx: &Ctx| -> Value {
        let mut out = vec![];
        for k in keys {
            out.push(json!(rf_core::bloginfo::get_bloginfo(ctx, k, "raw")));
            out.push(json!(rf_core::bloginfo::get_bloginfo(ctx, k, "display")));
        }
        out.push(json!(rf_core::bloginfo::get_bloginfo_rss(ctx, "name")));
        out.push(json!(rf_core::bloginfo::bloginfo_rss_string(ctx, "description")));
        Value::Array(out)
    };
    let app = testing::test_app("rf_test_core_bloginfo_rs");
    for (structure, name) in [("", "Site &amp; <b>Co</b> & x"), ("/%postname%/", "A&B"), ("/index.php/%year%/%monthnum%/%postname%", "Plain")] {
        let php = php_json(
            &pdb,
            &format!(
                r#"update_option('permalink_structure', '{structure}'); $GLOBALS['wp_rewrite']->init();
                // Raw values (no sanitize_option()), and none of the formatting crate's default filters.
                global $wpdb; $wpdb->update($wpdb->options, array('option_value' => '{name}'), array('option_name' => 'blogname'));
                $wpdb->update($wpdb->options, array('option_value' => 'Desc <i>it</i> &copy; &c'), array('option_name' => 'blogdescription'));
                wp_cache_delete('alloptions', 'options');
                foreach (array('bloginfo', 'bloginfo_url', 'bloginfo_rss', 'get_bloginfo_rss') as $h) remove_all_filters($h);
                $o = array(); foreach (array({keys_php}) as $k) {{ $o[] = @get_bloginfo($k, 'raw'); $o[] = @get_bloginfo($k, 'display'); }}
                $o[] = get_bloginfo_rss('name'); ob_start(); bloginfo_rss('description'); $o[] = ob_get_clean();
                echo json_encode($o);"#
            ),
        );
        let ctx = Ctx::cli(app.clone());
        update_option(&ctx, "permalink_structure", json!(structure), None).unwrap();
        update_option(&ctx, "blogname", json!(name), None).unwrap();
        update_option(&ctx, "blogdescription", json!("Desc <i>it</i> &copy; &c"), None).unwrap();
        assert_eq!(rust_all(&ctx), php, "permalink_structure={structure:?}");
    }
    // Display filters.
    let php = php_json(
        &pdb,
        r#"foreach (array('bloginfo', 'bloginfo_url', 'bloginfo_rss', 'get_bloginfo_rss') as $h) remove_all_filters($h);
           add_filter('bloginfo', function ($v, $s) { return "[$s:$v]"; }, 10, 2);
           add_filter('bloginfo_url', function ($v, $s) { return "<$s>"; }, 10, 2);
           add_filter('default_feed', function () { return 'atom'; });
           ob_start(); bloginfo('name'); bloginfo('atom_url'); bloginfo('stylesheet_directory'); bloginfo('charset');
           echo json_encode(array(ob_get_clean(), get_bloginfo('atom_url'), get_bloginfo('rss2_url')));"#,
    );
    let mut b = testing::test_builder("rf_test_core_bloginfo_rs2");
    b.hooks.add_filter("bloginfo", "t", 10, |_, v, a| json!(format!("[{}:{}]", rf_core::php::to_php_string(&a[0]), rf_core::php::to_php_string(&v))));
    b.hooks.add_filter("bloginfo_url", "t", 10, |_, _, a| json!(format!("<{}>", rf_core::php::to_php_string(&a[0]))));
    b.hooks.add_filter("default_feed", "t", 10, |_, _, _| json!("atom"));
    let ctx = Ctx::cli(b.build());
    update_option(&ctx, "permalink_structure", json!("/index.php/%year%/%monthnum%/%postname%"), None).unwrap();
    update_option(&ctx, "blogname", json!("Plain"), None).unwrap();
    let out = ctx.capture(|| {
        for k in ["name", "atom_url", "stylesheet_directory", "charset"] {
            rf_core::bloginfo::bloginfo(&ctx, k);
        }
    });
    let rust = json!([out, rf_core::bloginfo::get_bloginfo(&ctx, "atom_url", "raw"), rf_core::bloginfo::get_bloginfo(&ctx, "rss2_url", "raw")]);
    assert_eq!(rust, php);
}

#[test]
fn convert_chars_and_strip_tags_match_php() {
    let Some(pdb) = php_db("rf_test_core_chars_php") else { return };
    let inputs = [
        "a & b", "&a; &amp; && &#38; &abcdefghi; &abcdefgh; &x", "&", "x&", "&1234;", "&a5;", "é&é", "<p>x</p><!-- c --> y <br/>",
        "a < b > c", "<a href=\"x>y\">t</a>", "&&amp;",
    ];
    let list = serde_json::to_string(&inputs).unwrap();
    let php = php_json(&pdb, &format!("$o = array(); foreach (json_decode('{list}') as $s) {{ $o[] = convert_chars($s); $o[] = strip_tags($s); }} echo json_encode($o);"));
    let mut rust = vec![];
    for s in inputs {
        rust.push(json!(rf_core::bloginfo::convert_chars_default(s)));
        rust.push(json!(rf_core::bloginfo::php_strip_tags(s)));
    }
    assert_eq!(Value::Array(rust), php);
}

#[test]
fn wp_error_semantics_match_php() {
    let Some(pdb) = php_db("rf_test_core_wperror_php") else { return };
    let php = php_json(
        &pdb,
        r#"$e = new WP_Error('a', 'A', array('status' => 400));
        $e->add('a', 'A2', array('x' => 1)); $e->add_data('d3', 'a'); $e->add('b', 'B'); $e->add_data(null, 'b'); $e->add_data('bb', 'b');
        $e->add('c', 'C', ''); $e->add('c', 'C2', 0); $e->add_data('cd');
        $f = new WP_Error('z', 'Z', 'zd'); $f->merge_from($e); $g = new WP_Error(); $e->export_to($g);
        $o = array($e->get_all_error_data('a'), $e->get_error_data(), $e->get_all_error_data('b'), $e->get_all_error_data('c'),
            $f->get_all_error_data('a'), $f->errors, $f->error_data, $g->get_all_error_data('a'), $g->get_all_error_data('b'),
            json_decode(json_encode($e), true), $e->get_error_messages(), $e->get_error_messages('a'));
        $e->remove('a'); $o[] = $e->get_all_error_data('a'); $o[] = $e->get_error_code(); $o[] = json_decode(json_encode(new WP_Error()), true);
        echo json_encode($o);"#,
    );
    let mut e = WpError::with_data("a", "A", json!({"status": 400}));
    e.add("a", "A2", Some(json!({"x": 1})));
    e.add_data(json!("d3"), Some("a"));
    e.add("b", "B", None);
    e.add_data(Value::Null, Some("b"));
    e.add_data(json!("bb"), Some("b"));
    e.add("c", "C", Some(json!("")));
    e.add("c", "C2", Some(json!(0)));
    e.add_data(json!("cd"), None);
    let mut f = WpError::with_data("z", "Z", json!("zd"));
    f.merge_from(&e);
    let mut g = WpError::default();
    e.export_to(&mut g);
    let to_obj = |m: &indexmap::IndexMap<String, Value>| Value::Object(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let errs = |w: &WpError| Value::Object(w.errors.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
    let mut o = vec![
        json!(e.get_all_error_data(Some("a"))),
        e.get_error_data(None).cloned().unwrap_or(Value::Null),
        json!(e.get_all_error_data(Some("b"))),
        json!(e.get_all_error_data(Some("c"))),
        json!(f.get_all_error_data(Some("a"))),
        errs(&f),
        to_obj(&f.error_data),
        json!(g.get_all_error_data(Some("a"))),
        json!(g.get_all_error_data(Some("b"))),
        e.to_json_value(),
        json!(e.get_error_messages()),
        json!(e.get_error_messages_for("a")),
    ];
    // Round trip through the hook-value shape keeps the additional data.
    assert_eq!(WpError::from_value(&e.to_value()), Some(e.clone()));
    e.remove("a");
    o.push(json!(e.get_all_error_data(Some("a"))));
    o.push(json!(e.get_error_code()));
    o.push(WpError::default().to_json_value());
    assert_eq!(Value::Array(o), php);
}

#[test]
fn set_current_user_fires_like_php() {
    let Some(pdb) = php_db("rf_test_core_user_php") else { return };
    let php = php_json(
        &pdb,
        r#"global $current_user; $current_user = null; $o = array(); $n = did_action('set_current_user');
        $id = get_current_user_id(); $o[] = did_action('set_current_user') - $n;
        wp_set_current_user(0); $o[] = did_action('set_current_user') - $n;
        wp_set_current_user(1); $o[] = did_action('set_current_user') - $n;
        wp_set_current_user(1); $o[] = did_action('set_current_user') - $n;
        $current_user = null; $o[] = get_current_user_id(); $o[] = did_action('set_current_user') - $n;
        echo json_encode($o);"#,
    );
    let ctx = Ctx::cli(testing::test_app("rf_test_core_user_rs"));
    let n = || rf_core::hooks::did_action(&ctx, "set_current_user");
    let mut o = vec![];
    assert_eq!(ctx.current_user_id_if_set(), None);
    ctx.current_user_id();
    o.push(n());
    ctx.wp_set_current_user(0);
    o.push(n());
    ctx.wp_set_current_user(1);
    o.push(n());
    ctx.wp_set_current_user(1);
    o.push(n());
    ctx.reset_current_user();
    o.push(ctx.current_user_id());
    o.push(n());
    assert_eq!(json!(o), php);
}

#[test]
fn request_state_helpers() {
    let ctx = Ctx::cli(testing::offline_app());
    // define(): request constants, flags and wp-config constants.
    assert!(!ctx.defined("DOING_AUTOSAVE"));
    assert!(ctx.define("DOING_AUTOSAVE", json!(true)));
    assert!(!ctx.define("DOING_AUTOSAVE", json!(false)), "constants cannot be redefined");
    assert_eq!(ctx.constant("DOING_AUTOSAVE"), Some(json!(true)));
    assert!(ctx.define("IFRAME_REQUEST", json!(true)));
    assert!(ctx.env().iframe_request);
    ctx.env_mut().doing_ajax = true;
    assert_eq!(ctx.constant("DOING_AJAX"), Some(json!(true)));
    assert_eq!(ctx.constant("AUTH_KEY"), Some(json!("rp-dev-auth_key")));
    // REQUEST_URI override.
    assert_eq!(ctx.request_uri(), "/");
    ctx.set_request_uri("/wp-admin/edit-tags.php?taxonomy=category");
    assert_eq!(ctx.request_uri(), "/wp-admin/edit-tags.php?taxonomy=category");
    assert_eq!(ctx.req.server_protocol(), "HTTP/1.1");
    // finalize() consumes the pending headers.
    ctx.set_cookie("a", "1", 0, "/", "", false, false);
    ctx.add_header("Link", "<x>; rel=preload");
    ctx.status(404);
    let r = ctx.finalize(rf_core::Response::new(200));
    assert_eq!((r.status, r.headers.len()), (404, 2));
    let r = ctx.finalize(r);
    assert_eq!((r.status, r.headers.len()), (404, 2), "finalizing twice does not duplicate headers");
    // XML-RPC requests are logged out without running determine_current_user.
    let mut b = testing::offline_builder();
    b.hooks.add_filter("determine_current_user", "t", 10, |_, _, _| json!(5));
    let app = b.build();
    let ctx = Ctx::cli(app.clone());
    ctx.env_mut().xmlrpc_request = true;
    assert_eq!(ctx.current_user_id(), 0);
    assert_eq!(rf_core::hooks::did_action(&ctx, "set_current_user"), 1);
    let ctx = Ctx::cli(app);
    assert_eq!(ctx.current_user_id(), 5);
}

#[test]
fn cron_schedules_with_php_layout() {
    use rf_core::cron::*;
    let Some(pdb) = php_db("rf_test_core_cron_php") else { return };
    let php = wp_php(
        &pdb,
        r#"wp_schedule_event(4000000000, 'daily', 'rf_core_daily', array('k' => 'v'));
        wp_schedule_single_event(4000000100, 'rf_core_once');
        echo json_encode(array(wp_next_scheduled('rf_core_daily', array('k' => 'v')), wp_get_schedule('rf_core_daily', array('k' => 'v')), array_keys(wp_get_schedules())));
        echo "\n", serialize(_get_cron_array()[4000000000]['rf_core_daily']);"#,
    )
    .unwrap();
    let ctx = Ctx::cli(testing::test_app("rf_test_core_cron_rs"));
    wp_schedule_event(&ctx, &json!(4000000000i64), "daily", "rf_core_daily", &json!({"k": "v"}), false).unwrap();
    wp_schedule_single_event(&ctx, &json!(4000000100i64), "rf_core_once", &json!([]), false).unwrap();
    let first = json!([
        wp_next_scheduled(&ctx, "rf_core_daily", &json!({"k": "v"})).unwrap(),
        wp_get_schedule(&ctx, "rf_core_daily", &json!({"k": "v"})).unwrap(),
        wp_get_schedules(&ctx).keys().collect::<Vec<_>>(),
    ]);
    let crons = _get_cron_array(&ctx).unwrap();
    let rust = format!("{}\n{}", rf_core::util::wp_json_encode(&first), rf_core::php::serialize(&crons["4000000000"]["rf_core_daily"]));
    assert_eq!(rust, php);
}

#[test]
fn spawn_cron_posts_through_http_api() {
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let mut b = testing::test_builder("rf_test_core_spawn_cron");
    let s = seen.clone();
    b.hooks.add_filter("pre_http_request", "capture", 10, move |_, _, a| {
        s.lock().unwrap().push(json!({"url": a[1], "method": a[0]["method"], "timeout": a[0]["timeout"], "blocking": a[0]["blocking"], "sslverify": a[0]["sslverify"]}));
        json!({"headers": {}, "body": "", "response": {"code": 200, "message": "OK"}})
    });
    let app = b.build();
    let ctx = Ctx::cli(app.clone());
    rf_core::cron::wp_schedule_single_event(&ctx, &json!(1000000000), "rf_core_due", &json!([]), false).unwrap();
    let ctx = Ctx::cli(app.clone());
    assert!(rf_core::cron::spawn_cron(&ctx, 0.0).unwrap());
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let lock = rf_core::php::to_php_string(&get_transient(&ctx, "doing_cron"));
    assert_eq!(seen[0]["url"], json!(format!("http://127.0.0.1:8081/wp-cron.php?doing_wp_cron={lock}")));
    assert_eq!((&seen[0]["method"], &seen[0]["timeout"], &seen[0]["blocking"], &seen[0]["sslverify"]), (&json!("POST"), &json!(0.01), &json!(false), &json!(false)));
    // Locked now.
    let ctx = Ctx::cli(app);
    assert!(!rf_core::cron::spawn_cron(&ctx, 0.0).unwrap());
}

#[test]
fn transients_while_installing_match_php() {
    let Some(pdb) = php_db("rf_test_core_inst_php") else { return };
    let php = php_json(
        &pdb,
        r#"$r = array();
        set_site_transient('rf_st', 'db', 0);
        set_transient('rf_t0', 'db', 0);
        $d0 = did_action('deleted_site_transient');
        wp_installing(true);
        $r[] = get_site_transient('rf_st');
        $r[] = set_site_transient('rf_st', 'mem', 60);
        $r[] = get_site_transient('rf_st');
        $r[] = delete_site_transient('rf_st');
        $r[] = delete_site_transient('rf_st');
        $r[] = get_transient('rf_t0');
        $r[] = set_transient('rf_t', 'm', 0);
        $r[] = get_transient('rf_t');
        $r[] = delete_transient('rf_t');
        $r[] = get_transient('rf_t');
        $r[] = delete_transient('rf_t0');
        wp_installing(false);
        $r[] = get_site_transient('rf_st');
        $r[] = get_transient('rf_t0');
        $r[] = get_option('_transient_rf_t');
        $r[] = did_action('deleted_site_transient') - $d0;
        $r[] = did_action('setted_site_transient');
        $r[] = did_action('setted_transient');
        echo json_encode($r);"#,
    );
    let ctx = Ctx::cli(testing::test_app("rf_test_core_inst_rs"));
    let mut r = vec![];
    set_site_transient(&ctx, "rf_st", json!("db"), 0).unwrap();
    set_transient(&ctx, "rf_t0", json!("db"), 0).unwrap();
    let d0 = rf_core::hooks::did_action(&ctx, "deleted_site_transient");
    ctx.env_mut().installing = true;
    r.push(get_site_transient(&ctx, "rf_st"));
    r.push(json!(set_site_transient(&ctx, "rf_st", json!("mem"), 60).unwrap()));
    r.push(get_site_transient(&ctx, "rf_st"));
    r.push(json!(delete_site_transient(&ctx, "rf_st").unwrap()));
    r.push(json!(delete_site_transient(&ctx, "rf_st").unwrap()));
    r.push(get_transient(&ctx, "rf_t0"));
    r.push(json!(set_transient(&ctx, "rf_t", json!("m"), 0).unwrap()));
    r.push(get_transient(&ctx, "rf_t"));
    r.push(json!(delete_transient(&ctx, "rf_t").unwrap()));
    r.push(get_transient(&ctx, "rf_t"));
    r.push(json!(delete_transient(&ctx, "rf_t0").unwrap()));
    ctx.env_mut().installing = false;
    r.push(get_site_transient(&ctx, "rf_st"));
    r.push(get_transient(&ctx, "rf_t0"));
    r.push(get_option(&ctx, "_transient_rf_t"));
    r.push(json!(rf_core::hooks::did_action(&ctx, "deleted_site_transient") - d0));
    r.push(json!(rf_core::hooks::did_action(&ctx, "setted_site_transient")));
    r.push(json!(rf_core::hooks::did_action(&ctx, "setted_transient")));
    assert_eq!(json!(r), php);
}

#[test]
fn has_action_and_deprecated_hooks() {
    use rf_core::hooks::*;
    let ctx = Ctx::cli(testing::offline_app());
    assert!(!has_action(&ctx, "rf_x"));
    add_action(&ctx, "rf_x", "cb", 15, |_, _| {});
    assert!(has_action(&ctx, "rf_x"));
    assert_eq!(has_action_id(&ctx, "rf_x", "cb"), Some(15));
    assert_eq!(has_action_id(&ctx, "rf_x", "other"), None);
    // do_action_deprecated(): nothing (not even did_action) without callbacks.
    do_action_deprecated(&ctx, "rf_old", &[], "6.8.0", "rf_new", "");
    assert_eq!(did_action(&ctx, "rf_old"), 0);
    assert_eq!(did_action(&ctx, "deprecated_hook_run"), 0);
    add_action(&ctx, "rf_old", "cb", 10, |_, _| {});
    do_action_deprecated(&ctx, "rf_old", &[], "6.8.0", "rf_new", "");
    assert_eq!((did_action(&ctx, "rf_old"), did_action(&ctx, "deprecated_hook_run")), (1, 1));
    assert_eq!(apply_filters_deprecated(&ctx, "rf_oldf", json!(1), &[], "1.0", "", ""), json!(1));
    add_filter(&ctx, "rf_oldf", "cb", 10, |_, _, _| json!(2));
    assert_eq!(apply_filters_deprecated(&ctx, "rf_oldf", json!(1), &[], "1.0", "", ""), json!(2));
}
