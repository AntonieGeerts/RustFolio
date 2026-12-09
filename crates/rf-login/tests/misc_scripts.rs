//! robots.txt, favicon, wp-cron.php, wp-comments-post.php, wp-trackback.php,
//! wp-links-opml.php, wp-signup.php / wp-activate.php and wp-mail.php compared with PHP.

mod support;
use parking_lot::Mutex;
use rf_core::{App, json};
use std::sync::Arc;
use support::*;

type Mails = Arc<Mutex<Vec<rf_login::mail::OutgoingMail>>>;

fn pair(name: &str, mails: Option<Mails>) -> Option<(PhpServer, Arc<App>)> {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    let php = PhpServer::start(&format!("rf_test_rf_login_{name}_php"))?;
    let app = build_app(&format!("rf_test_rf_login_{name}_rs"), move |b| {
        let mails = mails.unwrap_or_default();
        b.registry::<rf_login::mail::MailTransport>().set(move |_, m| {
            mails.lock().push(m.clone());
            Ok(())
        });
    });
    Some((php, app))
}

fn check(what: &str, p: &HttpResult, r: &HttpResult, headers: &[&str]) {
    eprintln!("{what}: php {} {} bytes, rust {} {} bytes", p.status, p.body.len(), r.status, r.body.len());
    assert_eq!(p.status, r.status, "{what}: status");
    for h in headers {
        assert_eq!(p.header(h).map(normalize), r.header(h).map(normalize), "{what}: header {h}");
    }
    assert_same(what, &p.body, &r.body);
}

#[test]
fn robots_favicon_cron_signup_mail() {
    let Some((php, app)) = pair("misc", None) else { return };
    // robots.txt (front controller: is_robots()).
    let p = php.request("GET", "/?robots=1", &[], &[]);
    let r = run_with(&app, "GET", "/robots.txt", &[], &[], rf_login::robots::robots_response);
    check("robots.txt", &p, &r, &["content-type"]);
    assert!(r.body.contains("Sitemap: http://127.0.0.1:8081/?sitemap=index"));
    // favicon.ico.
    let p = php.request("GET", "/?favicon=1", &[], &[]);
    let r = run_with(&app, "GET", "/favicon.ico", &[], &[], rf_login::robots::favicon_response);
    check("favicon", &p, &r, &["location", "x-redirect-by"]);
    // wp-cron.php (nothing due in a fresh copy beyond what the PHP side has; both just answer).
    let p = php.request("GET", "/wp-cron.php", &[], &[]);
    let r = run(&app, "GET", "/wp-cron.php", &[], &[]);
    check("wp-cron.php", &p, &r, &["expires", "cache-control", "content-type"]);
    // wp-signup.php / wp-activate.php.
    for path in ["/wp-signup.php", "/wp-signup.php?new=x", "/wp-activate.php", "/wp-activate.php?key=abc"] {
        let p = php.request("GET", path, &[], &[]);
        let r = run(&app, "GET", path, &[], &[]);
        check(path, &p, &r, &["location", "x-redirect-by", "expires", "cache-control"]);
    }
    // wp-mail.php with the default mail server.
    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    check("wp-mail.php", &p, &r, &["content-type", "cache-control"]);
    // wp-mail.php rate limit.
    for db in [php.db.clone(), "rf_test_rf_login_misc_rs".to_string()] {
        sql(&db, "UPDATE wp_options SET option_value='pop.invalid' WHERE option_name='mailserver_url'");
        sql(&db, "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('_transient_mailserver_last_checked', '1', 'off')");
    }
    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    check("wp-mail.php rate limited", &p, &r, &["content-type"]);
    // wp-links-opml.php (no links in the reference install).
    for path in ["/wp-links-opml.php", "/wp-links-opml.php?link_cat=all", "/wp-links-opml.php?link_cat=2"] {
        let p = php.request("GET", path, &[], &[]);
        let r = run(&app, "GET", path, &[], &[]);
        check(path, &p, &r, &["content-type"]);
    }
}

#[test]
fn opml_with_links() {
    let Some((php, app)) = pair("opml", None) else { return };
    let code = "require_once ABSPATH . 'wp-admin/includes/bookmark.php'; $c = wp_insert_term('Friends', 'link_category'); wp_insert_link(array('link_name'=>'A & B','link_url'=>'https://a.example/','link_rss'=>'https://a.example/feed','link_category'=>array($c['term_id']))); wp_insert_link(array('link_name'=>'Zed','link_url'=>'https://z.example/','link_category'=>array($c['term_id']), 'link_visible'=>'N')); echo $c['term_id'];";
    let tid = wp_php(&php.db, code);
    // Same rows on the Rust side (copied with SQL to keep IDs and dates identical).
    for t in ["wp_links", "wp_terms", "wp_term_taxonomy", "wp_term_relationships"] {
        sql("rf_test_rf_login_opml_rs", &format!("DELETE FROM {t}"));
        sql("rf_test_rf_login_opml_rs", &format!("INSERT INTO {t} SELECT * FROM {}.{t}", php.db));
    }
    for path in ["/wp-links-opml.php".to_string(), format!("/wp-links-opml.php?link_cat={}", tid.trim())] {
        let p = php.request("GET", &path, &[], &[]);
        let r = run(&app, "GET", &path, &[], &[]);
        check(&path, &p, &r, &["content-type"]);
        assert!(r.body.contains("text=\"A &amp; B\""), "{}", r.body);
    }
    let ctx = cli_ctx(&app);
    let all = rf_login::opml::get_bookmarks(&ctx, &json!({"hide_invisible": 0, "orderby": "name", "order": "DESC"})).unwrap();
    let names: Vec<String> = all.iter().map(|b| b["link_name"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(names, vec!["Zed", "A &amp; B"]);
}

#[test]
fn trackbacks() {
    let Some((php, app)) = pair("trackback", None) else { return };
    let headers = ["content-type", "location", "x-pingback", "cache-control"];
    for path in ["/wp-trackback.php", "/wp-trackback.php?p=1", "/wp-trackback.php/1", "/wp-trackback.php?p=999", "/wp-trackback.php?page_id=2"] {
        let p = php.request("GET", path, &[], &[]);
        let r = run(&app, "GET", path, &[], &[]);
        check(path, &p, &r, &headers);
    }
    let form = [("url", "https://elsewhere.example/post"), ("title", "A title"), ("excerpt", "Some <b>excerpt</b>"), ("blog_name", "Else")];
    for (i, path) in ["/wp-trackback.php/1", "/wp-trackback.php/1", "/wp-trackback.php/3", "/wp-trackback.php/1"].iter().enumerate() {
        let form: Vec<(&str, &str)> = if i == 3 { vec![("url", "https://x.example/"), ("title", "T"), ("charset", "UTF-7")] } else { form.to_vec() };
        let p = php.request("POST", path, &form, &[]);
        let r = run(&app, "POST", path, &form, &[]);
        check(&format!("POST {path} #{i}"), &p, &r, &headers);
    }
    let q = "SELECT CONCAT(comment_type,'|',comment_author,'|',comment_author_url,'|',comment_content,'|',comment_approved) FROM wp_comments WHERE comment_type='trackback'";
    assert_eq!(sql_var(&php.db, q), sql_var("rf_test_rf_login_trackback_rs", q));
}

#[test]
fn comment_posting() {
    let mails: Mails = Arc::default();
    let Some((php, app)) = pair("comments", Some(mails.clone())) else { return };
    let headers = ["content-type", "location", "allow", "cache-control", "expires"];
    let p = php.request("GET", "/wp-comments-post.php", &[], &[]);
    let r = run(&app, "GET", "/wp-comments-post.php", &[], &[]);
    check("GET wp-comments-post.php", &p, &r, &headers);

    let post = |php: &PhpServer, app: &Arc<App>, form: &[(&str, &str)], what: &str| {
        let p = php.request("POST", "/wp-comments-post.php", form, &[]);
        let r = run(app, "POST", "/wp-comments-post.php", form, &[]);
        let norm = |s: Option<&str>| {
            s.map(|l| regex::Regex::new(r"moderation-hash=[0-9a-f]+").unwrap().replace(l, "moderation-hash=H").into_owned())
        };
        assert_eq!(norm(p.header("location")), norm(r.header("location")), "{what}: location");
        assert_eq!(cookie_shapes(&p), cookie_shapes(&r), "{what}: cookies");
        check(what, &p, &r, &["content-type", "cache-control"]);
        (p, r)
    };
    // Missing fields / bad email / empty comment / closed / missing post.
    post(&php, &app, &[("comment_post_ID", "1"), ("comment", "Hi"), ("author", ""), ("email", "")], "no name");
    post(&php, &app, &[("comment_post_ID", "1"), ("comment", "Hi"), ("author", "Al"), ("email", "nope")], "bad email");
    post(&php, &app, &[("comment_post_ID", "1"), ("comment", ""), ("author", "Al"), ("email", "al@example.com")], "empty");
    post(&php, &app, &[("comment_post_ID", "2"), ("comment", "Hi"), ("author", "Al"), ("email", "al@example.com")], "closed");
    post(&php, &app, &[("comment_post_ID", "999"), ("comment", "Hi"), ("author", "Al"), ("email", "al@example.com")], "missing post");
    // A new comment from an unknown author: held for moderation (comment_previously_approved).
    let form = [("comment_post_ID", "1"), ("comment", "Hello there"), ("author", "Al"), ("email", "al@example.com"), ("url", "")];
    let (p, _) = post(&php, &app, &form, "held");
    assert!(p.header("location").unwrap().contains("unapproved="), "{:?}", p.header("location"));
    // Duplicate.
    post(&php, &app, &form, "duplicate");
    // Flood (same IP, other text, within 15 s).
    post(&php, &app, &[("comment_post_ID", "1"), ("comment", "Again"), ("author", "Al"), ("email", "al@example.com")], "flood");
    // Stored rows are equal.
    let q = "SELECT CONCAT(comment_post_ID,'|',comment_author,'|',comment_author_email,'|',comment_content,'|',comment_approved,'|',comment_type) FROM wp_comments ORDER BY comment_ID DESC LIMIT 1";
    assert_eq!(sql_var(&php.db, q), sql_var("rf_test_rf_login_comments_rs", q));
    // The moderation e-mail went to the admin with PHP's text.
    let sent = mails.lock().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let id = sql_var("rf_test_rf_login_comments_rs", "SELECT MAX(comment_ID) FROM wp_comments").unwrap();
    let out = wp_php(
        &php.db,
        &format!("add_filter('pre_wp_mail', function($r, $a) {{ echo wp_json_encode($a); return true; }}, 10, 2); wp_notify_moderator({id});"),
    );
    let pm: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(pm["to"].as_str().unwrap(), sent[0].to[0].0);
    assert_eq!(pm["subject"].as_str().unwrap(), sent[0].subject);
    assert_eq!(pm["message"].as_str().unwrap(), sent[0].body);
}

#[test]
fn comment_posting_with_consent_and_approval() {
    let mails: Mails = Arc::default();
    let Some((php, app)) = pair("comments2", Some(mails.clone())) else { return };
    // The reference install's sample comment author is previously approved.
    let author = sql_var(&php.db, "SELECT CONCAT(comment_author,'|',comment_author_email) FROM wp_comments WHERE comment_ID=1").unwrap();
    let (name, email) = author.split_once('|').unwrap();
    let form = [
        ("comment_post_ID", "1"),
        ("comment", "Approved one"),
        ("author", name),
        ("email", email),
        ("url", "https://wordpress.org/"),
        ("wp-comment-cookies-consent", "yes"),
    ];
    let p = php.request("POST", "/wp-comments-post.php", &form, &[]);
    let r = run(&app, "POST", "/wp-comments-post.php", &form, &[]);
    assert_eq!(p.status, r.status);
    assert_eq!(p.header("location"), r.header("location"));
    assert_eq!(cookie_shapes(&p), cookie_shapes(&r));
    let rc = r.cookies();
    assert!(rc.iter().any(|(k, _)| k.starts_with("comment_author_email_")), "{rc:?}");
    // Approved comment → post author notification (admin wrote post 1 but the comment
    // isn't by them) with PHP's text.
    let sent = mails.lock().clone();
    if let Some(m) = sent.first() {
        let id = sql_var("rf_test_rf_login_comments2_rs", "SELECT MAX(comment_ID) FROM wp_comments").unwrap();
        let out = wp_php(
            &php.db,
            &format!("add_filter('pre_wp_mail', function($r, $a) {{ echo wp_json_encode($a); return true; }}, 10, 2); wp_notify_postauthor({id});"),
        );
        let pm: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(pm["subject"].as_str().unwrap(), m.subject);
        assert_eq!(pm["message"].as_str().unwrap(), m.body);
    }
}

/// The `rf_test_*` part of the stored cron array (core events PHP's `init` schedules are ignored).
fn test_crons(db: &str) -> String {
    let raw = sql_var(db, "SELECT option_value FROM wp_options WHERE option_name='cron'").unwrap_or_default();
    let v = rf_core::php::unserialize(&raw).expect("cron array");
    let mut out = vec![];
    for (ts, hooks) in v.as_object().expect("array") {
        let Some(hooks) = hooks.as_object() else { continue };
        for (hook, events) in hooks.iter().filter(|(h, _)| h.starts_with("rf_test_")) {
            out.push(format!("{ts} {hook} {}", rf_core::php::serialize(events)));
        }
    }
    out.join("\n")
}

#[test]
fn cron_scheduling_runner_and_spawn() {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return;
    }
    let Some(php) = PhpServer::start("rf_test_rf_login_cron_php") else { return };
    let rs = "rf_test_rf_login_cron_rs";
    let fired: Arc<Mutex<Vec<String>>> = Arc::default();
    let posted: Arc<Mutex<Vec<String>>> = Arc::default();
    let app = {
        let (fired, posted) = (fired.clone(), posted.clone());
        build_app(rs, move |b| {
            b.hooks.add_action("rf_test_single", "record", 10, move |_, a| {
                fired.lock().push(rf_core::util::wp_json_encode(&json!(a)));
            });
            b.registry::<rf_login::bridges::LoginBridges>().http_post = Some(Arc::new(move |_, url, _, _| {
                posted.lock().push(url.to_string());
                true
            }));
        })
    };
    let empty = r#"a:1:{s:7:"version";i:2;}"#;
    for db in [php.db.as_str(), rs] {
        sql(db, &format!("UPDATE wp_options SET option_value='{empty}' WHERE option_name='cron'"));
    }

    // Scheduling API: same return values and the same stored events.
    let p = wp_php(
        &php.db,
        r#"$r = array();
        $r[] = wp_schedule_single_event(1000000000, 'rf_test_single', array('a', 1));
        $r[] = wp_schedule_event(1000003600, 'hourly', 'rf_test_hourly');
        $r[] = wp_schedule_single_event(4000000000, 'rf_test_future');
        $r[] = wp_schedule_single_event(4000000060, 'rf_test_future', array(), true)->get_error_code();
        $r[] = wp_schedule_event(4000000000, 'bogus', 'rf_test_bogus', array(), true)->get_error_code();
        $r[] = wp_schedule_single_event(0, 'rf_test_zero', array(), true)->get_error_code();
        $r[] = wp_schedule_event(4000100000, 'daily', 'rf_test_daily', array('x' => 'y'));
        $r[] = wp_next_scheduled('rf_test_future');
        $r[] = wp_get_schedule('rf_test_hourly');
        $r[] = wp_get_scheduled_event('rf_test_daily', array('x' => 'y'))->interval;
        $r[] = wp_unschedule_event(4000100000, 'rf_test_daily', array('x' => 'y'));
        $r[] = wp_schedule_single_event(4000200000, 'rf_test_clear', array(1));
        $r[] = wp_schedule_single_event(4000300000, 'rf_test_clear', array(2));
        $r[] = wp_clear_scheduled_hook('rf_test_clear', array(1));
        $r[] = wp_schedule_single_event(4000400000, 'rf_test_clear', array(3));
        $r[] = wp_unschedule_hook('rf_test_clear');
        $r[] = wp_unschedule_hook('rf_test_none');
        echo implode('|', array_map(function ($v) { return var_export($v, true); }, $r));"#,
    );
    let r = {
        use rf_login::cron::*;
        let ctx = cli_ctx(&app);
        let e = json!([]);
        let mut r: Vec<String> = vec![];
        let b = |x: CronResult| match x {
            CronResult::Bool(b) => b.to_string(),
            CronResult::Value(v) => rf_core::php::to_php_string(&v),
            CronResult::Error(e) => format!("'{}'", e.get_error_code()),
        };
        r.push(b(wp_schedule_single_event(&ctx, &json!(1000000000), "rf_test_single", &json!(["a", 1]), false).unwrap()));
        r.push(b(wp_schedule_event(&ctx, &json!(1000003600), "hourly", "rf_test_hourly", &e, false).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(4000000000i64), "rf_test_future", &e, false).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(4000000060i64), "rf_test_future", &e, true).unwrap()));
        r.push(b(wp_schedule_event(&ctx, &json!(4000000000i64), "bogus", "rf_test_bogus", &e, true).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(0), "rf_test_zero", &e, true).unwrap()));
        r.push(b(wp_schedule_event(&ctx, &json!(4000100000i64), "daily", "rf_test_daily", &json!({"x": "y"}), false).unwrap()));
        r.push(wp_next_scheduled(&ctx, "rf_test_future", &e).unwrap().map(|t| t.to_string()).unwrap_or("false".into()));
        r.push(format!("'{}'", rf_core::php::to_php_string(&wp_get_schedule(&ctx, "rf_test_hourly", &e).unwrap())));
        r.push(wp_get_scheduled_event(&ctx, "rf_test_daily", &json!({"x": "y"}), None).unwrap().and_then(|ev| ev.interval).unwrap().to_string());
        r.push(b(wp_unschedule_event(&ctx, &json!(4000100000i64), "rf_test_daily", &json!({"x": "y"}), false).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(4000200000i64), "rf_test_clear", &json!([1]), false).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(4000300000i64), "rf_test_clear", &json!([2]), false).unwrap()));
        r.push(b(wp_clear_scheduled_hook(&ctx, "rf_test_clear", &json!([1]), false).unwrap()));
        r.push(b(wp_schedule_single_event(&ctx, &json!(4000400000i64), "rf_test_clear", &json!([3]), false).unwrap()));
        r.push(b(wp_unschedule_hook(&ctx, "rf_test_clear", false).unwrap()));
        r.push(b(wp_unschedule_hook(&ctx, "rf_test_none", false).unwrap()));
        r.join("|")
    };
    assert_eq!(p, r, "scheduling API results");
    let before = test_crons(&php.db);
    assert_eq!(before, test_crons(rs), "stored cron events after scheduling");
    assert!(before.contains("1000000000 rf_test_single"), "{before}");

    // wp-cron.php runs the due events: the single event goes, the hourly one moves to its
    // next slot, the future one stays; the lock transient is released.
    let p = php.request("GET", "/wp-cron.php", &[], &[]);
    let r = run(&app, "GET", "/wp-cron.php", &[], &[]);
    check("wp-cron.php run", &p, &r, &["expires", "cache-control", "content-type"]);
    let after = test_crons(&php.db);
    assert_eq!(after, test_crons(rs), "stored cron events after the run");
    assert!(!after.contains("rf_test_single") && after.contains("rf_test_hourly") && after.contains("4000000000 rf_test_future"), "{after}");
    assert_eq!(fired.lock().as_slice(), [r#"["a",1]"#.to_string()]);
    for db in [php.db.as_str(), rs] {
        assert_eq!(sql_var(db, "SELECT COUNT(*) FROM wp_options WHERE option_name='_transient_doing_cron'").as_deref(), Some("0"), "{db}");
    }

    // spawn_cron(): posts to wp-cron.php with the lock key once a due event exists, then
    // respects the lock.
    let ctx = cli_ctx(&app);
    assert!(!rf_login::cron::spawn_cron(&ctx, 0.0).unwrap(), "nothing due yet");
    rf_login::cron::wp_schedule_single_event(&ctx, &json!(1000000000), "rf_test_single", &json!([]), false).unwrap();
    let ctx = cli_ctx(&app);
    assert!(rf_login::cron::spawn_cron(&ctx, 0.0).unwrap());
    let url = posted.lock().pop().expect("loopback request");
    let lock = sql_var(rs, "SELECT option_value FROM wp_options WHERE option_name='_transient_doing_cron'").expect("lock");
    assert_eq!(url, format!("http://127.0.0.1:8081/wp-cron.php?doing_wp_cron={lock}"));
    assert!(regex::Regex::new(r"^\d{10}\.\d{22}$").unwrap().is_match(&lock), "{lock}");
    let ctx = cli_ctx(&app);
    assert!(!rf_login::cron::spawn_cron(&ctx, 0.0).unwrap(), "locked");
    // The spawned runner (with the key) runs the event and releases the lock.
    let r = run(&app, "GET", &format!("/wp-cron.php?doing_wp_cron={lock}"), &[], &[]);
    assert_eq!(r.status, 200);
    assert_eq!(fired.lock().len(), 2);
    assert_eq!(sql_var(rs, "SELECT COUNT(*) FROM wp_options WHERE option_name='_transient_doing_cron'").as_deref(), Some("0"));
    assert!(posted.lock().is_empty());
}
