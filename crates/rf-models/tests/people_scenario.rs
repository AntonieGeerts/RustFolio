//! End-to-end people/taxonomy scenario compared line by line with the reference WordPress.
//!
//! `tests/fixtures/people_scenario.php` was run in the reference install
//! (`WP_USER=1 wp-php - < people_scenario.php`, inside a rolled-back transaction) and its
//! output saved as `tests/fixtures/people_scenario_expected.txt`. This test performs the
//! same operations on a fresh copy of the reference database and prints the same lines
//! (ids are replaced by labels). Needs the dev MySQL; skipped otherwise.

use indexmap::IndexMap;
use rf_core::options::update_option;
use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Value, WpError, json};
use rf_models::capabilities;
use rf_models::comments::{self, CommentQuery, CommentsResult};
use rf_models::posts;
use rf_models::roles;
use rf_models::terms::{self, query::TermsResult};
use rf_models::types::{Comment, Term};
use rf_models::users::{self, query::UserQuery};
use std::cell::RefCell;
use std::sync::Arc;

fn db_available() -> bool {
    rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_ok()
}

fn app() -> Arc<App> {
    let mut b = test_builder("rf_test_models_people_scenario");
    rf_models::register(&mut b);
    b.registry::<rf_models::posts::insert::ContentBridges>().current_theme_supports =
        Some(|_ctx, f, _| f == "post-thumbnails" || f == "post-formats");
    // Stand-in for rf-formatting's `esc_url_raw` on `pre_user_url` (not a dependency here).
    b.hooks.add_filter("pre_user_url", "test_esc_url_raw", 10, |_ctx, v, _| match v {
        Value::String(s) if !s.is_empty() && !s.contains("://") => Value::String(format!("http://{s}")),
        other => other,
    });
    b.build()
}

struct S {
    labels: RefCell<IndexMap<String, String>>,
    out: RefCell<Vec<String>>,
}

impl S {
    fn lab(&self, kind: &str, id: u64, label: &str) -> u64 {
        self.labels.borrow_mut().insert(format!("{kind}{id}"), label.to_string());
        id
    }
    fn nm(&self, kind: &str, id: u64) -> Value {
        if id == 0 {
            return json!(0);
        }
        match self.labels.borrow().get(&format!("{kind}{id}")) {
            Some(l) => json!(l),
            None => json!(format!("{kind}?{id}")),
        }
    }
    fn u(&self, id: u64) -> Value {
        self.nm("u", id)
    }
    fn t(&self, id: u64) -> Value {
        self.nm("t", id)
    }
    fn c(&self, id: u64) -> Value {
        self.nm("c", id)
    }
    fn o(&self, k: &str, v: Value) {
        self.out.borrow_mut().push(serde_json::to_string(&json!([k, v])).unwrap());
    }
    fn tl(&self, terms: &[Term]) -> Value {
        Value::Array(
            terms
                .iter()
                .map(|x| json!([x.name, x.slug, self.t(x.term_id), self.t(x.parent), x.count, x.term_group]))
                .collect(),
        )
    }
    fn cl(&self, cs: &[Comment]) -> Value {
        Value::Array(
            cs.iter()
                .map(|c| json!([self.c(c.comment_id), c.comment_author, c.comment_approved, self.c(c.comment_parent)]))
                .collect(),
        )
    }
}

fn err(e: &WpError) -> Value {
    json!(["ERR", e.get_error_code(), e.get_error_message()])
}

fn res<T: Into<Value>>(r: Result<T, WpError>) -> Value {
    match r {
        Ok(v) => v.into(),
        Err(e) => err(&e),
    }
}

/// PHP `json_encode` of an `IndexMap<String, bool>`.
fn caps(m: &IndexMap<String, bool>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
}

fn meta_s(ctx: &Ctx, id: u64, key: &str) -> Value {
    users::get_user_meta(ctx, id, key, true)
}

#[test]
fn people_scenario_matches_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let app = app();
    let ctx = Ctx::cli(app.clone());
    users::wp_set_current_user(&ctx, 1);
    let ctx = &ctx;
    let s = S { labels: RefCell::new(IndexMap::new()), out: RefCell::new(Vec::new()) };
    s.lab("u", 1, "admin");
    s.lab("t", 1, "uncat");
    s.lab("c", 1, "c1");
    s.lab("p", 1, "hello");
    s.lab("p", 2, "sample");
    s.lab("p", 3, "privacy");

    users_part(ctx, &s);
    terms_part(ctx, &s);
    comments_part(ctx, &s);

    let got = s.out.borrow();
    let expected: Vec<&str> = include_str!("fixtures/people_scenario_expected.txt").lines().collect();
    let mut bad = 0;
    for (i, want) in expected.iter().enumerate() {
        let g = got.get(i).map(String::as_str).unwrap_or("<missing>");
        let gv: Value = serde_json::from_str(g).unwrap_or(Value::Null);
        let wv: Value = serde_json::from_str(want).unwrap();
        if gv != wv {
            bad += 1;
            eprintln!("line {}:\n  got:      {}\n  expected: {}", i + 1, trunc(g), trunc(want));
        }
    }
    if got.len() != expected.len() {
        eprintln!("line count {} != {}", got.len(), expected.len());
        bad += 1;
    }
    assert_eq!(bad, 0, "people scenario output differs from the reference");
}

fn trunc(s: &str) -> String {
    if s.len() > 3000 { format!("{}...", &s[..3000]) } else { s.to_string() }
}

fn insert_post(ctx: &Ctx, s: &S, label: &str, arr: Value) -> u64 {
    let id = posts::insert::wp_insert_post(ctx, &arr, true).unwrap().unwrap();
    s.lab("p", id, label)
}

fn users_part(ctx: &Ctx, s: &S) {
    let errs = [
        json!({"user_login": "", "user_pass": "x"}),
        json!({"user_login": "a".repeat(61), "user_pass": "x"}),
        json!({"user_login": "admin", "user_pass": "x"}),
        json!({"user_login": "newbie", "user_pass": "x", "user_email": "admin@example.com"}),
        json!({"user_login": "newbie", "user_pass": "x", "user_nicename": "n".repeat(51)}),
        json!({"user_login": "newbie", "user_pass": "x", "user_url": format!("http://{}.com", "u".repeat(100))}),
        json!({"user_login": "newbie", "user_pass": "x", "user_email": format!("{}@example.com", "e".repeat(95))}),
        json!({"user_login": "!!!", "user_pass": "x"}),
    ];
    for (i, ud) in errs.iter().enumerate() {
        s.o(&format!("insert_err{i}"), res(users::wp_insert_user(ctx, ud).unwrap()));
    }
    let ins = |label: &str, v: Value| -> u64 {
        let id = users::wp_insert_user(ctx, &v).unwrap().unwrap();
        s.lab("u", id, label)
    };
    let john = ins(
        "john",
        json!({"user_login": "john", "user_pass": "pw", "user_email": "john@example.com", "first_name": "John",
            "last_name": "Doe", "role": "editor", "user_registered": "2021-02-03 04:05:06"}),
    );
    let u = users::get_userdata(ctx, john).unwrap().unwrap();
    s.o(
        "john",
        json!([u.user_login, u.user_nicename, u.display_name, u.user_email, u.user_url, u.user_registered, u.roles,
            caps(&u.caps), rf_core::php::value_intval(&users::user_get(ctx, &u, "user_level"))]),
    );
    let mut m = match users::get_user_meta(ctx, john, "", false) {
        Value::Object(m) => m,
        _ => Default::default(),
    };
    m.shift_remove("session_tokens");
    m.sort_keys();
    s.o("john_meta", Value::Object(m));
    let jane = ins(
        "jane",
        json!({"user_login": "Jane Smith", "user_pass": "pw", "user_email": "jane@example.com", "nickname": "JJ",
            "display_name": "Jane S", "user_url": "example.org/jane", "role": "author", "user_registered": "2022-02-03 04:05:06"}),
    );
    let u = users::get_userdata(ctx, jane).unwrap().unwrap();
    s.o("jane", json!([u.user_login, u.user_nicename, u.display_name, u.user_url, users::user_get(ctx, &u, "nickname"), u.roles]));
    let jane2 = ins(
        "jane2",
        json!({"user_login": "jane-smith", "user_pass": "pw", "role": "subscriber", "user_registered": "2023-02-03 04:05:06"}),
    );
    let u = users::get_userdata(ctx, jane2).unwrap().unwrap();
    s.o("jane2", json!([u.user_login, u.user_nicename, u.display_name, u.user_email, u.roles]));
    let bob = users::wp_create_user(ctx, "bob", "pw", "bob@example.com").unwrap().unwrap();
    s.lab("u", bob, "bob");
    let u = users::get_userdata(ctx, bob).unwrap().unwrap();
    s.o(
        "bob",
        json!([u.user_login, u.display_name, u.roles, rf_core::php::value_intval(&users::user_get(ctx, &u, "user_level")),
            meta_s(ctx, bob, "wp_user_level")]),
    );
    let opt_u = |v: Option<u64>| v.map(|i| s.u(i)).unwrap_or(json!(false));
    s.o(
        "exists",
        json!([
            opt_u(users::username_exists(ctx, "john").unwrap()),
            opt_u(users::username_exists(ctx, "nobody").unwrap()),
            opt_u(users::email_exists(ctx, "jane@example.com").unwrap()),
            opt_u(users::email_exists(ctx, "no@example.com").unwrap())
        ]),
    );
    s.o(
        "validate",
        json!([
            users::validate_username(ctx, "ok_name"),
            users::validate_username(ctx, "bad<name>"),
            users::validate_username(ctx, ""),
            rf_models::users::util::sanitize_user(ctx, "Héllo <b>W</b>!  x", false),
            rf_models::users::util::sanitize_user(ctx, "Héllo <b>W</b>!  x", true),
            rf_models::users::util::sanitize_user(ctx, "a&amp;b%20c", false)
        ]),
    );
    let by = |f: &str, v: &str| users::get_user_by(ctx, f, v).unwrap().map(|u| s.u(u.id)).unwrap_or(json!(false));
    s.o(
        "by",
        json!([by("login", "john"), by("email", "jane@example.com"), by("slug", "jane-smith-2"), by("id", &bob.to_string()), by("login", "zzz")]),
    );
    s.o("upd", res(users::wp_update_user(ctx, &json!({"ID": bob, "user_email": "john@example.com"})).unwrap()));
    let r = users::wp_update_user(ctx, &json!({"ID": bob, "display_name": "Bobby", "role": "contributor", "description": "Hi"}))
        .unwrap()
        .unwrap();
    s.o("upd2", s.u(r));
    let u = users::get_userdata(ctx, bob).unwrap().unwrap();
    s.o(
        "bob2",
        json!([u.display_name, u.roles, users::user_get(ctx, &u, "description"),
            rf_core::php::value_intval(&users::user_get(ctx, &u, "user_level"))]),
    );
    s.o("upd3", res(users::wp_update_user(ctx, &json!({"ID": 99999, "display_name": "x"})).unwrap()));
    let mut u = users::get_userdata(ctx, bob).unwrap().unwrap();
    users::user_add_role(ctx, &mut u, "author").unwrap();
    let truthy_caps: Vec<String> = u.caps.iter().filter(|(_, v)| **v).map(|(k, _)| k.clone()).collect();
    s.o("bob_roles1", json!([u.roles, truthy_caps, rf_core::php::value_intval(&meta_s(ctx, bob, "wp_user_level"))]));
    users::user_add_cap(ctx, &mut u, "do_stuff", true).unwrap();
    users::user_add_cap(ctx, &mut u, "no_stuff", false).unwrap();
    s.o(
        "bob_caps",
        json!([caps(&u.caps), capabilities::user_can_obj(ctx, &u, "do_stuff", &[]),
            capabilities::user_can_obj(ctx, &u, "no_stuff", &[]), capabilities::user_can_obj(ctx, &u, "publish_posts", &[]),
            capabilities::user_can_obj(ctx, &u, "edit_others_posts", &[])]),
    );
    users::user_remove_role(ctx, &mut u, "contributor").unwrap();
    users::user_remove_cap(ctx, &mut u, "do_stuff").unwrap();
    s.o("bob_caps2", json!([u.roles, caps(&u.caps)]));
    users::user_set_role(ctx, &mut u, "editor").unwrap();
    s.o("bob_caps3", json!([u.roles, caps(&u.caps), rf_core::php::value_intval(&meta_s(ctx, bob, "wp_user_level"))]));
    users::user_set_role(ctx, &mut u, "").unwrap();
    s.o("bob_caps4", json!([u.roles, caps(&u.caps), meta_s(ctx, bob, "wp_user_level")]));
    users::user_set_role(ctx, &mut u, "subscriber").unwrap();
    // roles
    roles::add_role(ctx, "tester", "Tester", &json!({"read": true, "test_things": true})).unwrap();
    let dup = roles::add_role(ctx, "tester", "Tester 2", &json!({})).unwrap();
    s.o("role_add_dup", if dup.is_some() { json!("role") } else { Value::Null });
    let r = roles::get_role(ctx, "tester").unwrap();
    s.o("role", json!([r.name, caps(&r.capabilities)]));
    let mut r = r;
    r.add_cap(ctx, "more", true).unwrap();
    r.remove_cap(ctx, "read").unwrap();
    s.o("role2", caps(&roles::get_role(ctx, "tester").unwrap().capabilities));
    s.o("role_names", json!(roles::wp_roles(ctx).borrow().get_names()));
    s.o("role_editor", caps(&roles::get_role(ctx, "editor").unwrap().capabilities));
    roles::remove_role(ctx, "tester").unwrap();
    s.o("role_removed", if roles::get_role(ctx, "tester").is_some() { json!("role") } else { Value::Null });
    // options / meta
    users::update_user_option(ctx, john, "my_opt", json!("val1"), false).unwrap();
    users::update_user_option(ctx, john, "glob_opt", json!("g"), true).unwrap();
    s.o(
        "uopt",
        json!([users::get_user_option(ctx, "my_opt", john), users::get_user_option(ctx, "glob_opt", john),
            meta_s(ctx, john, "wp_my_opt"), users::get_user_option(ctx, "nope", john)]),
    );
    users::add_user_meta(ctx, john, "multi", json!("a"), false).unwrap();
    users::add_user_meta(ctx, john, "multi", json!("b"), false).unwrap();
    users::add_user_meta(ctx, john, "arr", json!({"x": 1}), false).unwrap();
    let m1 = users::get_user_meta(ctx, john, "multi", false);
    let arr = meta_s(ctx, john, "arr");
    let add_u = users::add_user_meta(ctx, john, "arr", json!(2), true).unwrap();
    let del = users::delete_user_meta(ctx, john, "multi", Some(&json!("a"))).unwrap();
    s.o(
        "umeta",
        json!([m1, arr, add_u.map(|_| json!("id")).unwrap_or(json!(false)), del, users::get_user_meta(ctx, john, "multi", false)]),
    );
    let cm = users::wp_get_user_contact_methods(ctx, None);
    s.o("contact", if cm.is_empty() { json!([]) } else { json!(cm) });
    // posts
    ctx.db().query(&format!("UPDATE {} SET post_author = ? WHERE ID = 2", ctx.db().posts()), (jane,)).unwrap();
    posts::clean_post_cache(ctx, 2).unwrap();
    for (t, st, ty, a) in [("p1", "publish", "post", jane), ("p2", "draft", "post", jane), ("p3", "private", "post", jane), ("p4", "publish", "page", john)] {
        insert_post(ctx, s, t, json!({"post_title": t, "post_status": st, "post_type": ty, "post_author": a}));
    }
    s.o(
        "count_posts",
        json!([
            users::count_user_posts(ctx, jane, &["post"], false).unwrap(),
            users::count_user_posts(ctx, jane, &["post", "page"], false).unwrap(),
            users::count_user_posts(ctx, jane, &["post"], true).unwrap(),
            users::count_user_posts(ctx, john, &["page"], false).unwrap()
        ]),
    );
    let cm = users::count_many_users_posts(ctx, &[1, jane, john, bob], &["post"], false).unwrap();
    let mut cm2 = serde_json::Map::new();
    for (k, v) in cm {
        cm2.insert(s.u(k).as_str().unwrap().to_string(), v);
    }
    s.o("count_many", Value::Object(cm2));
    for strat in ["time", "memory"] {
        let (total, roles) = users::count_users(ctx, strat).unwrap();
        s.o(&format!("count_users_{strat}"), json!({"total_users": total, "avail_roles": roles}));
    }
    let uq = |args: Value| -> Value {
        let q = UserQuery::new(ctx, &args).unwrap();
        let ids: Vec<Value> = q.get_results().ids().into_iter().map(|i| s.u(i)).collect();
        json!([ids, q.get_total()])
    };
    s.o("uq1", uq(json!({"search": "jane*", "orderby": "login"})));
    s.o("uq2", uq(json!({"search": "*example.com", "search_columns": ["user_email"], "orderby": "email", "order": "DESC"})));
    s.o("uq3", uq(json!({"role__not_in": ["subscriber"], "orderby": "nicename"})));
    s.o("uq4", uq(json!({"has_published_posts": ["page"], "orderby": "ID"})));
    s.o("uq5", uq(json!({"capability__in": ["publish_posts"], "orderby": "ID"})));
    s.o("uq6", uq(json!({"meta_query": [{"key": "first_name", "value": "Jo", "compare": "LIKE"}]})));
    s.o("uq7", uq(json!({"exclude": [1], "number": 2, "offset": 1, "orderby": "user_registered"})));
    s.o("uq8", uq(json!({"orderby": "display_name", "order": "DESC"})));
    s.o("uq9", uq(json!({"nicename__in": ["john", "bob"], "orderby": "nicename__in"})));
    s.o("uq10", uq(json!({"search": "john", "search_columns": ["user_login", "display_name"]})));
    s.o("uq11", uq(json!({"role": ["editor", "administrator"]})));
    s.o("uq12", uq(json!({"orderby": "post_count", "order": "DESC", "number": 3})));
    let gu = users::get_users(ctx, &json!({"fields": "all_with_meta", "orderby": "ID", "number": 2})).unwrap();
    let keys: Vec<Value> = gu.ids().into_iter().map(|i| s.u(i)).collect();
    let first = gu.users()[0].clone();
    s.o("get_users_meta", json!([keys, first.user_login, users::user_get(ctx, &first, "first_name")]));
    let gu = users::get_users(ctx, &json!({"fields": ["ID", "user_login"], "orderby": "login", "number": 2})).unwrap();
    let rows: Vec<Value> = match &gu {
        users::query::UserQueryResult::Rows(r) => r
            .iter()
            .map(|x| {
                let id = |k: &str| x.get(k).map(|v| s.u(rf_core::php::value_intval(v) as u64)).unwrap_or(Value::Null);
                json!([id("ID"), x["user_login"], id("id")])
            })
            .collect(),
        _ => vec![],
    };
    s.o("get_users_fields", json!(rows));
    let gu = users::get_users(ctx, &json!({"fields": "user_email", "orderby": "email", "order": "DESC", "number": 2})).unwrap();
    s.o("get_users_col", match gu {
        users::query::UserQueryResult::Col(c) => json!(c),
        _ => Value::Null,
    });
    let gu = users::get_users(ctx, &json!({"fields": ["ID", "display_name"], "orderby": "ID"})).unwrap();
    let names: Vec<Value> = match gu {
        users::query::UserQueryResult::Rows(r) => r.iter().map(|x| x["display_name"].clone()).collect(),
        other => other.users().iter().map(|u| json!(u.display_name)).collect(),
    };
    s.o("get_users", json!(names));
    s.o("delete_reassign", json!(users::wp_delete_user(ctx, jane, Some(john)).unwrap()));
    let gone = users::get_userdata(ctx, jane).unwrap().is_some();
    s.o(
        "after_delete",
        json!([gone, s.u(posts::get_post(ctx, 2).unwrap().unwrap().post_author),
            users::count_user_posts(ctx, john, &["post", "page"], false).unwrap(), users::get_user_meta(ctx, jane, "nickname", false)]),
    );
    s.o("delete_plain", json!(users::wp_delete_user(ctx, jane2, None).unwrap()));
    let del = users::wp_insert_user(ctx, &json!({"user_login": "deleteme", "user_pass": "x", "role": "author"})).unwrap().unwrap();
    let mut dp = Vec::new();
    for (st, ty) in [("publish", "post"), ("draft", "post"), ("publish", "page"), ("publish", "wp_block"), ("inherit", "revision")] {
        let arr = json!({"post_title": format!("d {ty}"), "post_status": st, "post_type": ty, "post_author": del});
        dp.push(posts::insert::wp_insert_post(ctx, &arr, true).unwrap().unwrap());
    }
    let links = ctx.db().links();
    ctx.db().query(&format!("INSERT INTO {links} (link_url, link_name, link_owner) VALUES ('http://l.example', 'L', ?)"), (del,)).unwrap();
    let d = users::wp_delete_user(ctx, del, None).unwrap();
    let st: Vec<Value> = dp
        .iter()
        .map(|id| posts::get_post(ctx, *id).unwrap().map(|p| json!([p.post_status, p.post_author > 0])).unwrap_or(Value::Null))
        .collect();
    let nlinks = ctx.db().get_var(&format!("SELECT COUNT(*) FROM {links}"), ()).unwrap().unwrap_or_default();
    s.o("delete_noreassign", json!([d, st, nlinks.parse::<i64>().unwrap()]));
    s.lab("u", john, "john");
    s.lab("u", bob, "bob");
}

fn ins_term(ctx: &Ctx, s: &S, label: &str, name: &str, tax: &str, args: Value) -> u64 {
    let (id, _) = terms::wp_insert_term(ctx, name, tax, &args).unwrap().unwrap();
    s.lab("t", id, label)
}

fn tid(r: Result<(u64, u64), WpError>, s: &S) -> Value {
    match r {
        Ok((id, _)) => json!([s.t(id)]),
        Err(e) => err(&e),
    }
}

fn get_t(ctx: &Ctx, id: u64) -> Term {
    terms::get_term(ctx, id, "").unwrap().unwrap()
}

fn terms_part(ctx: &Ctx, s: &S) {
    let fruit = ins_term(ctx, s, "fruit", "Fruit", "category", json!({"description": "Food"}));
    let apple = ins_term(ctx, s, "apple", "Apple", "category", json!({"parent": fruit}));
    let gala = ins_term(ctx, s, "gala", "Gala", "category", json!({"parent": apple, "slug": "gala"}));
    let veg = ins_term(ctx, s, "veg", "Veg", "category", json!({}));
    let apple2 = ins_term(ctx, s, "apple2", "Apple", "category", json!({"parent": veg}));
    let a2 = get_t(ctx, apple2);
    s.o("t_apple2", json!([a2.slug, a2.name]));
    s.o("t_dup", res(terms::wp_insert_term(ctx, "Apple", "category", &json!({"parent": fruit})).unwrap().map(|_| json!("ok"))));
    let other = ins_term(ctx, s, "other", "Other", "category", json!({"slug": "fruit"}));
    s.o("t_dup_slug", json!([get_t(ctx, other).slug]));
    s.o("t_parent", res(terms::wp_insert_term(ctx, "Orphan", "category", &json!({"parent": 999999})).unwrap().map(|_| json!("ok"))));
    s.o("t_ws", res(terms::wp_insert_term(ctx, "   ", "category", &json!({})).unwrap().map(|_| json!("ok"))));
    let red = ins_term(ctx, s, "red", "Red", "post_tag", json!({}));
    s.o("t_badtax", res(terms::wp_insert_term(ctx, "Red", "genre_x", &json!({})).unwrap().map(|_| json!("ok"))));
    let fruit_tag = ins_term(ctx, s, "fruit_tag", "Fruit", "post_tag", json!({}));
    s.o("fruit_tag", json!([get_t(ctx, fruit_tag).slug]));
    let crimson = ins_term(ctx, s, "crimson", "Crimson", "post_tag", json!({"alias_of": "red"}));
    let (rg, cg) = (get_t(ctx, red).term_group, get_t(ctx, crimson).term_group);
    s.o("alias", json!([rg, cg > 0, rg == cg]));
    s.o("t_upd_dup", tid(terms::wp_update_term(ctx, veg, "category", &json!({"slug": "fruit"})).unwrap(), s));
    let r = terms::wp_update_term(ctx, veg, "category", &json!({"name": "Vegetables", "parent": fruit, "description": "Greens"}))
        .unwrap()
        .unwrap();
    s.o("t_upd", s.tl(&[get_t(ctx, r.0)]));
    s.o("t_upd_self", tid(terms::wp_update_term(ctx, veg, "category", &json!({"parent": veg})).unwrap(), s));
    s.o("t_upd_self2", s.t(get_t(ctx, veg).parent));
    s.o("t_upd_empty", tid(terms::wp_update_term(ctx, veg, "category", &json!({"name": ""})).unwrap(), s));
    s.o("t_upd_missing", tid(terms::wp_update_term(ctx, 999999, "category", &json!({"name": "x"})).unwrap(), s));
    let by = |f: &str, v: Value, tax: &str| terms::get_term_by(ctx, f, &v, tax).unwrap();
    let gala_tt = get_t(ctx, gala).term_taxonomy_id;
    s.o(
        "t_by",
        json!([
            s.t(by("slug", json!("apple"), "category").unwrap().term_id),
            s.t(by("name", json!("Apple"), "category").unwrap().term_id),
            s.t(by("id", json!(gala), "category").unwrap().term_id),
            s.t(by("term_taxonomy_id", json!(gala_tt), "").unwrap().term_id),
            by("slug", json!("nope"), "category").map(|_| json!("x")).unwrap_or(json!(false)),
            by("name", json!("Fruit"), "post_tag").unwrap().taxonomy
        ]),
    );
    let te = terms::term_exists(ctx, &json!("Apple"), "category", Some(veg as i64)).unwrap().unwrap();
    let te2 = terms::term_exists(ctx, &json!("apple"), "", None).unwrap();
    let te3 = terms::term_exists(ctx, &json!("Nope"), "category", None).unwrap();
    let te4 = terms::term_exists(ctx, &json!(gala), "", None).unwrap().unwrap();
    let te5 = terms::term_exists(ctx, &json!("gala"), "category", None).unwrap().unwrap();
    s.o(
        "t_exists",
        json!([s.t(te.term_id), te2.map(|t| s.t(t.term_id)).unwrap_or(json!(0)),
            te3.map(|_| json!("x")).unwrap_or(Value::Null), s.t(te4.term_id), s.t(te5.term_id)]),
    );
    let ch: Vec<Value> = terms::get_term_children(ctx, fruit, "category").unwrap().unwrap().into_iter().map(|i| s.t(i)).collect();
    s.o("t_children", json!(ch));
    let an: Vec<Value> = terms::get_ancestors(ctx, gala, "category", "taxonomy").unwrap().into_iter().map(|i| s.t(i)).collect();
    s.o("t_ancestors", json!(an));
    s.o(
        "t_is_anc",
        json!([terms::term_is_ancestor_of(ctx, fruit, gala, "category").unwrap(), terms::cat_is_ancestor_of(ctx, gala, fruit).unwrap(),
            terms::cat_is_ancestor_of(ctx, apple, gala).unwrap()]),
    );
    let mut h = serde_json::Map::new();
    for (k, v) in terms::_get_term_hierarchy(ctx, "category").unwrap() {
        h.insert(s.t(k).as_str().unwrap().to_string(), Value::Array(v.into_iter().map(|i| s.t(i)).collect()));
    }
    s.o("t_hier", Value::Object(h));
    let cp = |p: &str, full: bool| terms::get_category_by_path(ctx, p, full).unwrap().map(|t| s.t(t.term_id)).unwrap_or(Value::Null);
    s.o("cat_path", json!([cp("fruit/apple/gala", true), cp("gala", false), cp("apple/gala", true), cp("/fruit/apple/", true)]));
    s.o(
        "cat_misc",
        json!([s.t(terms::get_cat_ID(ctx, "Gala").unwrap()), terms::get_cat_ID(ctx, "Nope").unwrap(), terms::get_cat_name(ctx, apple).unwrap(),
            terms::get_cat_name(ctx, 999999).unwrap(), s.t(terms::get_category_by_slug(ctx, "gala").unwrap().unwrap().term_id)]),
    );
    // object terms
    let p1 = insert_post(ctx, s, "tp1", json!({"post_title": "tp1", "post_status": "publish", "post_category": [apple]}));
    let p2 = insert_post(ctx, s, "tp2", json!({"post_title": "tp2", "post_status": "draft", "post_category": [gala, apple]}));
    let p3 = insert_post(ctx, s, "tp3", json!({"post_title": "tp3", "post_status": "publish", "post_category": [gala]}));
    let set =
        terms::wp_set_object_terms(ctx, p1, &[json!("Red"), json!("blue"), json!(fruit_tag), json!("Green Leaf")], "post_tag", false)
            .unwrap()
            .unwrap();
    s.o("set1", json!(set.len()));
    let ot = |ids: &[u64], taxes: &[&str], args: Value| terms::wp_get_object_terms(ctx, ids, taxes, &args).unwrap().unwrap();
    for (sl, l) in [("green-leaf", "green"), ("blue", "blue")] {
        let id = terms::get_term_by(ctx, "slug", &json!(sl), "post_tag").unwrap().unwrap().term_id;
        s.lab("t", id, l);
    }
    s.o("set1_terms", s.tl(&ot(&[p1], &["post_tag"], json!({})).terms()));
    s.o("set_append", json!(terms::wp_set_object_terms(ctx, p3, &[json!("red")], "post_tag", true).unwrap().unwrap().len()));
    s.o("remove", res(terms::wp_remove_object_terms(ctx, p1, &[json!("blue"), json!(red)], "post_tag").unwrap()));
    s.o("after_remove", s.tl(&ot(&[p1], &["post_tag"], json!({"orderby": "term_id"})).terms()));
    s.o("add", json!(terms::wp_add_object_terms(ctx, p1, &[json!("red")], "post_tag").unwrap().unwrap().len()));
    let blue = terms::get_term_by(ctx, "slug", &json!("blue"), "post_tag").unwrap().unwrap().term_id;
    s.o(
        "counts",
        json!([get_t(ctx, red).count, get_t(ctx, blue).count, get_t(ctx, apple).count, get_t(ctx, gala).count, get_t(ctx, fruit).count]),
    );
    s.o("obj_terms_multi", s.tl(&ot(&[p1, p3], &["post_tag", "category"], json!({"orderby": "name"})).terms()));
    let ids: Vec<Value> = ot(&[p1, p3], &["post_tag"], json!({"fields": "ids"})).ids().into_iter().map(|i| s.t(i)).collect();
    s.o(
        "obj_terms_fields",
        json!([ids, ot(&[p1], &["post_tag"], json!({"fields": "names", "orderby": "name", "order": "DESC"})).to_value(),
            ot(&[p1], &["post_tag"], json!({"fields": "slugs"})).to_value(),
            ot(&[p1, p3], &["post_tag"], json!({"fields": "all_with_object_id"})).len()]),
    );
    let iot = |id: u64, terms_: &[Value]| res(terms::is_object_in_term(ctx, id, "post_tag", terms_).unwrap());
    s.o(
        "is_in",
        json!([iot(p1, &[json!("red")]), iot(p1, &[json!("blue")]), iot(p1, &[]), iot(p2, &[]),
            terms::has_term(ctx, &[json!("Red")], "post_tag", p1).unwrap(), terms::has_term(ctx, &[json!(gala)], "category", p3).unwrap(),
            terms::has_category(ctx, &[json!("apple")], p1).unwrap(), terms::has_tag(ctx, &[], p3).unwrap()]),
    );
    let gtt = |id: u64, tax: &str| match terms::get_the_terms(ctx, id, tax).unwrap() {
        Ok(Some(t)) => s.tl(&t),
        Ok(None) => json!(false),
        Err(e) => err(&e),
    };
    s.o("the_terms", json!([gtt(p3, "category"), gtt(p2, "post_tag"), gtt(p1, "nope")]));
    let pc: Vec<Value> = terms::wp_get_post_categories(ctx, p2, &json!({})).unwrap().unwrap().ids().into_iter().map(|i| s.t(i)).collect();
    s.o(
        "post_terms",
        json!([terms::wp_get_post_terms(ctx, p1, "post_tag", &json!({"fields": "names"})).unwrap().unwrap().to_value(), pc]),
    );
    let tq = |args: Value| -> Value {
        let f = args.get("fields").and_then(Value::as_str).unwrap_or("all").to_string();
        match terms::query::get_terms(ctx, &args).unwrap() {
            Err(e) => err(&e),
            Ok(TermsResult::Terms(t)) => Value::Array(t.iter().map(|x| s.t(x.term_id)).collect()),
            Ok(TermsResult::Ids(i)) => {
                Value::Array(i.iter().map(|x| if f == "tt_ids" { json!("tt") } else { s.t(*x) }).collect())
            }
            Ok(TermsResult::Strings(v)) => json!(v),
            Ok(TermsResult::IdMap(m)) => Value::Array(
                m.iter()
                    .map(|(k, v)| json!([s.t(*k), if f == "id=>parent" { s.t(rf_core::php::value_intval(v) as u64) } else { v.clone() }]))
                    .collect(),
            ),
            Ok(TermsResult::Count(n)) => json!(n.to_string()),
        }
    };
    s.o("tq1", tq(json!({"taxonomy": "category", "hide_empty": false, "orderby": "name"})));
    s.o("tq2", tq(json!({"taxonomy": "category", "hide_empty": true, "orderby": "name"})));
    s.o("tq3", tq(json!({"taxonomy": "category", "hide_empty": true, "hierarchical": true, "orderby": "name"})));
    s.o("tq4", tq(json!({"taxonomy": "category", "hide_empty": false, "childless": true, "orderby": "name"})));
    s.o("tq5", tq(json!({"taxonomy": "category", "hide_empty": false, "exclude_tree": [apple], "orderby": "name"})));
    s.o("tq6", tq(json!({"taxonomy": "category", "hide_empty": false, "parent": fruit, "orderby": "name"})));
    s.o("tq7", tq(json!({"taxonomy": "category", "hide_empty": false, "fields": "id=>parent", "orderby": "term_id"})));
    s.o("tq8", tq(json!({"taxonomy": "category", "hide_empty": false, "fields": "id=>slug", "orderby": "slug", "order": "DESC"})));
    s.o("tq9", tq(json!({"taxonomy": "post_tag", "hide_empty": false, "fields": "slugs", "orderby": "count", "order": "DESC", "number": 2})));
    s.o("tq10", tq(json!({"taxonomy": "category", "hide_empty": false, "include": [gala, fruit, apple], "orderby": "include"})));
    s.o("tq11", tq(json!({"taxonomy": "category", "hide_empty": false, "exclude": [gala, 1], "orderby": "name"})));
    s.o("tq12", tq(json!({"taxonomy": "category", "hide_empty": false, "description__like": "ree"})));
    s.o("tq13", tq(json!({"taxonomy": "category", "hide_empty": false, "name": ["Apple", "Gala"], "orderby": "term_id"})));
    s.o("tq14", tq(json!({"taxonomy": "category", "hide_empty": false, "child_of": fruit, "hierarchical": false, "orderby": "name"})));
    s.o("tq15", tq(json!({"taxonomy": "category", "pad_counts": true, "orderby": "name", "fields": "all"})));
    let pc = terms::query::get_terms(ctx, &json!({"taxonomy": "category", "pad_counts": true, "orderby": "name", "hide_empty": false}))
        .unwrap()
        .unwrap()
        .terms();
    s.o("tq15c", Value::Array(pc.iter().map(|x| json!([s.t(x.term_id), x.count])).collect()));
    s.o("tq16", tq(json!({"taxonomy": "post_tag", "object_ids": [p1, p3], "orderby": "name"})));
    s.o("tq17", tq(json!({"taxonomy": "category", "hide_empty": false, "fields": "tt_ids", "orderby": "none"})));
    s.o("tq18", tq(json!({"taxonomy": "category", "hide_empty": false, "get": "all", "parent": fruit})));
    s.o("tq19", tq(json!({"taxonomy": ["category", "post_tag"], "hide_empty": false, "search": "re", "orderby": "name"})));
    s.o("tq20", tq(json!({"taxonomy": "nope"})));
    s.o("tq21", tq(json!({"taxonomy": "category", "hide_empty": true, "number": 2, "orderby": "name"})));
    s.o("tq22", tq(json!({"taxonomy": "category", "hide_empty": true, "child_of": fruit, "orderby": "name"})));
    s.o("tq23", tq(json!({"taxonomy": "category", "hide_empty": false, "number": 2, "offset": 1, "hierarchical": true, "orderby": "name"})));
    s.o("tq24", tq(json!({"taxonomy": "category", "hide_empty": false, "parent": fruit, "pad_counts": true, "fields": "id=>name"})));
    s.o("tq25", tq(json!({"taxonomy": "category", "hide_empty": true, "child_of": fruit, "fields": "count"})));
    s.o("tq26", tq(json!({"taxonomy": "category", "hide_empty": false, "childless": true, "child_of": fruit, "fields": "names"})));
    let ct = |a: Value| terms::wp_count_terms(ctx, &a).unwrap().unwrap().to_string();
    s.o(
        "count_terms",
        json!([ct(json!({"taxonomy": "category", "hide_empty": false})), ct(json!({"taxonomy": "post_tag"})), ct(json!({"taxonomy": "category"}))]),
    );
    let cats = terms::get_categories(ctx, &json!({"hide_empty": false, "parent": fruit})).unwrap();
    s.o("get_categories", Value::Array(cats.iter().map(|c| json!([c.name, true, c.count, c.name])).collect()));
    let tags = terms::get_tags(ctx, &json!({"orderby": "name"})).unwrap();
    s.o("get_tags", Value::Array(tags.iter().map(|c| json!(c.name)).collect()));
    // term meta
    terms::add_term_meta(ctx, apple, "color", json!("red"), false).unwrap().unwrap();
    terms::add_term_meta(ctx, apple, "color", json!("green"), false).unwrap().unwrap();
    terms::update_term_meta(ctx, gala, "color", json!("red"), &json!("")).unwrap().unwrap();
    let a = terms::get_term_meta(ctx, apple, "color", false).unwrap();
    let g = terms::get_term_meta(ctx, gala, "color", true).unwrap();
    let d = terms::delete_term_meta(ctx, apple, "color", &json!("red")).unwrap();
    let a2 = terms::get_term_meta(ctx, apple, "color", false).unwrap();
    let au = match terms::add_term_meta(ctx, gala, "color", json!("x"), true).unwrap() {
        Ok(Some(_)) => json!("id"),
        Ok(None) => json!(false),
        Err(e) => err(&e),
    };
    s.o("tmeta", json!([a, g, d, a2, au]));
    s.o(
        "tq_meta",
        tq(json!({"taxonomy": "category", "hide_empty": false, "meta_query": [{"key": "color", "value": ["red", "green"], "compare": "IN"}], "orderby": "name"})),
    );
    s.o("tq_meta2", tq(json!({"taxonomy": "category", "hide_empty": false, "meta_key": "color", "orderby": "meta_value", "order": "DESC"})));
    // delete
    let p4 = insert_post(ctx, s, "tp4", json!({"post_title": "tp4", "post_status": "publish", "post_category": [veg]}));
    let del = |id: u64, tax: &str, args: Value| match terms::wp_delete_term(ctx, id, tax, &args).unwrap() {
        Ok(b) => json!(b),
        Err(e) if e.get_error_code() == "rf_zero" => json!(0),
        Err(e) => err(&e),
    };
    let dd = del(1, "category", json!({}));
    s.o("del_default", if dd == json!(false) { json!(0) } else { dd });
    s.o("del_veg", del(veg, "category", json!({})));
    s.o("after_del", json!([s.tl(&ot(&[p4], &["category"], json!({})).terms()), get_t(ctx, 1).count]));
    s.o("del_apple", del(apple, "category", json!({})));
    s.o("after_del2", json!([s.t(get_t(ctx, gala).parent), s.tl(&ot(&[p2], &["category"], json!({})).terms()), get_t(ctx, gala).count]));
    s.o("del_missing", del(999999, "category", json!({})));
    s.o("del_force", del(fruit, "category", json!({"default": gala, "force_default": true})));
    s.o("after_del3", json!([s.tl(&ot(&[p1], &["category"], json!({})).terms())]));
    s.o("del_tag", del(red, "post_tag", json!({})));
    s.o(
        "after_del4",
        json!([s.tl(&ot(&[p1], &["post_tag"], json!({"orderby": "name"})).terms()),
            terms::get_term(ctx, red, "").unwrap().map(|_| json!("term")).unwrap_or(Value::Null)]),
    );
}

fn count_value(m: &IndexMap<String, i64>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
}

fn comments_part(ctx: &Ctx, s: &S) {
    update_option(ctx, "comment_previously_approved", json!("0"), None).unwrap();
    let john = users::get_user_by(ctx, "login", "john").unwrap().unwrap().id;
    let bob = users::get_user_by(ctx, "login", "bob").unwrap().unwrap().id;
    let cpost = insert_post(ctx, s, "cpost", json!({"post_title": "cpost", "post_status": "publish", "post_author": john}));
    let base = json!({"comment_post_ID": cpost, "comment_author_IP": "127.0.0.1", "comment_agent": "UA", "comment_type": "comment",
        "comment_parent": 0, "user_id": 0});
    let ins = |label: &str, extra: Value| -> u64 {
        let mut d = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            d[k] = v.clone();
        }
        let id = comments::wp_insert_comment(ctx, &d).unwrap();
        s.lab("c", id, label)
    };
    let mk = |a: &str, e: &str, c: &str, day: u32, appr: i64| {
        json!({"comment_author": a, "comment_author_email": e, "comment_content": c,
            "comment_date": format!("2024-01-0{day} 10:00:00"), "comment_date_gmt": format!("2024-01-0{day} 10:00:00"), "comment_approved": appr})
    };
    let ca = ins("ca", mk("Ann", "ann@example.com", "A1", 1, 1));
    let mut x = mk("Ben", "ben@example.com", "B1", 2, 1);
    x["comment_parent"] = json!(ca);
    let cb = ins("cb", x);
    let mut x = mk("Cat", "cat@example.com", "C1", 3, 1);
    x["comment_parent"] = json!(cb);
    let cc = ins("cc", x);
    let cd = ins("cd", mk("Dan", "dan@example.com", "D1", 4, 1));
    let ce = ins("ce", mk("Eve", "eve@example.com", "E1", 5, 0));
    let mut x = mk("Fay", "fay@example.com", "F1", 6, 1);
    x["comment_type"] = json!("pingback");
    let cf = ins("cf", x);
    let mut x = mk("Gus", "gus@example.com", "G1", 7, 1);
    x["user_id"] = json!(john);
    let cg = ins("cg", x);
    let pcount = || posts::get_post(ctx, cpost).unwrap().unwrap().comment_count.to_string();
    s.o(
        "ccount",
        json!([count_value(&comments::get_comment_count(ctx, cpost).unwrap()), comments::wp_count_comments(ctx, cpost).unwrap(), pcount()]),
    );
    let all_ids = [ca, cb, cc, cd, ce, cf, cg];
    let pages = |ids: &[u64], a: &Value| -> Value {
        Value::Array(
            ids.iter().map(|id| comments::get_page_of_comment(ctx, *id, a).unwrap().map(|n| json!(n)).unwrap_or(Value::Null)).collect(),
        )
    };
    for (i, a) in [json!({"per_page": 2}), json!({"per_page": 2, "type": "comment"}), json!({"per_page": 1, "max_depth": 1}),
        json!({"per_page": 3, "type": "pings"}), json!({})]
    .iter()
    .enumerate()
    {
        s.o(&format!("page_of{i}"), pages(&all_ids, a));
    }
    update_option(ctx, "default_comments_page", json!("oldest"), None).unwrap();
    update_option(ctx, "comment_order", json!("desc"), None).unwrap();
    s.o("page_of_desc", pages(&[ca, cd, cg], &json!({"per_page": 1})));
    update_option(ctx, "default_comments_page", json!("newest"), None).unwrap();
    update_option(ctx, "comment_order", json!("asc"), None).unwrap();
    let all = comments::get_comments(ctx, &json!({"post_id": cpost, "status": "approve", "order": "ASC"})).unwrap().comments();
    s.o(
        "pages_count",
        json!([comments::get_comment_pages_count(ctx, &all, Some(2), Some(true)),
            comments::get_comment_pages_count(ctx, &all, Some(2), Some(false)),
            comments::get_comment_pages_count(ctx, &all, Some(0), Some(false)),
            comments::get_comment_pages_count(ctx, &[], Some(5), Some(false))]),
    );
    let sep = comments::separate_comments(&all);
    s.o("separate", Value::Object(sep.iter().map(|(k, v)| (k.clone(), s.cl(v))).collect()));
    let cq = |args: Value| -> Value {
        let mut q = CommentQuery::new();
        let r = q.query(ctx, &args).unwrap();
        let list = match &r {
            CommentsResult::Count(n) => json!(n),
            CommentsResult::Ids(i) => Value::Array(i.iter().map(|x| s.c(*x)).collect()),
            other => Value::Array(
                match other {
                    CommentsResult::Threaded(t) => t.iter().map(|tc| tc.comment.clone()).collect::<Vec<_>>(),
                    o => o.comments(),
                }
                .iter()
                    .map(|c| {
                        let n = comments::comment_get_children(ctx, c, &json!({"format": "flat", "status": "all"})).unwrap().comments().len();
                        json!(format!("{}:{}", s.c(c.comment_id).as_str().unwrap(), n))
                    })
                    .collect(),
            ),
        };
        json!([list, q.found_comments, q.max_num_pages])
    };
    s.o("cq1", cq(json!({"post_id": cpost, "hierarchical": "threaded", "orderby": "comment_date_gmt", "order": "ASC"})));
    s.o("cq2", cq(json!({"post_id": cpost, "hierarchical": "flat", "orderby": "comment_date_gmt", "order": "ASC"})));
    s.o("cq3", cq(json!({"post_id": cpost, "parent__in": [ca, cb], "orderby": "comment_ID", "order": "ASC"})));
    s.o("cq4", cq(json!({"post_id": cpost, "status": "all", "number": 2, "offset": 1, "orderby": "comment_date_gmt", "order": "ASC"})));
    s.o("cq5", cq(json!({"post_id": cpost, "author__in": [john]})));
    s.o("cq6", cq(json!({"post_id": cpost, "type__in": ["pingback", "comment"], "parent": 0, "orderby": "comment_ID", "order": "ASC"})));
    s.o("cq7", cq(json!({"post__in": [cpost, 1], "status": "hold"})));
    s.o("cq8", cq(json!({"post_id": cpost, "number": 2, "paged": 2, "orderby": "comment_ID", "order": "ASC", "hierarchical": "threaded"})));
    s.o("cq9", cq(json!({"post_id": cpost, "count": true, "status": "all"})));
    s.o("cq10", cq(json!({"post_id": cpost, "search": "ben@", "status": "all"})));
    s.o("cq11", cq(json!({"post_author": john, "orderby": "comment_ID", "order": "ASC", "fields": "ids"})));
    s.o("cq12", cq(json!({"post_id": cpost, "comment__not_in": [ca, cb], "author_url": "", "orderby": "comment_ID", "order": "ASC"})));
    s.o("cq13", cq(json!({"post_id": cpost, "include_unapproved": ["eve@example.com"], "orderby": "comment_ID", "order": "ASC"})));
    s.o(
        "cq14",
        cq(json!({"post_id": cpost, "date_query": [{"after": "2024-01-03", "before": {"year": 2024, "month": 1, "day": 6}, "inclusive": true}],
            "orderby": "comment_ID", "order": "ASC"})),
    );
    s.o("cq15", cq(json!({"post_id": cpost, "author_email": "ann@example.com", "status": "approve"})));
    s.o("cq17", cq(json!({"post_id": cpost, "hierarchical": "threaded", "number": 1, "orderby": "comment_ID", "order": "ASC", "status": "approve"})));
    s.o(
        "cq18",
        cq(json!({"post_id": cpost, "hierarchical": "flat", "number": 2, "paged": 2, "orderby": "comment_ID", "order": "ASC", "no_found_rows": false})),
    );
    s.o("cq19", cq(json!({"post_id": cpost, "parent": ca, "hierarchical": "threaded"})));
    s.o(
        "cq16",
        cq(json!({"post_id": cpost, "meta_query": [{"key": "nokey", "compare": "NOT EXISTS"}], "number": 1, "orderby": "comment_ID", "order": "ASC"})),
    );
    let st = |id: u64| comments::wp_get_comment_status(ctx, id).unwrap().map(|x| json!(x)).unwrap_or(json!(false));
    s.o("status", json!([st(ca), st(ce), st(999999)]));
    let a = comments::wp_set_comment_status(ctx, ce, "approve", false).unwrap().unwrap();
    let a_st = st(ce);
    let a_cnt = pcount();
    let bogus = res(comments::wp_set_comment_status(ctx, ce, "bogus", true).unwrap());
    let h = comments::wp_set_comment_status(ctx, ce, "hold", false).unwrap().unwrap();
    s.o("set_status", json!([a, a_st, a_cnt, bogus, h, pcount()]));
    let cm = |id: u64| comments::get_comment_meta(ctx, id, "_wp_trash_meta_status", true).unwrap();
    let sp = comments::wp_spam_comment(ctx, cd).unwrap();
    let v = json!([sp, st(cd), cm(cd), pcount()]);
    let us = comments::wp_unspam_comment(ctx, cd).unwrap();
    let mut v = v.as_array().unwrap().clone();
    v.extend([json!(us), st(cd), cm(cd)]);
    s.o("spam", Value::Array(v));
    let tr = comments::wp_trash_comment(ctx, cb).unwrap();
    let tr_st = st(cb);
    let par = comments::get_comment(ctx, cc).unwrap().unwrap().comment_parent == cb;
    let ut = comments::wp_untrash_comment(ctx, cb).unwrap();
    s.o("trash", json!([tr, tr_st, par, ut, st(cb)]));
    let upd = |v: Value, wp_error: bool| match comments::wp_update_comment(ctx, &v, wp_error).unwrap() {
        Ok(n) => json!(n),
        Err(e) if e.get_error_code().is_empty() => json!(false),
        Err(e) => err(&e),
    };
    s.o(
        "upd_err",
        json!([upd(json!({"comment_ID": 999999, "comment_content": "x"}), true), upd(json!({"comment_ID": cd, "comment_post_ID": 999999}), true),
            upd(json!({"comment_ID": cd, "comment_date": "2024-13-45 99:00:00"}), true), upd(json!({"comment_ID": cd, "comment_content": "D1"}), false)]),
    );
    let r = upd(json!({"comment_ID": cd, "comment_content": "D2", "comment_author_url": "http://dan.example"}), false);
    let c = comments::get_comment(ctx, cd).unwrap().unwrap();
    s.o("upd_ok", json!([r, c.comment_content, c.comment_author_url]));
    let d = comments::wp_delete_comment(ctx, cb, true).unwrap();
    s.o(
        "delete_parent",
        json!([d, s.c(comments::get_comment(ctx, cc).unwrap().unwrap().comment_parent),
            comments::get_comment(ctx, cb).unwrap().map(|_| json!("c")).unwrap_or(Value::Null), pcount()]),
    );
    let d1 = comments::wp_delete_comment(ctx, cd, false).unwrap();
    let d1s = st(cd);
    let d2 = comments::wp_delete_comment(ctx, cd, false).unwrap();
    s.o("delete_trash", json!([d1, d1s, d2, comments::get_comment(ctx, cd).unwrap().map(|_| json!("c")).unwrap_or(Value::Null)]));
    s.o(
        "ccount2",
        json!([count_value(&comments::get_comment_count(ctx, cpost).unwrap()), comments::wp_count_comments(ctx, cpost).unwrap(),
            comments::wp_count_comments(ctx, 0).unwrap()]),
    );
    update_option(ctx, "moderation_keys", json!("viagra\nbadword"), None).unwrap();
    update_option(ctx, "disallowed_keys", json!("evilword\n10.0.0."), None).unwrap();
    let chk = |a: &str, e: &str, u: &str, c: &str| comments::check_comment(ctx, a, e, u, c, "127.0.0.1", "UA", "comment").unwrap();
    s.o(
        "check_comment",
        json!([
            chk("Ann", "ann@example.com", "", "Hello"),
            chk("Ann", "ann@example.com", "", "Buy VIAGRA now"),
            chk("Ann", "ann@example.com", "", "a <a href=\"x\">1</a> <a href=\"y\">2</a>"),
            chk("Ann", "ann@example.com", "http://badword.com", "x"),
            chk("Ann", "new@example.com", "", "Hello"),
            comments::wp_check_comment_disallowed_list(ctx, "Ann", "a@b.c", "", "xx EVILWORD yy", "1.1.1.1", "UA"),
            comments::wp_check_comment_disallowed_list(ctx, "Ann", "a@b.c", "", "clean", "10.0.0.5", "UA"),
            comments::wp_check_comment_disallowed_list(ctx, "Ann", "a@b.c", "", "clean", "1.1.1.1", "UA")
        ]),
    );
    update_option(ctx, "comment_previously_approved", json!("1"), None).unwrap();
    let now_gmt = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let new = |label: &str, d: Value| -> Value {
        let mut data = json!({"comment_post_ID": cpost, "comment_author": "Zed", "comment_author_email": "zed@example.com",
            "comment_author_url": "", "comment_content": "Hello", "comment_type": "", "comment_parent": 0, "user_id": 0,
            "comment_author_IP": "127.0.0.1", "comment_agent": "UA", "comment_date": "2024-02-01 10:00:00",
            "comment_date_gmt": "2024-02-01 10:00:00"});
        for (k, v) in d.as_object().unwrap() {
            data[k] = v.clone();
        }
        match comments::wp_new_comment(ctx, &data, true) {
            Ok(Ok(id)) => {
                s.lab("c", id, label);
                let c = comments::get_comment(ctx, id).unwrap().unwrap();
                let content = if c.comment_content.len() > 100 { json!(c.comment_content.len()) } else { json!(c.comment_content) };
                json!([c.comment_approved, c.comment_type, c.comment_author, content, c.comment_date, c.comment_karma.to_string()])
            }
            Ok(Err(e)) => err(&e),
            Err(e) => json!(["RFERR", e.to_string()]),
        }
    };
    s.o("new1", new("n1", json!({})));
    s.o("new_dup", new("n_dup", json!({})));
    s.o("new_mod", new("n2", json!({"comment_content": "please badword here", "comment_author_email": "ann@example.com"})));
    s.o("new_spam", new("n3", json!({"comment_content": "evilword"})));
    s.o(
        "new_prev",
        new("n4", json!({"comment_content": "Hi again", "comment_author_email": "ann@example.com", "comment_author": "Ann", "comment_date_gmt": "2024-02-01 10:05:00"})),
    );
    s.o(
        "new_user",
        new("n5", json!({"comment_content": "From john", "user_id": john, "comment_author": "john", "comment_date_gmt": "2024-02-01 10:10:00"})),
    );
    s.o("new_long", new("n6", json!({"comment_content": "x".repeat(65530)})));
    s.o(
        "new_flood",
        new("n7", json!({"comment_content": "Flood?", "comment_date_gmt": now_gmt, "comment_author_email": "ann@example.com", "comment_author": "Ann"})),
    );
    s.o(
        "new_flood2",
        new("n8", json!({"comment_content": "Flood again", "comment_date_gmt": now_gmt, "comment_author_email": "ann@example.com", "comment_author": "Ann"})),
    );
    let ap: Vec<Value> = comments::get_approved_comments(ctx, cpost, &json!({})).unwrap().ids().into_iter().map(|i| s.c(i)).collect();
    s.o("approved", json!(ap));
    s.o("commenter", comments::wp_get_current_commenter(ctx));
    s.o(
        "open",
        json!([comments::comments_open(ctx, cpost).unwrap(), comments::pings_open(ctx, cpost).unwrap(),
            comments::comments_open(ctx, 999999).unwrap(), comments::comments_open(ctx, 2).unwrap()]),
    );
    update_option(ctx, "close_comments_for_old_posts", json!(1), None).unwrap();
    update_option(ctx, "close_comments_days_old", json!(1), None).unwrap();
    let old = insert_post(ctx, s, "old", json!({"post_title": "old", "post_status": "publish", "post_date": "2001-01-01 00:00:00"}));
    s.o(
        "open_old",
        json!([comments::comments_open(ctx, old).unwrap(), comments::pings_open(ctx, old).unwrap(), comments::comments_open(ctx, cpost).unwrap(),
            comments::get_default_comment_status(ctx, "post", "comment"), comments::get_default_comment_status(ctx, "page", "comment"),
            comments::get_default_comment_status(ctx, "post", "pingback")]),
    );
    update_option(ctx, "close_comments_for_old_posts", json!(0), None).unwrap();
    users::wp_set_current_user(ctx, 0);
    let fl = |c: &str| -> Value {
        let d = json!({"comment_post_ID": cpost, "comment_author": "Flo", "comment_author_email": "flo@example.com", "comment_author_url": "",
            "comment_content": c, "comment_type": "", "comment_parent": 0, "user_id": 0, "comment_author_IP": "10.9.8.7", "comment_agent": "UA"});
        match comments::wp_new_comment(ctx, &d, true).unwrap() {
            Ok(id) => json!(comments::get_comment(ctx, id).unwrap().unwrap().comment_approved),
            Err(e) => json!([e.get_error_code(), e.get_error_message(), e.get_error_data(None)]),
        }
    };
    s.o("flood", json!([fl("first flood"), fl("second flood")]));
    let handle: Vec<Value> = [
        json!({"comment_post_ID": cpost, "author": "X", "email": "bad", "comment": "hi"}),
        json!({"comment_post_ID": cpost, "author": "X", "email": "x@example.com", "comment": ""}),
        json!({"comment_post_ID": cpost, "author": "a".repeat(250), "email": "x@example.com", "comment": "hi"}),
        json!({"comment_post_ID": cpost, "author": "X", "email": "x@example.com", "comment": "hi", "comment_parent": ce}),
        json!({"comment_post_ID": 999999, "author": "X", "email": "x@example.com", "comment": "hi"}),
        json!({"comment_post_ID": 3, "author": "X", "email": "x@example.com", "comment": "hi"}),
    ]
    .iter()
    .map(|d| match comments::wp_handle_comment_submission(ctx, d).unwrap() {
        Ok(c) => json!(c.comment_approved),
        Err(e) => json!([e.get_error_code(), e.get_error_message(), e.get_error_data(None)]),
    })
    .collect();
    s.o("handle", json!(handle));
    users::wp_set_current_user(ctx, 1);

    // caps on new objects
    let p2 = s.labels.borrow().iter().find(|(_, v)| *v == "tp2").map(|(k, _)| k[1..].parse::<u64>().unwrap()).unwrap();
    let p3 = s.labels.borrow().iter().find(|(_, v)| *v == "tp3").map(|(k, _)| k[1..].parse::<u64>().unwrap()).unwrap();
    let gala = terms::get_term_by(ctx, "slug", &json!("gala"), "category").unwrap().unwrap().term_id;
    let mut out = Vec::new();
    for (who, uid) in [("john", john), ("bob", bob), ("admin", 1), ("anon", 0)] {
        let cases: Vec<(&str, Vec<Value>)> = vec![
            ("edit_post", vec![json!(p2)]),
            ("delete_post", vec![json!(p2)]),
            ("read_post", vec![json!(p2)]),
            ("edit_post", vec![json!(p3)]),
            ("publish_post", vec![json!(p3)]),
            ("edit_comment", vec![json!(cg)]),
            ("edit_comment", vec![json!(ca)]),
            ("edit_term", vec![json!(gala)]),
            ("delete_term", vec![json!(1)]),
            ("assign_term", vec![json!(gala)]),
            ("edit_user", vec![json!(bob)]),
            ("promote_user", vec![json!(bob)]),
            ("remove_user", vec![json!(uid)]),
            ("edit_user_meta", vec![json!(bob), json!("description")]),
            ("edit_term_meta", vec![json!(gala), json!("color")]),
            ("edit_comment_meta", vec![json!(ca), json!("k")]),
            ("edit_post_meta", vec![json!(p3), json!("_edit_lock")]),
            ("edit_others_posts", vec![]),
            ("edit_blocks", vec![]),
            ("read_private_blocks", vec![]),
            ("edit_block_binding", vec![json!({"name": "core/edit-site"})]),
        ];
        for (cap, args) in cases {
            let mm = capabilities::map_meta_cap(ctx, cap, uid, &args);
            let can = capabilities::user_can(ctx, uid, cap, &args);
            out.push(json!([who, cap, mm, can]));
        }
    }
    s.o("caps", Value::Array(out));
    s.o(
        "super",
        json!([capabilities::is_super_admin(ctx, 1), capabilities::is_super_admin(ctx, john), capabilities::is_super_admin(ctx, 0),
            users::get_super_admins(ctx)]),
    );
    s.o(
        "author_can",
        json!([capabilities::author_can(ctx, p3, "edit_post", &[json!(p3)]), capabilities::author_can(ctx, cpost, "edit_others_posts", &[]),
            capabilities::author_can(ctx, 999999, "read", &[])]),
    );
    let _ = cc;
}
