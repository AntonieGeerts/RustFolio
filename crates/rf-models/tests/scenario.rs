//! End-to-end content scenario compared line by line with the reference WordPress.
//!
//! `tests/fixtures/scenario.php` was run in the reference install (`WP_USER=1 wp-php -`,
//! inside a rolled-back transaction) and its output saved as
//! `tests/fixtures/scenario_expected.txt`. This test performs the same operations on a
//! fresh copy of the reference database and prints the same normalized lines (ids are
//! replaced by labels, "today" dates by `NOW`). Needs the dev MySQL; skipped otherwise.

use indexmap::IndexMap;
use rf_core::testing::{REFERENCE_DB, test_builder, test_config};
use rf_core::{App, Ctx, Value, json};
use rf_models::attachments::{self, ImageSize};
use rf_models::meta;
use rf_models::post_types;
use rf_models::posts;
use rf_models::revisions;
use rf_models::types::{Taxonomy, TaxonomyRegistry};
use std::cell::RefCell;
use std::sync::Arc;

fn db_available() -> bool {
    rf_core::db::Db::connect(&test_config(REFERENCE_DB)).is_ok()
}

fn app(name: &str) -> Arc<App> {
    let mut b = test_builder(&format!("rf_test_models_content_{name}"));
    rf_models::register(&mut b);
    let reg = b.registry::<TaxonomyRegistry>();
    for (name, hier) in [("category", true), ("post_tag", false), ("post_format", false)] {
        reg.taxonomies.entry(name.to_string()).or_insert_with(|| Taxonomy {
            name: name.into(),
            hierarchical: hier,
            object_type: vec!["post".into()],
            ..Default::default()
        });
    }
    b.build()
}

struct S<'a> {
    ctx: &'a Ctx,
    labels: RefCell<IndexMap<u64, String>>,
    out: RefCell<Vec<String>>,
}

impl S<'_> {
    fn nm(&self, id: u64) -> String {
        if let Some(l) = self.labels.borrow().get(&id) {
            return l.clone();
        }
        match posts::get_post(self.ctx, id).unwrap() {
            Some(p) => format!("x:{}", p.post_name),
            None => format!("missing:{id}"),
        }
    }
    fn names(&self, ids: impl IntoIterator<Item = u64>) -> Value {
        json!(ids.into_iter().map(|i| self.nm(i)).collect::<Vec<_>>())
    }
    fn o(&self, k: &str, v: Value) {
        self.out.borrow_mut().push(serde_json::to_string(&json!([k, v])).unwrap());
    }
    fn ins(&self, label: &str, arr: Value) -> u64 {
        match posts::wp_insert_post(self.ctx, &arr, true).unwrap() {
            Ok(id) => {
                self.labels.borrow_mut().insert(id, label.to_string());
                id
            }
            Err(e) => {
                self.o(&format!("err:{label}"), json!(e.get_error_code()));
                0
            }
        }
    }
    fn post(&self, id: u64) -> rf_models::types::Post {
        posts::get_post(self.ctx, id).unwrap().unwrap()
    }
    fn pages(&self, args: Value) -> Value {
        match posts::get_pages(self.ctx, &args).unwrap() {
            Some(p) => self.names(p.iter().map(|p| p.id)),
            None => json!(false),
        }
    }
    fn mine(&self, args: Value) -> Vec<u64> {
        let labels = self.labels.borrow().clone();
        posts::get_pages(self.ctx, &args).unwrap().unwrap().iter().map(|p| p.id).filter(|i| labels.contains_key(i)).collect()
    }
}

fn nd(ctx: &Ctx, d: &str) -> String {
    let today = posts::time::current_time_mysql(ctx, false);
    let today_gmt = posts::time::current_time_mysql(ctx, true);
    if d.get(..10) == today.get(..10) || d.get(..10) == today_gmt.get(..10) { "NOW".into() } else { d.into() }
}

fn t(v: Option<u64>) -> Value {
    match v {
        Some(n) if n > 1 => json!("ID"),
        Some(n) => json!(n),
        None => json!(false),
    }
}

fn delta(a: &Value, b: &Value) -> Value {
    let mut r = serde_json::Map::new();
    for (k, v) in b.as_object().unwrap() {
        let before = a.get(k).map(rf_core::php::value_intval).unwrap_or(0);
        r.insert(k.clone(), json!(rf_core::php::value_intval(v) - before));
    }
    Value::Object(r)
}

#[test]
fn scenario_matches_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let app = app("scenario");
    let ctx = Ctx::cli(app);
    ctx.set_current_user_id(1);
    let s = S { ctx: &ctx, labels: RefCell::new(IndexMap::new()), out: RefCell::new(Vec::new()) };
    let ctx = &ctx;
    let base_page = posts::wp_count_posts(ctx, "page", "").unwrap();
    let base_att = posts::wp_count_attachments(ctx, &[]).unwrap();

    let top = s.ins("top", json!({"post_title":"Top","post_type":"page","post_status":"publish"}));
    let a = s.ins("a", json!({"post_title":"Alpha","post_type":"page","post_status":"publish","post_parent":top,"menu_order":2}));
    let b = s.ins("b", json!({"post_title":"Beta","post_type":"page","post_status":"publish","post_parent":top,"menu_order":1}));
    let c = s.ins("c", json!({"post_title":"Gamma","post_type":"page","post_status":"publish","post_parent":a}));
    let _d = s.ins("d", json!({"post_title":"Alpha","post_type":"page","post_status":"publish","post_parent":b}));
    let e = s.ins("e", json!({"post_title":"Alpha","post_type":"page","post_status":"publish","post_parent":top}));
    s.ins("f", json!({"post_title":"2","post_type":"page","post_status":"publish"}));
    s.ins("g", json!({"post_title":"page3","post_type":"page","post_status":"publish"}));
    s.ins("h", json!({"post_title":"Embed","post_type":"page","post_status":"private"}));
    let dr = s.ins("dr", json!({"post_title":"Drafty","post_type":"page","post_status":"draft","post_parent":top}));
    s.ins("pe", json!({"post_title":"Pend","post_type":"page","post_status":"pending","post_name":"Pending Slug"}));
    let labels = s.labels.borrow().clone();
    for (id, lab) in &labels {
        let p = s.post(*id);
        let home = rf_core::links::home_url(ctx, &format!("/?page_id={id}"));
        s.o(
            &format!("slug:{lab}"),
            json!([p.post_name, s.nm(p.post_parent), p.menu_order, p.post_status, p.comment_status, p.ping_status, p.guid == home]),
        );
    }
    s.o("gp:default", s.names(s.mine(json!({}))));
    s.o("gp:child_of", s.pages(json!({"child_of": top})));
    s.o("gp:parent", s.pages(json!({"parent": top})));
    s.o("gp:parent_hier0", s.pages(json!({"parent": top, "hierarchical": 0, "sort_column": "menu_order"})));
    s.o("gp:child_of_menu", s.pages(json!({"child_of": top, "sort_column": "menu_order,post_title"})));
    s.o("gp:exclude_tree", s.pages(json!({"child_of": top, "exclude_tree": a})));
    s.o("gp:exclude", s.pages(json!({"child_of": top, "exclude": b.to_string()})));
    s.o("gp:desc", s.names(s.mine(json!({"hierarchical": 0, "sort_column": "post_name", "sort_order": "DESC"}))));
    s.o("gp:include", s.pages(json!({"include": format!("{c},{a}"), "child_of": top})));
    s.o("gp:number", s.pages(json!({"child_of": top, "hierarchical": 0, "number": 2, "offset": 1})));
    s.o("gp:status", s.pages(json!({"child_of": top, "post_status": "publish,draft"})));
    s.o("gp:badstatus", s.pages(json!({"post_status": "nope"})));
    s.o("gp:badtype", s.pages(json!({"post_type": "post"})));
    s.o("gp:parent_arr", s.pages(json!({"parent": [a, b]})));
    s.o("gp:authors", json!(s.mine(json!({"authors": "admin"})).len()));
    for path in ["top/alpha/gamma", "top/alpha", "alpha", "top/beta/alpha", "/top/alpha-2/", "TOP/Alpha", "top/beta/alpha/x"] {
        let p = posts::get_page_by_path(ctx, path, &["page"]).unwrap();
        s.o(&format!("path:{path}"), p.map(|p| json!(s.nm(p.id))).unwrap_or(Value::Null));
    }
    s.o("anc", s.names(posts::get_post_ancestors(ctx, c).unwrap()));
    s.o("uri", json!(posts::get_page_uri(ctx, c).unwrap()));
    // post_date ties (same second) make the default DESC order unstable: compare sorted.
    let mut ch: Vec<String> = posts::get_children(ctx, &json!({"post_parent": top})).unwrap().keys().map(|&i| s.nm(i)).collect();
    ch.sort();
    s.o("children", json!(ch));
    s.o(
        "children_page",
        s.names(
            posts::get_children(
                ctx,
                &json!({"post_parent": top, "post_type": "page", "post_status": "publish", "orderby": "menu_order", "order": "ASC"}),
            )
            .unwrap()
            .keys()
            .copied(),
        ),
    );
    // Trash / untrash.
    posts::wp_trash_post(ctx, a).unwrap();
    s.o(
        "trash",
        json!([
            s.post(a).post_name,
            posts::get_post_status(ctx, a).unwrap(),
            meta::get_post_meta(ctx, a, "_wp_trash_meta_status", true).unwrap(),
            meta::get_post_meta(ctx, a, "_wp_desired_post_slug", true).unwrap()
        ]),
    );
    let a2 = s.ins("a2", json!({"post_title":"Alpha","post_type":"page","post_status":"publish","post_parent":top}));
    s.o("a2", json!(s.post(a2).post_name));
    posts::wp_untrash_post(ctx, a).unwrap();
    s.o(
        "untrash",
        json!([
            s.post(a).post_name,
            posts::get_post_status(ctx, a).unwrap(),
            meta::metadata_exists(ctx, "post", a, "_wp_desired_post_slug").unwrap()
        ]),
    );
    posts::wp_update_post(ctx, &json!({"ID": a, "post_status": "publish"}), true).unwrap().unwrap();
    s.o("republish", json!(s.post(a).post_name));
    posts::wp_trash_post(ctx, a2).unwrap();
    s.o("trash2", json!(s.post(a2).post_name));
    posts::wp_delete_post(ctx, top, true).unwrap();
    s.o(
        "after_delete",
        s.names([s.post(b).post_parent, s.post(e).post_parent, s.post(c).post_parent, s.post(dr).post_parent]),
    );
    posts::wp_update_post(ctx, &json!({"ID": a, "post_parent": c}), true).unwrap().unwrap();
    s.o("loop", s.names([s.post(a).post_parent, s.post(c).post_parent]));
    // Posts & revisions.
    let p1 = s.ins("p1", json!({"post_title":"Hello there","post_content":"Body","post_status":"publish"}));
    posts::wp_update_post(ctx, &json!({"ID": p1, "post_content": "Body 2"}), true).unwrap().unwrap();
    posts::wp_update_post(ctx, &json!({"ID": p1, "post_content": "Body 2  "}), true).unwrap().unwrap();
    posts::wp_update_post(ctx, &json!({"ID": p1, "post_title": "Hello again"}), true).unwrap().unwrap();
    let revs = revisions::wp_get_post_revisions(ctx, p1, &json!({})).unwrap();
    let rl: Vec<Value> = revs
        .values()
        .map(|r| {
            json!([
                r.post_title,
                r.post_content,
                r.post_name.replace(&format!("{p1}-"), "P-"),
                r.post_status,
                r.post_parent == p1,
                nd(ctx, &r.post_date)
            ])
        })
        .collect();
    s.o("revs", json!([revs.len(), rl]));
    let ids: Vec<u64> = revs.keys().copied().collect();
    revisions::wp_restore_post_revision(ctx, *ids.last().unwrap(), None).unwrap();
    s.o(
        "restored",
        json!([s.post(p1).post_title, s.post(p1).post_content, revisions::wp_get_post_revisions(ctx, p1, &json!({})).unwrap().len()]),
    );
    let (latest, count) = revisions::wp_get_latest_revision_id_and_total_count(ctx, p1).unwrap().unwrap();
    s.o("latest", json!([count, latest == ids[0]]));
    s.o("slug_post", json!(s.post(p1).post_name));
    let p2 = s.ins("p2", json!({"post_title":"Hello there","post_status":"publish"}));
    let p3 = s.ins("p3", json!({"post_title":"2024","post_status":"publish"}));
    s.ins("p4", json!({"post_title":"feed","post_status":"future","post_date":"2099-01-01 10:00:00"}));
    let p5 = s.ins("p5", json!({"post_title":"Ünïcödé Tîtle & <b>bold</b>","post_status":"publish","post_excerpt":"x"}));
    s.ins("p6", json!({"post_title":"","post_content":"","post_excerpt":""}));
    s.ins("p7", json!({"post_title":"Priv","post_status":"private","post_password":"secret"}));
    s.ins("p8", json!({"post_title":"Pw","post_status":"publish","post_password":"secret","post_date":"2020-02-30 10:00:00"}));
    let p9 = s.ins("p9", json!({"post_title":"Date","post_status":"publish","post_date":"2020-02-03 10:00:00"}));
    s.ins("p10", json!({"post_title":"GMT","post_status":"draft","post_date_gmt":"2021-05-06 07:08:09"}));
    let labels = s.labels.borrow().clone();
    for lab in ["p2", "p3", "p4", "p5", "p7", "p9", "p10"] {
        let id = *labels.iter().find(|(_, l)| l.as_str() == lab).unwrap().0;
        let p = s.post(id);
        s.o(
            &format!("post:{lab}"),
            json!([p.post_name, p.post_status, nd(ctx, &p.post_date), nd(ctx, &p.post_date_gmt), p.post_password, p.post_title]),
        );
    }
    // Meta.
    let gm = |id: u64, k: &str, single: bool| meta::get_post_meta(ctx, id, k, single).unwrap();
    meta::add_post_meta(ctx, p2, "k", json!("v1"), false).unwrap();
    meta::add_post_meta(ctx, p2, "k", json!("v2"), false).unwrap();
    s.o("m1", json!([t(meta::add_post_meta(ctx, p2, "k", json!("v3"), true).unwrap()), gm(p2, "k", false), gm(p2, "k", true)]));
    s.o("m2", json!([meta::update_post_meta(ctx, p2, "k", json!("v9"), &json!("v2")).unwrap(), gm(p2, "k", false)]));
    let arr = json!({"a": 1, "b": [true, null, 1.5]});
    let m3a = meta::update_post_meta(ctx, p2, "arr", arr.clone(), &json!("")).unwrap();
    let m3b = gm(p2, "arr", true);
    let m3c = meta::update_post_meta(ctx, p2, "arr", arr.clone(), &json!("")).unwrap();
    s.o("m3", json!([if m3a { json!("ID") } else { json!(false) }, m3b, m3c]));
    let m4a = meta::update_post_meta(ctx, p2, "n", json!(5), &json!("")).unwrap();
    let m4b = meta::update_post_meta(ctx, p2, "n", json!(5), &json!("")).unwrap();
    let m4c = meta::update_post_meta(ctx, p2, "n", json!("5"), &json!("")).unwrap();
    s.o("m4", json!([if m4a { json!("ID") } else { json!(false) }, m4b, m4c, gm(p2, "n", true)]));
    let m5a = meta::delete_post_meta(ctx, p2, "k", &json!("v1")).unwrap();
    let m5b = gm(p2, "k", false);
    let m5c = meta::delete_post_meta(ctx, p2, "k", &json!("")).unwrap();
    let m5d = gm(p2, "k", false);
    let m5e = meta::delete_post_meta(ctx, p2, "k", &json!("")).unwrap();
    s.o("m5", json!([m5a, m5b, m5c, m5d, m5e]));
    s.o(
        "m6",
        json!([
            meta::metadata_exists(ctx, "post", p2, "arr").unwrap(),
            meta::metadata_exists(ctx, "post", p2, "zzz").unwrap(),
            gm(p2, "zzz", false),
            gm(p2, "zzz", true)
        ]),
    );
    s.o("m7", json!(meta::get_post_custom(ctx, p2).unwrap().keys().collect::<Vec<_>>()));
    s.o(
        "m8",
        json!([meta::get_post_custom_values(ctx, "n", p2).unwrap(), meta::get_post_custom_keys(ctx, p2).unwrap()]),
    );
    s.o(
        "m9",
        json!([
            meta::is_protected_meta(ctx, "_x", "post"),
            meta::is_protected_meta(ctx, " _x", "post"),
            meta::is_protected_meta(ctx, "\x01_x", "post"),
            meta::is_protected_meta(ctx, "é_x", "post"),
            meta::is_protected_meta(ctx, "x", "post")
        ]),
    );
    s.o(
        "m10",
        json!([
            t(meta::add_post_meta(ctx, p2, "0", json!("zero"), false).unwrap()),
            meta::update_post_meta(ctx, p2, "", json!(1), &json!("")).unwrap(),
            t(meta::add_post_meta(ctx, 0, "a", json!("b"), false).unwrap())
        ]),
    );
    let mid = meta::add_post_meta(ctx, p2, "bymid", json!("one"), false).unwrap().unwrap();
    let m11a = meta::update_metadata_by_mid(ctx, "post", mid, json!([1, 2]), None).unwrap();
    let m11b = meta::get_metadata_by_mid(ctx, "post", mid).unwrap().unwrap().meta_value;
    let m11c = meta::update_metadata_by_mid(ctx, "post", mid, json!([1, 2]), Some("renamed")).unwrap();
    let m11d = gm(p2, "renamed", true);
    let m11e = meta::delete_metadata_by_mid(ctx, "post", mid).unwrap();
    let m11f = meta::get_metadata_by_mid(ctx, "post", mid).unwrap().is_some();
    s.o("m11", json!([m11a, m11b, m11c, m11d, m11e, m11f]));
    // Sticky, formats.
    posts::stick_post(ctx, p2).unwrap();
    posts::stick_post(ctx, p2).unwrap();
    posts::stick_post(ctx, p3).unwrap();
    posts::unstick_post(ctx, p2).unwrap();
    s.o("sticky", json!([posts::is_sticky(ctx, p2), posts::is_sticky(ctx, p3)]));
    let fmt = |f: &str| matches!(posts::set_post_format(ctx, p2, f).unwrap(), Ok(true));
    let f1 = fmt("aside");
    let f2 = posts::get_post_format(ctx, p2).unwrap();
    let f3 = fmt("standard");
    let f4 = posts::get_post_format(ctx, p2).unwrap();
    let f5 = fmt("bogus");
    let f6 = posts::get_post_format(ctx, p2).unwrap();
    let fv = |f: Option<String>| f.map(Value::String).unwrap_or(json!(false));
    s.o("fmt", json!([f1, fv(f2), f3, fv(f4), f5, fv(f6)]));
    let pf = |f: &str, id: u64, c: &str| posts::get_post_field(ctx, f, id, c).unwrap();
    let anc: Vec<u64> = pf("ancestors", c, "raw").as_array().unwrap().iter().map(rf_core::php::absint).collect();
    s.o(
        "field",
        json!([
            pf("post_title", p5, "display"),
            pf("post_title", p5, "attribute"),
            pf("post_title", p5, "js"),
            pf("post_title", p5, "edit"),
            pf("post_parent", p5, "attribute"),
            pf("nope", p5, "display"),
            pf("n", p2, "display"),
            s.names(anc)
        ]),
    );
    s.o("count_page", delta(&base_page, &posts::wp_count_posts(ctx, "page", "").unwrap()));
    let deleted = posts::wp_delete_post(ctx, p9, false).unwrap();
    s.o(
        "trash_delete",
        json!([
            if deleted.is_some() { json!(posts::get_post_status(ctx, p9).unwrap()) } else { json!("no") },
            gm(p9, "_wp_trash_meta_status", true)
        ]),
    );
    // Attachments.
    let att = attachments::wp_insert_attachment(
        ctx,
        &json!({"post_title":"Pic","post_mime_type":"image/jpeg","post_status":"publish"}),
        Some("2024/01/pic.jpg"),
        p2,
        true,
    )
    .unwrap()
    .unwrap();
    s.labels.borrow_mut().insert(att, "att".into());
    attachments::wp_update_attachment_metadata(
        ctx,
        att,
        json!({"width":1200,"height":800,"file":"2024/01/pic.jpg","sizes":{
            "thumbnail":{"file":"pic-150x150.jpg","width":150,"height":150,"mime-type":"image/jpeg"},
            "medium":{"file":"pic-300x200.jpg","width":300,"height":200,"mime-type":"image/jpeg"},
            "large":{"file":"pic-1024x683.jpg","width":1024,"height":683,"mime-type":"image/jpeg"}}}),
    )
    .unwrap();
    let home = rf_core::links::home_url(ctx, "");
    let ap = s.post(att);
    s.o(
        "att",
        json!([
            ap.post_name,
            ap.post_status,
            ap.post_parent == p2,
            gm(att, "_wp_attached_file", true),
            attachments::wp_get_attachment_url(ctx, att).unwrap().unwrap().replace(&home, ""),
            ap.guid == rf_core::links::home_url(ctx, &format!("/?attachment_id={att}"))
        ]),
    );
    let sizes: Vec<(Value, ImageSize)> = vec![
        (json!("thumbnail"), ImageSize::Named("thumbnail".into())),
        (json!("medium"), ImageSize::Named("medium".into())),
        (json!("large"), ImageSize::Named("large".into())),
        (json!("full"), ImageSize::Named("full".into())),
        (json!([100, 100]), ImageSize::Dims(100, 100)),
        (json!([400, 300]), ImageSize::Dims(400, 300)),
        (json!([1100, 500]), ImageSize::Dims(1100, 500)),
        (json!("medium_large"), ImageSize::Named("medium_large".into())),
        (json!("bogus"), ImageSize::Named("bogus".into())),
    ];
    for (k, size) in sizes {
        let src = attachments::wp_get_attachment_image_src(ctx, att, &size).unwrap();
        let v = match src {
            Some((u, w, h, i)) => json!([u.replace(&home, ""), w, h, i]),
            None => json!(false),
        };
        s.o(&format!("src:{}", serde_json::to_string(&k).unwrap()), v);
    }
    s.o(
        "isimg",
        json!([
            attachments::wp_attachment_is_image(ctx, att).unwrap(),
            attachments::wp_attachment_is(ctx, "video", att).unwrap(),
            attachments::wp_attachment_is(ctx, "image", p2).unwrap()
        ]),
    );
    let th1 = attachments::set_post_thumbnail(ctx, p2, att).unwrap();
    let th2 = attachments::get_post_thumbnail_id(ctx, p2).unwrap() == Some(att as i64);
    let th3 = attachments::has_post_thumbnail(ctx, p2).unwrap();
    let th4 = attachments::delete_post_thumbnail(ctx, p2).unwrap();
    let th5 = attachments::has_post_thumbnail(ctx, p2).unwrap();
    s.o("thumb", json!([th1, th2, th3, th4, th5]));
    s.o("count_att", delta(&base_att, &posts::wp_count_attachments(ctx, &[]).unwrap()));
    let att2 = attachments::wp_insert_attachment(
        ctx,
        &json!({"post_title":"Pic","post_mime_type":"image/jpeg"}),
        Some("2024/01/pic.jpg"),
        0,
        true,
    )
    .unwrap()
    .unwrap();
    s.o("att2", json!(s.post(att2).post_name));
    let del = attachments::wp_delete_attachment(ctx, att, true).unwrap();
    s.o("att_del", json!([del.is_some(), posts::get_post(ctx, att).unwrap().map(|p| p.id)]));

    let got = s.out.borrow().join("\n");
    let expected = include_str!("fixtures/scenario_expected.txt").trim_end();
    if got != expected {
        let (g, e): (Vec<&str>, Vec<&str>) = (got.lines().collect(), expected.lines().collect());
        for i in 0..g.len().max(e.len()) {
            let (gl, el) = (g.get(i).copied().unwrap_or(""), e.get(i).copied().unwrap_or(""));
            if gl != el {
                eprintln!("line {}:\n  got:      {gl}\n  expected: {el}", i + 1);
            }
        }
        panic!("scenario output differs from the reference");
    }
}


fn names_map(v: Vec<String>) -> Value {
    if v.is_empty() {
        return json!([]);
    }
    Value::Object(v.into_iter().map(|n| (n.clone(), json!(n))).collect())
}

fn compare(got: &str, expected: &str) {
    let expected = expected.trim_end();
    if got != expected {
        let (g, e): (Vec<&str>, Vec<&str>) = (got.lines().collect(), expected.lines().collect());
        for i in 0..g.len().max(e.len()) {
            let (gl, el) = (g.get(i).copied().unwrap_or(""), e.get(i).copied().unwrap_or(""));
            if gl != el {
                eprintln!("line {}:\n  got:      {gl}\n  expected: {el}", i + 1);
            }
        }
        panic!("scenario output differs from the reference");
    }
}

#[test]
fn scenario2_matches_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    use std::sync::Mutex;
    let app = app("scenario2");
    let ctx = Ctx::cli(app);
    ctx.set_current_user_id(1);
    let hooks: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    for h in [
        "transition_post_status", "save_post", "wp_insert_post", "post_updated", "edit_post", "wp_after_insert_post",
        "publish_post", "draft_to_publish", "future_to_publish", "new_to_publish", "new_to_draft", "publish_page",
        "pre_post_update", "trashed_post", "untrashed_post", "wp_trash_post", "before_delete_post", "delete_post",
        "deleted_post", "after_delete_post", "added_post_meta", "deleted_post_meta", "wp_delete_post_revision",
        "_wp_put_post_revision", "clean_post_cache", "set_object_terms",
    ] {
        let hk = hooks.clone();
        let name = h.to_string();
        rf_core::hooks::add_action(&ctx, h, "scenario::record", 10, move |_, _| hk.lock().unwrap().push(name.clone()));
    }
    let hk = || {
        let mut h = hooks.lock().unwrap();
        let s = h.join(",");
        h.clear();
        s
    };
    let s = S { ctx: &ctx, labels: RefCell::new(IndexMap::new()), out: RefCell::new(Vec::new()) };
    let c = &ctx;
    let terms_of = |id: u64, tax: &str| -> Value {
        let db = c.db();
        let rows = db
            .get_results(
                &format!(
                    "SELECT t.name, t.slug, tt.count FROM {} t INNER JOIN {} tt ON t.term_id = tt.term_id INNER JOIN {} tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = ? AND tr.object_id = ? ORDER BY t.name ASC",
                    db.terms(),
                    db.term_taxonomy(),
                    db.term_relationships()
                ),
                (tax, id),
            )
            .unwrap();
        json!(rows.iter().map(|r| json!([r.s("name"), r.s("slug"), r.u64("count")])).collect::<Vec<_>>())
    };
    let c1 = s.ins("c1", json!({"post_title":"Cats","post_status":"publish","tags_input":",red,Blue,red,","post_category":[1]}));
    s.o("hooks:c1", json!(hk()));
    s.o("terms:c1", json!([terms_of(c1, "post_tag"), terms_of(c1, "category")]));
    let c2 = s.ins("c2", json!({"post_title":"Tax","post_status":"draft","tax_input":{"post_tag":["green","blue"]}}));
    s.o("hooks:c2", json!(hk()));
    s.o("terms:c2", json!([terms_of(c2, "post_tag"), terms_of(c2, "category")]));
    posts::wp_update_post(c, &json!({"ID": c2, "post_status": "publish", "tags_input": ["green"]}), true).unwrap().unwrap();
    s.o("hooks:c2u", json!(hk()));
    s.o("terms:c2u", json!([terms_of(c2, "post_tag"), terms_of(c2, "category")]));
    posts::wp_set_post_tags(c, c1, &json!("yellow"), true).unwrap();
    s.o("terms:c1add", terms_of(c1, "post_tag"));
    s.o("cats", json!(if posts::wp_set_post_categories(c, c1, &json!([]), false).unwrap() { "truthy" } else { "falsy" }));
    posts::wp_update_post(c, &json!({"ID": c1, "post_name": "kittens"}), true).unwrap().unwrap();
    s.o("oldslug", json!([s.post(c1).post_name, meta::get_post_meta(c, c1, "_wp_old_slug", false).unwrap()]));
    posts::wp_update_post(c, &json!({"ID": c1, "post_name": "cats"}), true).unwrap().unwrap();
    s.o("oldslug2", json!([s.post(c1).post_name, meta::get_post_meta(c, c1, "_wp_old_slug", false).unwrap()]));
    posts::wp_update_post(c, &json!({"ID": c1, "post_date": "2019-03-04 05:06:07"}), true).unwrap().unwrap();
    let od: Vec<String> = meta::get_post_meta(c, c1, "_wp_old_date", false)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|d| nd(c, &rf_core::php::to_php_string(d)))
        .collect();
    s.o("olddate", json!([nd(c, &s.post(c1).post_date), nd(c, &s.post(c1).post_date_gmt), od]));
    hk();
    let f1 = s.ins("f1", json!({"post_title":"Future","post_status":"publish","post_date":"2099-05-05 05:05:05"}));
    s.o(
        "future",
        json!([
            posts::get_post_status(c, f1).unwrap(),
            posts::cron::wp_next_scheduled(c, "publish_future_post", &json!([f1])) == Some(4081640705)
        ]),
    );
    s.o("hooks:f1", json!(hk()));
    posts::check_and_publish_future_post(c, f1).unwrap();
    s.o("future2", json!(posts::get_post_status(c, f1).unwrap()));
    posts::wp_publish_post(c, f1).unwrap();
    let next = posts::cron::wp_next_scheduled(c, "publish_future_post", &json!([f1]));
    s.o("future3", json!([posts::get_post_status(c, f1).unwrap(), next.map(|n| json!(n)).unwrap_or(json!(false))]));
    s.o("hooks:pub", json!(hk()));
    let d1 = s.ins("d1", json!({"post_title":"Drafted","post_status":"draft"}));
    hk();
    posts::wp_publish_post(c, d1).unwrap();
    s.o("pubdraft", json!([s.post(d1).post_name, posts::get_post_status(c, d1).unwrap(), nd(c, &s.post(d1).post_date_gmt)]));
    s.o("hooks:pubdraft", json!(hk()));
    // Trash with comments (comments inserted directly: the comments module is not ours).
    let t1 = s.ins("t1", json!({"post_title":"Trash me","post_status":"publish"}));
    let db = c.db();
    let add_comment = |approved: &str| -> u64 {
        db.insert(
            &db.comments(),
            &[
                ("comment_post_ID", rf_core::db::DbValue::from(t1)),
                ("comment_content", rf_core::db::DbValue::from("hi")),
                ("comment_approved", rf_core::db::DbValue::from(approved)),
                ("comment_date", rf_core::db::DbValue::from("2024-01-01 00:00:00")),
                ("comment_date_gmt", rf_core::db::DbValue::from("2024-01-01 00:00:00")),
            ],
        )
        .unwrap()
    };
    let cm = add_comment("1");
    let cm2 = add_comment("0");
    let approved = |id: u64| {
        db.get_var(&format!("SELECT comment_approved FROM {} WHERE comment_ID = ?", db.comments()), (id,)).unwrap()
    };
    hk();
    posts::wp_trash_post(c, t1).unwrap();
    s.o("hooks:trash", json!(hk()));
    let cs = meta::get_post_meta(c, t1, "_wp_trash_meta_comments_status", true).unwrap();
    s.o(
        "trashc",
        json!([approved(cm), approved(cm2), cs == json!({cm.to_string(): "1", cm2.to_string(): "0"})]),
    );
    let t2 = s.ins("t2", json!({"post_title":"Trash me","post_status":"publish"}));
    s.o("t2", json!(s.post(t2).post_name));
    posts::wp_untrash_post(c, t1).unwrap();
    s.o("hooks:untrash", json!(hk()));
    s.o("untrashc", json!([approved(cm), approved(cm2), s.post(t1).post_name, posts::get_post_status(c, t1).unwrap()]));
    posts::wp_delete_post(c, t1, true).unwrap();
    s.o("hooks:delete", json!(hk()));
    let n = db.get_var(&format!("SELECT COUNT(*) FROM {} WHERE comment_post_ID = ?", db.comments()), (t1,)).unwrap();
    s.o("delc", json!([approved(cm), rf_core::php::intval(&n.unwrap_or_default())]));
    // Revisions to keep.
    rf_core::hooks::add_filter(c, "wp_revisions_to_keep", "scenario::two", 10, |_, _, _| json!(2));
    let r1 = s.ins("r1", json!({"post_title":"Rev","post_content":"v0","post_status":"publish"}));
    for i in 1..=4 {
        posts::wp_update_post(c, &json!({"ID": r1, "post_content": format!("v{i}")}), true).unwrap().unwrap();
    }
    let rk: Vec<String> = revisions::wp_get_post_revisions(c, r1, &json!({})).unwrap().values().map(|r| r.post_content.clone()).collect();
    s.o("revkeep", json!(rk));
    s.o("hooks:rev", json!(hk().split(',').count()));
    let mut rp = s.post(r1);
    rp.post_content = "auto".into();
    let asv = revisions::_wp_put_post_revision(c, &rp, true).unwrap().unwrap();
    s.o(
        "autosave",
        json!([
            revisions::wp_is_post_autosave(c, asv).unwrap() == Some(r1),
            revisions::wp_get_post_autosave(c, r1, 0).unwrap().map(|p| p.post_content),
            revisions::wp_get_post_autosave(c, r1, 2).unwrap().map(|p| json!(p.id)).unwrap_or(json!(false)),
            revisions::wp_is_post_revision(c, asv).unwrap() == Some(r1),
            revisions::wp_is_post_revision(c, r1).unwrap().map(|p| json!(p)).unwrap_or(json!(false))
        ]),
    );
    posts::wp_delete_post(c, r1, true).unwrap();
    s.o("revdel", json!([posts::get_post(c, asv).unwrap().map(|p| p.id), revisions::wp_get_post_revisions(c, r1, &json!({})).unwrap().len()]));
    rf_core::hooks::remove_filter(c, "wp_revisions_to_keep", "scenario::two", None);
    // Password cookie.
    let pw = s.ins("pw", json!({"post_title":"PW","post_status":"publish","post_password":"open sesame"}));
    s.o("pw0", json!(posts::post_password_required(c, pw).unwrap()));
    let cookie = format!("wp-postpass_{}", posts::cookiehash(c));
    let with_cookie = |v: &str| -> bool {
        let mut cx = Ctx::cli(c.app.clone());
        cx.req.cookies.insert(cookie.clone(), v.to_string());
        posts::post_password_required(&cx, pw).unwrap()
    };
    s.o("pw1", json!(with_cookie(&posts::phpass_crypt_private(b"open sesame", "$P$BsaltsaltX"))));
    s.o("pw2", json!(with_cookie(&posts::phpass_crypt_private(b"nope", "$P$BsaltsaltX"))));
    s.o("pw3", json!(with_cookie("garbage")));
    // Long / unicode slugs.
    let title = "日本語 ".repeat(40);
    let long = s.ins("long", json!({"post_title": title, "post_status":"publish"}));
    let long2 = s.ins("long2", json!({"post_title": title, "post_status":"publish"}));
    s.o("long", json!([s.post(long).post_name, s.post(long2).post_name]));
    let title = "abcdefghij".repeat(25);
    let asc = s.ins("asc", json!({"post_title": title, "post_status":"publish"}));
    let asc2 = s.ins("asc2", json!({"post_title": title, "post_status":"publish"}));
    s.o("asc", json!([s.post(asc).post_name, s.post(asc2).post_name]));
    let at = attachments::wp_insert_attachment(c, &json!({"post_title":"Cats","post_mime_type":"image/png"}), Some("cats.png"), 0, true)
        .unwrap()
        .unwrap();
    s.labels.borrow_mut().insert(at, "at".into());
    let abs = attachments::abspath(c);
    s.o(
        "at",
        json!([
            s.post(at).post_name,
            attachments::get_attached_file(c, at, true).unwrap().unwrap_or_default().replace(&abs, "ABS/"),
            attachments::wp_get_attachment_caption(c, at).unwrap(),
            attachments::wp_get_attachment_metadata(c, at, false).unwrap().map(Value::Object).unwrap_or(json!(false))
        ]),
    );
    let pg = s.ins("pg", json!({"post_title":"Cats","post_type":"page","post_status":"publish"}));
    s.o("pg", json!(s.post(pg).post_name));
    let mut mm = posts::wp_match_mime_types(
        &["image", "video/mp4", "application"],
        &["image/jpeg", "image/png", "video/mp4", "video/ogg", "application/pdf", "text/plain"],
    );
    mm.sort_keys();
    s.o("mime1", json!(mm));
    let sv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    s.o(
        "mime2",
        json!([
            posts::wp_post_mime_type_where(&sv(&["image"]), ""),
            posts::wp_post_mime_type_where(&sv(&["image/jpeg", "video/*", "bogus"]), ""),
            posts::wp_post_mime_type_where(&sv(&["image/*,audio"]), "p"),
            posts::wp_post_mime_type_where(&sv(&["*"]), ""),
            posts::wp_post_mime_type_where(&sv(&[""]), "")
        ]),
    );
    let ext = |t: (String, String, String)| json!({"main": t.0, "extended": t.1, "more_text": t.2});
    s.o("extended", ext(posts::get_extended("Intro<!--more Read on-->Rest")));
    s.o("extended2", ext(posts::get_extended("No more")));
    let mut up = attachments::wp_upload_dir(c, Some("2020/05"), false).to_value();
    let home = rf_core::links::home_url(c, "");
    for (_, v) in up.as_object_mut().unwrap().iter_mut() {
        if let Value::String(st) = v {
            *st = st.replace(&abs, "ABS/").replace(&home, "HOME");
        }
    }
    s.o("upload", up);
    let wc = |a, b, cw, ch| json!(attachments::wp_constrain_dimensions(c, a, b, cw, ch));
    let ic = |sz: ImageSize| json!(attachments::image_constrain_size_for_editor(c, 2000, 1000, &sz, None));
    s.o(
        "constrain",
        json!([
            wc(1200, 800, 300, 300),
            wc(100, 50, 300, 300),
            wc(1200, 800, 0, 500),
            wc(1000, 1, 333, 0),
            ic(ImageSize::Named("large".into())),
            ic(ImageSize::Named("thumbnail".into())),
            ic(ImageSize::Dims(500, 500))
        ]),
    );
    // Several posts share the same post_date: only the count and the first one are stable.
    let rec = posts::wp_get_recent_posts(c, &json!({"numberposts": 4})).unwrap();
    s.o("recent", json!([rec.len(), s.nm(rec[0].id)]));
    s.o(
        "lastmod",
        json!([
            nd(c, &posts::get_lastpostmodified(c, "gmt", "any").unwrap().unwrap_or_default()),
            nd(c, &posts::get_lastpostdate(c, "blog", "page").unwrap().unwrap_or_default())
        ]),
    );
    s.o("stati", json!([post_types::get_post_statuses(), post_types::get_page_statuses()]));
    s.o(
        "fmtstr",
        json!([
            posts::get_post_format_strings(),
            Value::Object(posts::get_post_format_slugs().into_iter().map(|f| (f.to_string(), json!(f))).collect()),
            posts::get_post_format_string("aside"),
            posts::get_post_format_string("bogus")
        ]),
    );
    let spf = |f: &str, v: Value, cx: &str| posts::sanitize_post_field(c, f, v, 1, cx);
    s.o(
        "field2",
        json!([
            posts::get_post_field(c, "post_content", c1, "edit").unwrap(),
            posts::get_post_field_str(c, "guid", c1, "display").unwrap() == s.post(c1).guid,
            spf("post_content", json!("a & <b> \"q\"\n"), "edit"),
            spf("post_excerpt", json!("a & <b> \"q\"\n"), "edit"),
            spf("comment_status", json!("Op&en"), "edit"),
            spf("post_status", json!("Pu Bl!sh"), "db"),
            spf("post_mime_type", json!("image/PNG;x"), "db"),
            spf("guid", json!("http://x.y/a b<c>"), "db"),
            spf("menu_order", json!("12abc"), "attribute")
        ]),
    );
    s.o(
        "viewable",
        json!([
            posts::is_post_publicly_viewable(c, c1).unwrap(),
            posts::is_post_publicly_viewable(c, pw).unwrap(),
            post_types::is_post_type_viewable(c, "page"),
            post_types::is_post_type_viewable(c, "wp_block"),
            post_types::is_post_status_viewable(c, "private"),
            post_types::is_post_status_viewable(c, "publish")
        ]),
    );
    s.o(
        "types",
        json!([
            names_map(post_types::get_post_types(c, &json!({"public": true}), "and")),
            names_map(post_types::get_post_types(c, &json!({"_builtin": false}), "and")),
            names_map(post_types::get_post_types(c, &json!({"public": true, "show_in_rest": true}), "or")),
            post_types::get_post_types_by_support(c, &["editor"], "and"),
            names_map(post_types::get_post_types(c, &json!({"hierarchical": true, "public": false}), "and"))
        ]),
    );
    s.o(
        "stati2",
        json!([
            names_map(post_types::get_post_stati(c, &json!({"internal": true}), "and")),
            names_map(post_types::get_post_stati(c, &json!({"show_in_admin_status_list": true, "protected": true}), "or")),
            names_map(post_types::get_post_stati(c, &json!({"public": true}), "not"))
        ]),
    );
    let got = s.out.borrow().join("\n");
    compare(&got, include_str!("fixtures/scenario2_expected.txt"));
}

#[test]
fn custom_post_types_match_reference() {
    let mut b = rf_core::AppBuilder::new(test_config("none"), None);
    rf_models::register(&mut b);
    post_types::register_post_type(
        &mut b,
        "book",
        json!({"public": true, "label": "Books", "supports": ["title", "editor", "author"], "has_archive": true, "rewrite": {"slug": "books"}}),
    )
    .unwrap();
    post_types::register_post_type(
        &mut b,
        "movie",
        json!({"labels": {"name": "Movies", "singular_name": "Movie"}, "hierarchical": true, "capability_type": ["film", "films"],
               "map_meta_cap": true, "show_ui": true, "taxonomies": ["category"], "show_in_rest": true}),
    )
    .unwrap();
    post_types::register_post_type(
        &mut b,
        "secret",
        json!({"public": false, "publicly_queryable": true, "capabilities": {"edit_posts": "do_edit"}, "query_var": "sec",
               "supports": false, "exclude_from_search": false, "delete_with_user": true, "template": [["core/paragraph"]],
               "menu_position": "5"}),
    )
    .unwrap();
    post_types::register_post_type(&mut b, "Bad Name!", json!({})).unwrap();
    let too_long = post_types::register_post_type(&mut b, &"a".repeat(21), json!({}));
    let app = b.build();
    let ctx = Ctx::cli(app);
    let obj = |n: &str| post_types::get_post_type_object(&ctx, n).map(|p| p.to_value()).unwrap_or(Value::Null);
    let supports = |n: &str| {
        let s = post_types::get_all_post_type_supports(&ctx, n);
        if s.is_empty() { json!([]) } else { json!(s) }
    };
    let got = json!([
        obj("book"),
        obj("movie"),
        obj("secret"),
        obj("badname"),
        match too_long {
            Err(e) => json!(e.get_error_code()),
            Ok(()) => json!("ok"),
        },
        supports("book"),
        supports("secret")
    ]);
    let expected: Value = serde_json::from_str(include_str!("fixtures/custom_post_types.json")).unwrap();
    for (i, (g, e)) in got.as_array().unwrap().iter().zip(expected.as_array().unwrap()).enumerate() {
        if let (Some(go), Some(eo)) = (g.as_object(), e.as_object()) {
            let gk: Vec<&String> = go.keys().collect();
            let ek: Vec<&String> = eo.keys().collect();
            assert_eq!(gk, ek, "property order of item {i}");
            for k in eo.keys() {
                // The reference has no permalink structure and is not in wp-admin, so PHP leaves
                // `rewrite` as passed; RustFolio registers at boot and always resolves the
                // rewrite defaults (with_front, pages, feeds, ep_mask) for the rewrite layer.
                if k == "rewrite" && go[k].is_object() {
                    assert_eq!(go[k]["slug"], json!(if eo[k].is_object() { eo[k]["slug"].clone() } else { json!(eo["name"]) }));
                    continue;
                }
                assert_eq!(go[k], eo[k], "item {i} property {k}");
            }
        } else {
            assert_eq!(g, e, "item {i}");
        }
    }
}

#[test]
fn scenario3_attachments_match_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let app = app("scenario3");
    let ctx = Ctx::cli(app);
    ctx.set_current_user_id(1);
    let c = &ctx;
    let out: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let o = |k: &str, v: Value| out.borrow_mut().push(serde_json::to_string(&json!([k, v])).unwrap());
    let abs = attachments::abspath(c);
    let abs = abs.trim_end_matches('/').to_string();
    let home = rf_core::links::home_url(c, "");
    let site = rf_core::links::site_url(c, "");
    fn norm(v: Value, abs: &str, home: &str, site: &str) -> Value {
        match v {
            Value::String(s) => json!(s.replace(abs, "ABS").replace(home, "HOME").replace(site, "SITE")),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| norm(x, abs, home, site)).collect()),
            Value::Object(m) => Value::Object(m.into_iter().map(|(k, x)| (k, norm(x, abs, home, site))).collect()),
            other => other,
        }
    }
    let n = |v: Value| norm(v, &abs, &home, &site);
    let up = || n(attachments::wp_upload_dir(c, Some("2021/07"), false).to_value());
    let set = |k: &str, v: Value| {
        rf_core::options::update_option(c, k, v, None).unwrap();
    };
    o("u0", up());
    set("uploads_use_yearmonth_folders", json!(0));
    o("u1", up());
    set("upload_path", json!("files/up"));
    o("u2", up());
    set("upload_path", json!("/tmp/abs/up"));
    o("u3", up());
    set("upload_url_path", json!("http://cdn.example.com/up/"));
    o("u4", up());
    set("upload_path", json!("wp-content/uploads"));
    set("upload_url_path", json!(""));
    o("u5", up());
    set("uploads_use_yearmonth_folders", json!(1));
    let ins = |args: Value, file: &str| attachments::wp_insert_attachment(c, &args, Some(file), 0, true).unwrap().unwrap();
    let src = |id: u64, s: ImageSize| match attachments::wp_get_attachment_image_src(c, id, &s).unwrap() {
        Some((u, w, h, i)) => json!([u, w, h, i]),
        None => json!(false),
    };
    let full = || ImageSize::Named("full".into());
    let thumb = || ImageSize::Named("thumbnail".into());
    let a = ins(json!({"post_title":"Song","post_mime_type":"audio/mpeg"}), &format!("{abs}/wp-content/uploads/2020/01/song.mp3"));
    o(
        "a1",
        n(json!([
            meta::get_post_meta(c, a, "_wp_attached_file", true).unwrap(),
            attachments::get_attached_file(c, a, false).unwrap(),
            attachments::wp_get_attachment_url(c, a).unwrap(),
            attachments::wp_attachment_is(c, "audio", a).unwrap(),
            attachments::wp_attachment_is(c, "image", a).unwrap(),
            attachments::wp_attachment_is_image(c, a).unwrap(),
            src(a, thumb()),
            attachments::image_downsize(c, a, &ImageSize::Named("medium".into())).unwrap().map(|x| json!(x)).unwrap_or(json!(false))
        ])),
    );
    let b = ins(json!({"post_title":"Ext","post_mime_type":"image/gif","guid":"http://elsewhere.test/x.gif"}), "/srv/other/x.gif");
    o(
        "b1",
        n(json!([
            meta::get_post_meta(c, b, "_wp_attached_file", true).unwrap(),
            attachments::get_attached_file(c, b, false).unwrap(),
            attachments::wp_get_attachment_url(c, b).unwrap(),
            posts::get_post(c, b).unwrap().unwrap().guid,
            attachments::wp_attachment_is_image(c, b).unwrap(),
            src(b, full())
        ])),
    );
    let cc = ins(json!({"post_title":"Pdf","post_mime_type":"application/pdf","post_excerpt":"A caption"}), "docs/file.pdf");
    attachments::wp_update_attachment_metadata(
        c,
        cc,
        json!({"filesize": 123, "sizes": {
            "full": {"file":"file-pdf.jpg","width":800,"height":1000,"mime-type":"image/jpeg"},
            "thumbnail": {"file":"file-pdf-116x150.jpg","width":116,"height":150,"mime-type":"image/jpeg"}}}),
    )
    .unwrap();
    o(
        "c1",
        n(json!([
            attachments::wp_get_attachment_url(c, cc).unwrap(),
            attachments::wp_get_attachment_caption(c, cc).unwrap(),
            attachments::wp_attachment_is(c, "image", cc).unwrap(),
            src(cc, thumb()),
            src(cc, full()),
            src(cc, ImageSize::Named("medium".into())),
            src(cc, ImageSize::Dims(50, 50))
        ])),
    );
    let d = ins(json!({"post_title":"Img","post_mime_type":"image/jpeg"}), "2022/02/img.jpg");
    attachments::wp_update_attachment_metadata(
        c,
        d,
        json!({"width":2000,"height":1500,"file":"2022/02/img.jpg","sizes":{
            "medium":{"file":"img-300x225.jpg","width":300,"height":225,"mime-type":"image/jpeg"},
            "thumbnail":{"file":"img-150x150.jpg","width":150,"height":150,"mime-type":"image/jpeg"},
            "custom":{"file":"img-640x480.jpg","width":640,"height":480,"mime-type":"image/jpeg"}}}),
    )
    .unwrap();
    let sizes: Vec<(Value, ImageSize)> = vec![
        (json!([640, 480]), ImageSize::Dims(640, 480)),
        (json!([600, 450]), ImageSize::Dims(600, 450)),
        (json!([320, 240]), ImageSize::Dims(320, 240)),
        (json!([300, 300]), ImageSize::Dims(300, 300)),
        (json!([150, 100]), ImageSize::Dims(150, 100)),
        (json!([10, 10]), ImageSize::Dims(10, 10)),
        (json!([2000, 2000]), ImageSize::Dims(2000, 2000)),
        (json!("custom"), ImageSize::Named("custom".into())),
        (json!("large"), ImageSize::Named("large".into())),
        (json!("medium_large"), ImageSize::Named("medium_large".into())),
        (json!("post-thumbnail"), ImageSize::Named("post-thumbnail".into())),
    ];
    for (k, s) in sizes {
        let inter = attachments::image_get_intermediate_size(c, d, &s).unwrap().map(Value::Object).unwrap_or(json!(false));
        o(&format!("d:{}", serde_json::to_string(&k).unwrap()), n(json!([src(d, s), inter])));
    }
    o("subsizes", json!(attachments::wp_get_registered_image_subsizes(c)));
    o(
        "meta_unf",
        json!([
            attachments::wp_get_attachment_metadata(c, d, true).unwrap().unwrap()["file"],
            attachments::wp_get_attachment_metadata(c, 999999, false).unwrap().map(Value::Object).unwrap_or(json!(false))
        ]),
    );
    let e = ins(json!({"post_title":"Vid","post_mime_type":"video/mp4","post_status":"private","post_parent":0}), "2022/02/movie.MP4");
    let ep = posts::get_post(c, e).unwrap().unwrap();
    o("e1", json!([ep.post_status, attachments::wp_attachment_is(c, "video", e).unwrap(), ep.post_name]));
    let del = attachments::wp_delete_attachment(c, cc, false).unwrap();
    o("del", json!([del.is_some(), posts::get_post(c, cc).unwrap().map(|p| p.post_status)]));
    let del2 = attachments::wp_delete_attachment(c, d, true).unwrap();
    o("del2", json!([del2.is_some(), posts::get_post(c, d).unwrap().map(|p| p.id)]));
    compare(&out.borrow().join("\n"), include_str!("fixtures/scenario3_expected.txt"));
}

#[test]
fn scenario4_site_editor_hooks_match_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let app = app("scenario4");
    let ctx = Ctx::cli(app);
    ctx.set_current_user_id(1);
    let c = &ctx;
    let out: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let o = |k: &str, v: Value| out.borrow_mut().push(serde_json::to_string(&json!([k, v])).unwrap());
    let theme = posts::site_editor::get_stylesheet(c);
    let ins = |v: Value| match posts::wp_insert_post(c, &v, true).unwrap() {
        Ok(id) => id,
        Err(e) => panic!("{}", e.get_error_code()),
    };
    let tpl = |ty: &str, th: &str| {
        ins(json!({"post_type": ty, "post_status": "publish", "post_title": "Single", "post_name": "single", "tax_input": {"wp_theme": [th]}}))
    };
    let t1 = tpl("wp_template", &theme);
    let t2 = tpl("wp_template", &theme);
    let t3 = tpl("wp_template", "othertheme");
    let t4 = tpl("wp_template_part", &theme);
    let name = |id: u64| posts::get_post(c, id).unwrap().unwrap().post_name;
    o("tpl", json!([name(t1), name(t2), name(t3), name(t4)]));
    let p1 = ins(json!({"post_type": "wp_template_part", "post_status": "auto-draft", "post_title": "", "post_content": "x"}));
    let pn = name(p1);
    let db = c.db();
    let themes = db
        .get_col(
            &format!(
                "SELECT t.name FROM {} t INNER JOIN {} tt ON t.term_id = tt.term_id INNER JOIN {} tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = 'wp_theme' AND tr.object_id = ?",
                db.terms(),
                db.term_taxonomy(),
                db.term_relationships()
            ),
            (p1,),
        )
        .unwrap();
    o("part", json!([pn.starts_with("custom_slug_"), pn.len(), themes == vec![theme.clone()]]));
    let abs = attachments::abspath(c);
    let abs = abs.trim_end_matches('/');
    let home = rf_core::links::home_url(c, "");
    let mut fd = posts::site_editor::wp_get_font_dir(c).to_value();
    for (_, v) in fd.as_object_mut().unwrap().iter_mut() {
        if let Value::String(s) = v {
            *s = s.replace(abs, "ABS").replace(&home, "HOME");
        }
    }
    o("fontdir", fd);
    let e = ins(json!({"post_title": "Ent", "post_content": "a &#128; b &#150; &#129;", "post_excerpt": "&#153;", "post_status": "draft"}));
    let ep = posts::get_post(c, e).unwrap().unwrap();
    o("entities", json!([ep.post_content, ep.post_excerpt]));
    compare(&out.borrow().join("\n"), include_str!("fixtures/scenario4_expected.txt"));
}

#[test]
fn scenario5_mime_type_icons_match_reference() {
    if !db_available() {
        eprintln!("skipping: dev MySQL (127.0.0.1:3307) is not available");
        return;
    }
    let app = app("scenario5");
    let ctx = Ctx::cli(app);
    ctx.set_current_user_id(1);
    let c = &ctx;
    let out: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let o = |k: &str, v: Value| out.borrow_mut().push(serde_json::to_string(&json!([k, v])).unwrap());
    let site = rf_core::links::site_url(c, "");
    let n = |s: Option<String>| s.map_or(json!(false), |s| json!(s.replace(&site, "SITE")));
    let src = |s: Option<attachments::ImageSrc>| match s {
        Some((u, w, h, i)) => json!([u.replace(&site, "SITE"), w, h, i]),
        None => json!(false),
    };
    for m in [
        "video/mp4", "audio", "application/pdf", "application/zip", "text/plain", "text/csv", "image/png",
        "application/x-unknown", "", "spreadsheet", "interactive", "application/javascript",
    ] {
        o(&format!("icon:{m}"), n(attachments::wp_mime_type_icon(c, m, ".svg").unwrap()));
    }
    let att = |title: &str, mime: &str, file: &str| {
        attachments::wp_insert_attachment(c, &json!({"post_title": title, "post_mime_type": mime}), Some(file), 0, true)
            .unwrap()
            .unwrap()
    };
    let a = att("Song", "audio/mpeg", "song.mp3");
    let b = att("Sheet", "application/vnd.ms-excel", "data.xls");
    let cc = att("Odd", "application/octet-stream", "thing.weird");
    o("id:a", n(attachments::wp_mime_type_icon(c, &a.to_string(), "svg").unwrap()));
    o("id:b", n(attachments::wp_mime_type_icon(c, &b.to_string(), ".svg").unwrap()));
    o("id:c", n(attachments::wp_mime_type_icon(c, &cc.to_string(), ".svg").unwrap()));
    o("id:none", n(attachments::wp_mime_type_icon(c, "999999", ".svg").unwrap()));
    let thumb = ImageSize::Named("thumbnail".into());
    let medium = ImageSize::Named("medium".into());
    o("src:a", src(attachments::wp_get_attachment_image_src_icon(c, a, &thumb, true).unwrap()));
    o("src:a:noicon", src(attachments::wp_get_attachment_image_src(c, a, &thumb).unwrap()));
    o("src:c", src(attachments::wp_get_attachment_image_src_icon(c, cc, &medium, true).unwrap()));
    o("png:cached", n(attachments::wp_mime_type_icon(c, "audio/ogg", ".png").unwrap()));
    compare(&out.borrow().join("\n"), include_str!("fixtures/scenario5_expected.txt"));
}
