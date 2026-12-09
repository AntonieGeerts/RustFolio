//! `WP_Query` hook behaviour: equivalent callbacks are added on both sides for
//! `pre_get_posts`, the SQL clause filters, `posts_pre_query`, `the_posts`, `found_posts`
//! ... and the resulting SQL / IDs / counts are compared with the reference WordPress.

mod common;
use common::*;
use rf_core::hooks::{add_action, add_filter, remove_filter};
use rf_core::{Ctx, Value, json};
use rf_query::{WpQuery, hooked_query};

fn result(q: &WpQuery) -> Value {
    let d = q.data();
    json!({
        "request": d.request.clone().unwrap_or_default(),
        "ids": d.posts.iter().map(|p| p.id).collect::<Vec<_>>(),
        "found": d.found_posts,
        "max": d.max_num_pages,
        "count": d.post_count,
    })
}

const PHP_RESULT: &str = "fn($q) => ['request' => $GLOBALS['wpdb']->remove_placeholder_escape((string) $q->request), 'ids' => array_map(fn($p) => is_object($p) ? (int) $p->ID : (int) $p, array_values((array) $q->posts)), 'found' => (int) $q->found_posts, 'max' => (int) $q->max_num_pages, 'count' => (int) $q->post_count]";

type Case = (&'static str, &'static str, fn(&Ctx, &Value));

fn cases() -> Vec<Case> {
    vec![
        (
            "add_action('pre_get_posts', function ($q) { $q->set('posts_per_page', 1); $q->set('orderby', 'title'); $q->set('order', 'ASC'); }, 10, 1);",
            "[]",
            |ctx, _| {
                add_action(ctx, "pre_get_posts", "t", 10, |ctx, _| {
                    let q = hooked_query(ctx).unwrap();
                    q.set("posts_per_page", json!(1));
                    q.set("orderby", json!("title"));
                    q.set("order", json!("ASC"));
                });
            },
        ),
        (
            "add_filter('posts_where', fn($w) => $w . ' AND wp_posts.ID != P1');",
            "[]",
            |ctx, ids| {
                let p1 = id(ids, "p1");
                add_filter(ctx, "posts_where", "t", 10, move |_, v, _| {
                    json!(format!(
                        "{} AND wp_posts.ID != {p1}",
                        rf_core::php::to_php_string(&v)
                    ))
                });
            },
        ),
        (
            "add_filter('posts_clauses', function ($c) { $c['orderby'] = 'wp_posts.ID ASC'; $c['limits'] = 'LIMIT 0, 3'; return $c; });",
            "[]",
            |ctx, _| {
                add_filter(ctx, "posts_clauses", "t", 10, |_, mut v, _| {
                    v["orderby"] = json!("wp_posts.ID ASC");
                    v["limits"] = json!("LIMIT 0, 3");
                    v
                });
            },
        ),
        (
            "add_filter('the_posts', fn($p) => array_reverse($p));",
            "['posts_per_page' => 3]",
            |ctx, _| {
                add_filter(ctx, "the_posts", "t", 10, |_, v, _| match v {
                    Value::Array(mut a) => {
                        a.reverse();
                        Value::Array(a)
                    }
                    v => v,
                });
            },
        ),
        (
            "add_filter('found_posts', fn($n) => $n + 100);",
            "['posts_per_page' => 2]",
            |ctx, _| {
                add_filter(ctx, "found_posts", "t", 10, |_, v, _| {
                    json!(rf_core::php::value_intval(&v) + 100)
                });
            },
        ),
        (
            "add_filter('posts_pre_query', fn($p) => [P2, P1]);",
            "['fields' => 'ids', 'no_found_rows' => true]",
            |ctx, ids| {
                let (p1, p2) = (id(ids, "p1"), id(ids, "p2"));
                add_filter(ctx, "posts_pre_query", "t", 10, move |_, _, _| {
                    json!([p2, p1])
                });
            },
        ),
        (
            "add_filter('post_limits', fn($l) => 'LIMIT 1, 2');",
            "[]",
            |ctx, _| {
                add_filter(ctx, "post_limits", "t", 10, |_, _, _| json!("LIMIT 1, 2"));
            },
        ),
        (
            "add_filter('posts_fields', fn($f) => 'wp_posts.ID'); add_filter('posts_distinct', fn() => 'DISTINCT');",
            "['fields' => 'ids']",
            |ctx, _| {
                add_filter(ctx, "posts_fields", "t", 10, |_, _, _| json!("wp_posts.ID"));
                add_filter(ctx, "posts_distinct", "t", 10, |_, _, _| json!("DISTINCT"));
            },
        ),
        (
            "add_filter('posts_search', fn($s) => $s === '' ? '' : \" AND (wp_posts.post_title LIKE '%Beta%')\");",
            "['s' => 'apple']",
            |ctx, _| {
                add_filter(ctx, "posts_search", "t", 10, |_, v, _| {
                    if rf_core::php::to_php_string(&v).is_empty() {
                        v
                    } else {
                        json!(" AND (wp_posts.post_title LIKE '%Beta%')")
                    }
                });
            },
        ),
        (
            "add_filter('posts_request', fn($r) => str_replace('DESC', 'ASC', $r));",
            "[]",
            |ctx, _| {
                add_filter(ctx, "posts_request", "t", 10, |_, v, _| {
                    json!(rf_core::php::to_php_string(&v).replace("DESC", "ASC"))
                });
            },
        ),
        (
            "add_filter('split_the_query', '__return_false');",
            "['posts_per_page' => 2]",
            |ctx, _| {
                add_filter(ctx, "split_the_query", "t", 10, |_, _, _| json!(false));
            },
        ),
        (
            "add_filter('posts_join', fn($j) => $j . ' INNER JOIN wp_postmeta AS pm ON (wp_posts.ID = pm.post_id AND pm.meta_key = \\'price\\')'); add_filter('posts_groupby', fn($g) => 'wp_posts.ID'); add_filter('posts_orderby', fn($o) => 'pm.meta_value+0 DESC');",
            "[]",
            |ctx, _| {
                add_filter(ctx, "posts_join", "t", 10, |_, v, _| {
                    json!(format!(
                        "{} INNER JOIN wp_postmeta AS pm ON (wp_posts.ID = pm.post_id AND pm.meta_key = 'price')",
                        rf_core::php::to_php_string(&v)
                    ))
                });
                add_filter(ctx, "posts_groupby", "t", 10, |_, _, _| {
                    json!("wp_posts.ID")
                });
                add_filter(ctx, "posts_orderby", "t", 10, |_, _, _| {
                    json!("pm.meta_value+0 DESC")
                });
            },
        ),
        (
            "add_filter('posts_where', fn($w) => $w . ' AND 1=0');",
            "['suppress_filters' => true]",
            |ctx, _| {
                add_filter(ctx, "posts_where", "t", 10, |_, v, _| {
                    json!(format!("{} AND 1=0", rf_core::php::to_php_string(&v)))
                });
            },
        ),
        (
            "add_action('parse_query', function ($q) { $q->set('post_type', 'page'); $q->is_home = false; });",
            "[]",
            |ctx, _| {
                add_action(ctx, "parse_query", "t", 10, |ctx, _| {
                    let q = hooked_query(ctx).unwrap();
                    q.set("post_type", json!("page"));
                });
            },
        ),
        (
            "add_filter('posts_results', fn($p) => array_slice($p, 0, 1));",
            "['posts_per_page' => 3]",
            |ctx, _| {
                add_filter(ctx, "posts_results", "t", 10, |_, v, _| match v {
                    Value::Array(mut a) => {
                        a.truncate(1);
                        Value::Array(a)
                    }
                    v => v,
                });
            },
        ),
    ]
}

const HOOKS: [&str; 20] = [
    "pre_get_posts",
    "parse_query",
    "posts_where",
    "posts_clauses",
    "the_posts",
    "found_posts",
    "posts_pre_query",
    "post_limits",
    "posts_fields",
    "posts_distinct",
    "posts_search",
    "posts_request",
    "split_the_query",
    "posts_join",
    "posts_groupby",
    "posts_orderby",
    "posts_results",
    "posts_where_paged",
    "posts_join_paged",
    "found_posts_query",
];

#[test]
fn query_hooks_match_php() {
    let db = "rf_test_query_hooks";
    let Some((app, ids)) = setup(db) else { return };
    let cs = cases();
    let mut php = format!("$r = {PHP_RESULT}; $out = [];\n");
    for (add, args, _) in &cs {
        let add = add
            .replace("P1", &id(&ids, "p1").to_string())
            .replace("P2", &id(&ids, "p2").to_string());
        php.push_str(&format!(
            "{add}\n$out[] = $r(new WP_Query({args}));\nforeach ({:?} as $h) {{ remove_all_filters($h); }}\n",
            HOOKS
        ).replace("[\"", "['").replace("\", \"", "', '").replace("\"]", "']"));
    }
    php.push_str("echo json_encode($out);");
    let expected = php_json(db, 0, &php);
    let ctx = ctx(&app, "/", 0);
    let mut problems = Vec::new();
    for (n, (add, args, f)) in cs.iter().enumerate() {
        f(&ctx, &ids);
        let args_v: Value = php_json(db, 0, &format!("echo json_encode((object) {args});"));
        let q = WpQuery::new(&ctx, &args_v);
        let got = result(&q);
        for h in HOOKS {
            remove_filter(&ctx, h, "t", None);
        }
        if got != expected[n] {
            problems.push(format!(
                "case {n} {add}\n  php : {}\n  rust: {got}",
                expected[n]
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
