//! `WP_Query` differential tests: the generated SQL (`->request`), result IDs,
//! `found_posts` / `max_num_pages`, the `is_*` flags and the queried object ID are compared
//! with the reference WordPress running on the same database.

mod common;
use common::*;
use rf_core::{Value, json};
use rf_query::WpQuery;

const FLAGS: [&str; 30] = [
    "is_single",
    "is_preview",
    "is_page",
    "is_archive",
    "is_date",
    "is_year",
    "is_month",
    "is_day",
    "is_time",
    "is_author",
    "is_category",
    "is_tag",
    "is_tax",
    "is_search",
    "is_feed",
    "is_comment_feed",
    "is_trackback",
    "is_home",
    "is_privacy_policy",
    "is_404",
    "is_paged",
    "is_admin",
    "is_attachment",
    "is_singular",
    "is_robots",
    "is_favicon",
    "is_sitemap",
    "is_posts_page",
    "is_post_type_archive",
    "is_embed",
];

fn cases(ids: &Value) -> Vec<Value> {
    let i = |k: &str| id(ids, k);
    vec![
        json!({}),
        json!({"p": i("p1")}),
        json!({"name": "alpha-apple"}),
        json!({"pagename": "parent-page/child-page"}),
        json!({"page_id": i("parent")}),
        json!({"cat": i("cat_a")}),
        json!({"category_name": "cat-b"}),
        json!({"tag": "tag-one"}),
        json!({"tag": "tag-one,tag-two"}),
        json!({"tag": "tag-one+tag-two"}),
        json!({"s": "apple banana"}),
        json!({"s": "\"apple banana\" -cherry"}),
        json!({"s": "apple"}),
        json!({"author": i("bob")}),
        json!({"author_name": "bob-b"}),
        json!({"m": "202502"}),
        json!({"year": 2025, "monthnum": 2, "day": 20}),
        json!({"post_type": "page", "orderby": "menu_order title", "order": "ASC"}),
        json!({"post__in": [i("p2"), i("p1")], "orderby": "post__in"}),
        json!({"post_format": "post-format-aside"}),
        json!({"fields": "ids", "posts_per_page": 2, "paged": 2}),
        json!({"fields": "id=>parent", "post_type": "page"}),
        json!({"post_status": "any", "post_type": "any", "posts_per_page": -1}),
        json!({"meta_key": "_wp_attached_file", "post_type": "attachment", "post_status": "inherit", "orderby": "meta_value"}),
        json!({"tax_query": [{"taxonomy": "category", "field": "slug", "terms": ["cat-a"], "include_children": false}], "posts_per_page": -1}),
        json!({"tax_query": {"relation": "OR", "0": {"taxonomy": "post_tag", "terms": ["tag-two"], "field": "slug"}, "1": {"taxonomy": "category", "terms": [i("cat_b")], "operator": "NOT IN"}}}),
        json!({"date_query": [{"after": "2025-02-01"}]}),
        json!({"feed": "rss2"}),
        json!({"feed": "comments-rss2"}),
        json!({"p": i("p6"), "feed": "rss2", "withcomments": 1}),
        json!({"attachment_id": i("att")}),
        json!({"post_parent": i("parent"), "post_type": "page"}),
        json!({"comment_count": 1}),
        json!({"author__not_in": [i("bob")]}),
        json!({"cat": format!("-{}", i("cat_b"))}),
        json!({"monthnum": 13}),
        json!({"p": i("p4")}),
        json!({"p": i("p5")}),
        json!({"has_password": true}),
        json!({"posts_per_page": 2, "offset": 1}),
        json!({"orderby": {"title": "ASC", "date": "DESC"}}),
        json!({"s": "page", "post_type": "page"}),
        json!({"category__and": [i("cat_a")]}),
        json!({"category__in": [i("cat_a"), i("cat_b")], "category__not_in": [i("cat_empty")]}),
        json!({"tag__in": [i("tag_two")], "tag_slug__and": ["tag-one", "tag-two"]}),
        json!({"p": i("p6"), "page": 2}),
        json!({"post_name__in": ["beta-banana", "alpha-apple"], "orderby": "post_name__in"}),
        json!({"post_type": ["page", "post"], "posts_per_page": 3, "paged": 2}),
        json!({"paged": 2, "posts_per_page": 2}),
        json!({"title": "Gamma cherry"}),
        json!({"ignore_sticky_posts": true}),
        json!({"no_found_rows": true, "posts_per_page": 1}),
        json!({"w": 8, "year": 2025}),
        json!({"hour": 10, "minute": 0}),
        json!({"post_mime_type": "image", "post_type": "attachment", "post_status": "inherit"}),
        json!({"orderby": "comment_count", "order": "ASC"}),
        json!({"meta_query": [{"key": "_wp_attached_file", "compare": "EXISTS"}], "post_type": "any"}),
        json!({"post_type": "page", "pagename": "parent-page"}),
        json!({"author": format!("{},-1", i("bob"))}),
        json!({"perm": "readable", "post_status": ["publish", "private"]}),
        json!({"post_status": "draft", "perm": "editable"}),
        json!({"robots": 1}),
        json!({"s": "", "post_type": "post"}),
        json!({"meta_key": "price", "orderby": "meta_value_num", "order": "ASC"}),
        json!({"meta_query": {"relation": "OR", "price_clause": {"key": "price", "value": 10, "compare": ">=", "type": "NUMERIC"}, "color_clause": {"key": "color", "value": "red"}}, "orderby": "price_clause"}),
        json!({"meta_query": [{"key": "color", "value": ["red", "blue"], "compare": "IN"}], "orderby": {"meta_value": "DESC", "ID": "ASC"}, "meta_key": "color"}),
        json!({"meta_query": {"price_clause": {"key": "price", "type": "UNSIGNED"}}, "orderby": {"price_clause": "DESC"}}),
        json!({"orderby": "rand(5)"}),
        json!({"post_parent__in": [i("parent"), i("child")], "post_type": "page", "orderby": "post_parent__in"}),
        json!({"post_parent__not_in": [i("parent")], "post_type": "page"}),
        json!({"post__not_in": [i("p1"), i("p2")]}),
        json!({"post__in": []}),
        json!({"post__in": [i("p1")], "post__not_in": [i("p2")]}),
        json!({"orderby": "none"}),
        json!({"orderby": "ID", "order": "asc"}),
        json!({"orderby": "relevance", "s": "apple"}),
        json!({"s": "apple", "exact": true}),
        json!({"s": "Alpha apple", "exact": true, "sentence": 1}),
        json!({"s": "apple banana", "sentence": 1}),
        json!({"s": "the apple", "search_columns": ["post_title"]}),
        json!({"s": "apple", "search_columns": ["post_excerpt", "post_content", "bogus"]}),
        json!({"s": "-apple"}),
        json!({"s": "a b c d e f g h i j k l m n o p q r s t u"}),
        json!({"s": "about the banana"}),
        json!({"nopaging": true}),
        json!({"posts_per_archive_page": 1, "cat": i("cat_a")}),
        json!({"post_status": ["publish", "future"]}),
        json!({"post_status": "future"}),
        json!({"post_status": "trash"}),
        json!({"post_status": "pending"}),
        json!({"post_type": "attachment"}),
        json!({"tag_id": i("tag_one")}),
        json!({"tag__not_in": [i("tag_two")]}),
        json!({"tag__and": [i("tag_one"), i("tag_two")]}),
        json!({"category_name": "cat-a/cat-b"}),
        json!({"taxonomy": "category", "term": "cat-a"}),
        json!({"m": "20250215"}),
        json!({"m": "2025021510"}),
        json!({"second": 0, "minute": 15}),
        json!({"author_name": "nobody"}),
        json!({"pagename": "nonexistent"}),
        json!({"name": "parent-page", "post_type": "page"}),
        json!({"preview": "true", "p": i("p5")}),
        json!({"error": "404"}),
        json!({"attachment": "pic"}),
        json!({"menu_order": 3}),
        json!({"comment_count": {"value": 0, "compare": ">"}}),
        json!({"comment_status": "closed", "ping_status": "closed"}),
        json!({"date_query": {"relation": "OR", "0": {"year": 2024}, "1": {"month": 3, "compare": "="}}}),
        json!({"date_query": [{"before": {"year": 2025, "month": 2}, "inclusive": true, "column": "post_modified"}]}),
        json!({"cache_results": false, "fields": "ids"}),
        json!({"post_type": "any", "s": "pic"}),
        json!({"paged": 2, "posts_per_page": 1}),
        json!({"posts_per_page": 1, "paged": 30}),
        json!({"cat": "999999"}),
        json!({"author__in": [1]}),
        json!({"title": "Nope"}),
        json!({"embed": 1, "p": i("p1")}),
        json!({"favicon": 1}),
        json!({"sitemap": "posts"}),
        json!({"feed": "feed", "s": "apple"}),
        json!({"withcomments": 1}),
        json!({"feed": "rss2", "cat": i("cat_a")}),
        json!({"pagename": "parent-page", "feed": "rss2"}),
        json!({"post_type": "page", "orderby": "parent menu_order"}),
        json!({"orderby": "type author modified", "order": "bogus"}),
        json!({"offset": 2}),
        json!({"post_type": "revision"}),
        json!({"post_type": "nav_menu_item"}),
        json!({"post_type": "wp_block", "post_status": "any"}),
        json!({"post_type": ["post", "attachment"], "post_status": ["publish", "inherit"]}),
        json!({"name": "alpha-apple", "post_type": "any"}),
        json!({"p": i("p1"), "post_type": "page"}),
        json!({"page_id": i("p1")}),
        json!({"pagename": "child-page"}),
        json!({"pagename": "parent-page/child-page/grandchild"}),
        json!({"posts_per_page": -1, "post_status": "any"}),
        json!({"tax_query": [{"taxonomy": "category", "operator": "EXISTS"}]}),
        json!({"tax_query": [{"taxonomy": "post_tag", "operator": "NOT EXISTS"}]}),
        json!({"tax_query": [{"taxonomy": "category", "terms": ["Cat A"], "field": "name"}]}),
        json!({"tax_query": [{"taxonomy": "category", "terms": [i("cat_a")], "field": "term_taxonomy_id", "include_children": false}]}),
        json!({"tax_query": {"relation": "AND", "0": {"taxonomy": "post_tag", "terms": ["tag-one", "tag-two"], "field": "slug", "operator": "AND"}, "1": {"relation": "OR", "0": {"taxonomy": "category", "terms": [i("cat_b")]}, "1": {"taxonomy": "post_format", "terms": ["post-format-aside"], "field": "slug"}}}}),
        json!({"tax_query": [{"taxonomy": "bogus_tax", "terms": [1]}]}),
        json!({"cat": format!("{},{}", i("cat_a"), i("cat_empty"))}),
        json!({"category__not_in": [i("cat_a")]}),
        json!({"tag_slug__in": ["tag-two"]}),
        json!({"m": "2025", "s": "apple", "cat": i("cat_a")}),
        json!({"post_status": "publish", "has_password": false}),
        json!({"post_password": "secret"}),
        json!({"suppress_filters": true, "posts_per_page": 1}),
        json!({"update_post_term_cache": false, "update_post_meta_cache": false}),
    ]
}

fn php_results(db: &str, user: u64, cases: &[Value]) -> Vec<Value> {
    let code = format!(
        r#"global $wpdb; $cases = {}; $out = [];
        foreach ($cases as $a) {{
            $q = new WP_Query($a);
            $flags = [];
            foreach ({} as $f) {{ $flags[$f] = (bool) $q->$f; }}
            $out[] = ['request' => $wpdb->remove_placeholder_escape((string) $q->request),
                'ids' => array_map(fn($p) => is_object($p) ? (int) $p->ID : (int) $p, array_values((array) $q->posts)),
                'found' => (int) $q->found_posts, 'max' => (int) $q->max_num_pages, 'flags' => $flags,
                'qoid' => (int) $q->get_queried_object_id(), 'comments' => (int) $q->comment_count];
        }}
        echo json_encode($out);"#,
        php_arg(&json!(cases)),
        php_arg(&json!(FLAGS))
    );
    php_json(db, user, &code).as_array().cloned().unwrap()
}

fn rust_result(ctx: &rf_core::Ctx, args: &Value) -> Value {
    let q = WpQuery::new(ctx, args);
    let f = q.flags();
    let mut flags = serde_json::Map::new();
    for (k, v) in f.pairs() {
        flags.insert(k.into(), json!(v));
    }
    flags.insert("is_embed".into(), json!(q.is_embed()));
    let d = q.data();
    let ids: Vec<u64> = d.posts.iter().map(|p| p.id).collect();
    let req = d.request.clone().unwrap_or_default();
    let (found, max, comments) = (d.found_posts, d.max_num_pages, d.comment_count);
    drop(d);
    json!({"request": req, "ids": ids, "found": found, "max": max, "flags": Value::Object(flags), "qoid": q.get_queried_object_id(ctx), "comments": comments})
}

fn run(db: &str, user: u64) {
    let Some((app, ids)) = setup(db) else { return };
    let cases = cases(&ids);
    let expected = php_results(db, user, &cases);
    let mut failures = Vec::new();
    // One request for all cases, like the PHP side (shared object cache).
    let ctx = ctx(&app, "/", user);
    for (args, exp) in cases.iter().zip(expected.iter()) {
        let got = rust_result(&ctx, args);
        for k in [
            "request", "ids", "found", "max", "flags", "qoid", "comments",
        ] {
            if got[k] != exp[k] {
                failures.push(format!(
                    "args {args}\n  {k}:\n   php : {}\n   rust: {}",
                    exp[k], got[k]
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn wp_query_matches_php_logged_out() {
    run("rf_test_query_sql_anon", 0);
}

#[test]
fn wp_query_matches_php_as_admin() {
    run("rf_test_query_sql_admin", 1);
}
