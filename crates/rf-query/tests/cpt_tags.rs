//! Template-tag differential tests for a custom post type with an archive (`book`) and
//! custom taxonomies (hierarchical `genre` with a query var, flat `mood` without one).
//! Each probe is a PHP expression paired with the Rust call that ports it; probes run for
//! a series of main queries (global probes) and for every post of their loops (loop probes).

mod common;
use common::*;
use rf_core::{Ctx, Map, Value, json};
use rf_query::author_template as at;
use rf_query::category_template as ct;
use rf_query::conditionals as c;
use rf_query::general_template as gt;
use rf_query::post_template as pt;
use rf_query::{WpQuery, set_main_query, with_globals_mut};

const CPT_REG: &str = r#"
register_post_type('book', ['public' => true, 'has_archive' => true, 'label' => 'Books', 'labels' => ['singular_name' => 'Book', 'archives' => 'Book Archives'], 'description' => 'All the <b>books</b>', 'supports' => ['title', 'editor', 'excerpt', 'author', 'comments'], 'taxonomies' => ['genre']]);
register_taxonomy('genre', ['book', 'post'], ['public' => true, 'hierarchical' => true, 'label' => 'Genres', 'labels' => ['singular_name' => 'Genre'], 'query_var' => 'genre']);
register_taxonomy('mood', ['book'], ['public' => true, 'hierarchical' => false, 'query_var' => false, 'labels' => ['name' => 'Moods', 'singular_name' => 'Mood']]);
"#;

const CPT_FIXTURE: &str = r#"
$mk = function($title,$date,$extra=[]) { return wp_insert_post(array_merge(['post_title'=>$title,'post_content'=>"Content of $title",'post_status'=>'publish','post_date'=>$date,'post_author'=>1,'post_type'=>'book'],$extra)); };
$x = [];
$f = wp_insert_term('Fiction','genre',['slug'=>'fiction','description'=>'Made-up <em>stories</em>']);
$sf = wp_insert_term('Sci-Fi','genre',['slug'=>'sci-fi','parent'=>$f['term_id']]);
$nf = wp_insert_term('Non Fiction','genre',['slug'=>'non-fiction']);
$m1 = wp_insert_term('Happy','mood',['slug'=>'happy']);
$x['fiction']=$f['term_id']; $x['scifi']=$sf['term_id']; $x['nonfic']=$nf['term_id']; $x['happy']=$m1['term_id'];
$x['b1'] = $mk('Dune','2025-05-01 10:00:00',['post_excerpt'=>'Spice']);
wp_set_object_terms($x['b1'],[$sf['term_id']],'genre'); wp_set_object_terms($x['b1'],['happy'],'mood');
$x['b2'] = $mk('Sapiens','2025-05-02 10:00:00');
wp_set_object_terms($x['b2'],[$nf['term_id']],'genre');
$x['b3'] = $mk('Emma','2024-06-03 10:00:00',['post_author'=>2]);
wp_set_object_terms($x['b3'],[$f['term_id']],'genre');
$x['b4'] = $mk('Draft book','2025-05-04 10:00:00',['post_status'=>'draft']);
$x['p_genre'] = wp_insert_post(['post_title'=>'Post with genre','post_status'=>'publish','post_date'=>'2025-05-05 00:00:00','post_author'=>1,'post_content'=>'x']);
wp_set_object_terms($x['p_genre'],[$f['term_id']],'genre');
echo json_encode($x);
"#;

type RustProbe = fn(&Ctx, &Value) -> Value;

fn s(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

fn cap(ctx: &Ctx, f: impl FnOnce()) -> Value {
    Value::String(ctx.capture(f))
}

fn i(ids: &Value, k: &str) -> u64 {
    id(ids, k)
}

fn global_probes() -> Vec<(&'static str, &'static str, RustProbe)> {
    vec![
        ("doc_title", "wp_get_document_title()", |c, _| {
            json!(gt::wp_get_document_title(c))
        }),
        ("wp_title", "wp_title('-', false, 'right')", |c, _| {
            json!(gt::wp_title(c, "-", false, "right"))
        }),
        ("wp_title_def", "wp_title('&raquo;', false)", |c, _| {
            json!(gt::wp_title(c, "&raquo;", false, ""))
        }),
        ("body_class", "get_body_class()", |c, _| {
            json!(pt::get_body_class(c, &Value::Null))
        }),
        ("archive_title", "get_the_archive_title()", |c, _| {
            json!(gt::get_the_archive_title(c))
        }),
        ("archive_desc", "get_the_archive_description()", |c, _| {
            json!(gt::get_the_archive_description(c))
        }),
        ("pt_desc", "get_the_post_type_description()", |c, _| {
            json!(gt::get_the_post_type_description(c))
        }),
        ("qoid", "get_queried_object_id()", |c, _| {
            json!(c::get_queried_object_id(c))
        }),
        ("pta_title", "post_type_archive_title('', false)", |c, _| {
            s(gt::post_type_archive_title(c, "", false))
        }),
        ("term_title", "single_term_title('', false)", |c, _| {
            s(gt::single_term_title(c, "", false))
        }),
        ("term_desc", "term_description()", |c, _| {
            json!(ct::term_description(c, 0))
        }),
        (
            "flags",
            "[is_home(), is_archive(), is_post_type_archive(), is_post_type_archive('book'), is_post_type_archive(['page', 'book']), is_tax(), is_tax('genre'), is_tax('genre', 'fiction'), is_tax('mood', ['happy']), is_tax(['genre', 'mood'], 'sci-fi'), is_singular('book'), is_single(), is_single('dune'), is_category(), is_tag(), is_404(), is_feed(), is_comment_feed()]",
            |c, _| {
                let n = Value::Null;
                json!([
                    c::is_home(c),
                    c::is_archive(c),
                    c::is_post_type_archive(c, &n),
                    c::is_post_type_archive(c, &json!("book")),
                    c::is_post_type_archive(c, &json!(["page", "book"])),
                    c::is_tax(c, &n, &n),
                    c::is_tax(c, &json!("genre"), &n),
                    c::is_tax(c, &json!("genre"), &json!("fiction")),
                    c::is_tax(c, &json!("mood"), &json!(["happy"])),
                    c::is_tax(c, &json!(["genre", "mood"]), &json!("sci-fi")),
                    c::is_singular(c, &json!("book")),
                    c::is_single(c, &n),
                    c::is_single(c, &json!("dune")),
                    c::is_category(c, &n),
                    c::is_tag(c, &n),
                    c::is_404(c),
                    c::is_feed(c, &n),
                    c::is_comment_feed(c)
                ])
            },
        ),
        (
            "hier",
            "(function() { $o = []; foreach (['taxonomy', 'archive', 'single', 'singular', 'index', 'home', 'embed'] as $t) { add_filter(\"{$t}_template_hierarchy\", function ($x) use ($t, &$o) { $o[] = [$t, $x]; return $x; }, -999); } foreach (['is_embed'=>'get_embed_template','is_404'=>'get_404_template','is_search'=>'get_search_template','is_front_page'=>'get_front_page_template','is_home'=>'get_home_template','is_privacy_policy'=>'get_privacy_policy_template','is_post_type_archive'=>'get_post_type_archive_template','is_tax'=>'get_taxonomy_template','is_attachment'=>'get_attachment_template','is_single'=>'get_single_template','is_page'=>'get_page_template','is_singular'=>'get_singular_template','is_category'=>'get_category_template','is_tag'=>'get_tag_template','is_author'=>'get_author_template','is_date'=>'get_date_template','is_archive'=>'get_archive_template'] as $cnd => $g) { if ($cnd()) { $g(); } } get_index_template(); remove_all_filters('taxonomy_template_hierarchy'); remove_all_filters('archive_template_hierarchy'); remove_all_filters('single_template_hierarchy'); remove_all_filters('singular_template_hierarchy'); remove_all_filters('index_template_hierarchy'); remove_all_filters('home_template_hierarchy'); remove_all_filters('embed_template_hierarchy'); return $o; })()",
            |c, _| {
                let mut o = Vec::new();
                let map = [
                    ("is_embed", "embed"),
                    ("is_post_type_archive", "archive"),
                    ("is_tax", "taxonomy"),
                    ("is_single", "single"),
                    ("is_singular", "singular"),
                    ("is_home", "home"),
                    ("is_archive", "archive"),
                ];
                for (tag, cond, _) in rf_query::template::template_loader_candidates() {
                    if cond(c)
                        && let Some((_, t)) = map.iter().find(|(k, _)| *k == tag)
                    {
                        o.push(json!([t, rf_query::template::template_hierarchy(c, t)]));
                    }
                }
                o.push(json!(["index", ["index.php"]]));
                json!(o)
            },
        ),
        (
            "feed_links_extra",
            "(function() { ob_start(); feed_links_extra(); return ob_get_clean(); })()",
            |c, _| {
                cap(c, || {
                    gt::feed_links_extra(c, &Value::Null);
                })
            },
        ),
        (
            "links",
            "[get_post_type_archive_link('book'), get_post_type_archive_feed_link('book', 'atom'), get_term_link(IDS['scifi'], 'genre'), get_term_link(IDS['happy'], 'mood'), get_term_feed_link(IDS['happy'], 'mood'), get_term_feed_link(IDS['fiction'], 'genre', 'atom')]",
            |c, ids| {
                let t = |id: u64, tax: &str| {
                    rf_models::terms::get_term(c, id, tax)
                        .ok()
                        .flatten()
                        .unwrap()
                };
                json!([
                    rf_query::links::get_post_type_archive_link(c, "book"),
                    rf_query::links::get_post_type_archive_feed_link(c, "book", "atom"),
                    rf_query::links::get_term_link(c, &t(i(ids, "scifi"), "genre")),
                    rf_query::links::get_term_link(c, &t(i(ids, "happy"), "mood")),
                    rf_query::walker::get_term_feed_link(c, &t(i(ids, "happy"), "mood"), ""),
                    rf_query::walker::get_term_feed_link(c, &t(i(ids, "fiction"), "genre"), "atom")
                ])
            },
        ),
        (
            "list_genre",
            "wp_list_categories(['echo' => 0, 'taxonomy' => 'genre', 'show_count' => 1, 'feed' => 'F'])",
            |c, _| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "taxonomy": "genre", "show_count": 1, "feed": "F"}),
                ))
            },
        ),
        (
            "list_mood",
            "wp_list_categories(['echo' => 0, 'taxonomy' => 'mood', 'title_li' => ''])",
            |c, _| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "taxonomy": "mood", "title_li": ""}),
                ))
            },
        ),
        (
            "dd_genre",
            "wp_dropdown_categories(['echo' => 0, 'taxonomy' => 'genre', 'hierarchical' => 1, 'value_field' => 'slug', 'name' => 'genre'])",
            |c, _| {
                json!(ct::wp_dropdown_categories(
                    c,
                    &json!({"echo": 0, "taxonomy": "genre", "hierarchical": 1, "value_field": "slug", "name": "genre"})
                ))
            },
        ),
        (
            "cloud_genre",
            "wp_tag_cloud(['echo' => false, 'taxonomy' => ['genre', 'mood']])",
            |c, _| {
                ct::wp_tag_cloud(c, &json!({"echo": false, "taxonomy": ["genre", "mood"]}))
                    .unwrap_or(Value::Null)
            },
        ),
        (
            "arch_book",
            "wp_get_archives(['echo' => 0, 'post_type' => 'book', 'show_post_count' => 1])",
            |c, _| {
                s(gt::wp_get_archives(
                    c,
                    &json!({"echo": 0, "post_type": "book", "show_post_count": 1}),
                ))
            },
        ),
        (
            "arch_book_pbp",
            "wp_get_archives(['echo' => 0, 'post_type' => 'book', 'type' => 'postbypost'])",
            |c, _| {
                s(gt::wp_get_archives(
                    c,
                    &json!({"echo": 0, "post_type": "book", "type": "postbypost"}),
                ))
            },
        ),
        (
            "cal_book",
            "get_calendar(['display' => false, 'post_type' => 'book'])",
            |c, _| {
                s(gt::get_calendar(
                    c,
                    &json!({"display": false, "post_type": "book"}),
                ))
            },
        ),
        (
            "parents",
            "get_term_parents_list(IDS['scifi'], 'genre', ['inclusive' => false])",
            |c, ids| {
                json!(ct::get_term_parents_list(
                    c,
                    i(ids, "scifi"),
                    "genre",
                    &json!({"inclusive": false})
                ))
            },
        ),
    ]
}

fn loop_probes() -> Vec<(&'static str, &'static str, RustProbe)> {
    vec![
        ("id", "get_the_ID()", |c, _| json!(pt::get_the_id(c))),
        ("post_class", "get_post_class()", |c, _| {
            json!(pt::get_post_class(c, &Value::Null, None))
        }),
        (
            "genres",
            "get_the_term_list(0, 'genre', 'G: ', ', ', '.')",
            |c, _| s(ct::get_the_term_list(c, 0, "genre", "G: ", ", ", ".")),
        ),
        (
            "moods",
            "get_the_term_list(get_the_ID(), 'mood')",
            |c, _| {
                s(ct::get_the_term_list(
                    c,
                    pt::get_the_id(c).unwrap_or(0),
                    "mood",
                    "",
                    "",
                    "",
                ))
            },
        ),
        (
            "has_genre",
            "[has_term('fiction', 'genre'), has_term(['sci-fi', 'x'], 'genre'), has_term('', 'mood')]",
            |c, _| {
                json!([
                    ct::has_term(c, &json!("fiction"), "genre", 0),
                    ct::has_term(c, &json!(["sci-fi", "x"]), "genre", 0),
                    ct::has_term(c, &json!(""), "mood", 0)
                ])
            },
        ),
        ("excerpt", "get_the_excerpt()", |c, _| {
            json!(pt::get_the_excerpt(c, None))
        }),
        ("author", "get_the_author_posts_link()", |c, _| {
            json!(at::get_the_author_posts_link(c))
        }),
        ("date", "the_date('', '', '', false)", |c, _| {
            json!(gt::the_date(c, "", "", "", false))
        }),
        ("pcfl", "get_post_comments_feed_link()", |c, _| {
            json!(rf_query::links::get_post_comments_feed_link(c, 0, ""))
        }),
        ("permalink", "get_permalink()", |c, _| {
            json!(rf_query::links::get_permalink_by_id(
                c,
                pt::get_the_id(c).unwrap_or(0)
            ))
        }),
    ]
}

fn cases(ids: &Value) -> Vec<Value> {
    let i = |k: &str| id(ids, k);
    vec![
        json!({"post_type": "book"}),
        json!({"post_type": "book", "paged": 2, "posts_per_page": 1}),
        json!({"post_type": "book", "name": "dune"}),
        json!({"book": "dune"}),
        json!({"p": i("b1"), "post_type": "book"}),
        json!({"genre": "fiction"}),
        json!({"genre": "sci-fi"}),
        json!({"genre": "fiction,non-fiction"}),
        json!({"taxonomy": "mood", "term": "happy"}),
        json!({"taxonomy": "genre", "term": "nope"}),
        json!({"post_type": "book", "feed": "rss2"}),
        json!({"genre": "fiction", "feed": "atom"}),
        json!({"post_type": ["book", "post"]}),
        json!({"post_type": "book", "s": "dune"}),
        json!({"post_type": "book", "year": 2025}),
        json!({"post_type": "book", "author": 1}),
        json!({"tax_query": [{"taxonomy": "genre", "terms": [i("fiction")], "include_children": true}], "post_type": "any"}),
        json!({"post_type": "book", "p": i("b4")}),
        json!({"embed": 1, "post_type": "book", "p": i("b1")}),
    ]
}

fn normalize(v: &Value) -> Value {
    match v {
        Value::Bool(false) => Value::Null,
        Value::Number(n) => Value::String(n.to_string()),
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), normalize(v))).collect())
        }
        v => v.clone(),
    }
}

fn run(user: u64) {
    let db = if user == 0 {
        "rf_test_query_cpt"
    } else {
        "rf_test_query_cpt_admin"
    };
    if !db_available() || !php_available() {
        eprintln!("skipping: dev MySQL or PHP unavailable");
        return;
    }
    let mut b = rf_core::testing::test_builder(db);
    let mut ids = php_json(db, 1, FIXTURE);
    let x = php_json(db, 1, &format!("{CPT_REG}\n{CPT_FIXTURE}"));
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_query::register(&mut b);
    rf_models::post_types::register_post_type(
        &mut b,
        "book",
        json!({"public": true, "has_archive": true, "label": "Books", "labels": {"singular_name": "Book", "archives": "Book Archives"}, "description": "All the <b>books</b>", "supports": ["title", "editor", "excerpt", "author", "comments"], "taxonomies": ["genre"]}),
    )
    .unwrap();
    rf_models::taxonomies::register_taxonomy_boot(
        &mut b,
        "genre",
        json!(["book", "post"]),
        json!({"public": true, "hierarchical": true, "label": "Genres", "labels": {"singular_name": "Genre"}, "query_var": "genre"}),
    )
    .unwrap();
    rf_models::taxonomies::register_taxonomy_boot(
        &mut b,
        "mood",
        json!(["book"]),
        json!({"public": true, "hierarchical": false, "query_var": false, "labels": {"name": "Moods", "singular_name": "Mood"}}),
    )
    .unwrap();
    let app = b.build();
    if let (Value::Object(m), Value::Object(xm)) = (&mut ids, x) {
        m.extend(xm);
    }
    let cases = cases(&ids);
    let gp = global_probes();
    let lp = loop_probes();
    let mut php_code = format!(
        "{CPT_REG}\n$all = []; global $wp, $wp_the_query, $wp_query; $ids = {};\n$cases = {};\n",
        php_arg(&ids),
        php_arg(&json!(cases))
    );
    php_code.push_str("foreach ($cases as $ci => $args) {\n");
    php_code.push_str("  $GLOBALS['previousday'] = null; $GLOBALS['previousweekday'] = null; $GLOBALS['currentday'] = null; $GLOBALS['authordata'] = null; $GLOBALS['page'] = null; $GLOBALS['post'] = null;\n");
    php_code.push_str("  $wp_the_query = new WP_Query(); $wp_query = $wp_the_query; $wp_the_query->query($args); $wp->register_globals();\n  $out = [];\n");
    for (k, php, _) in &gp {
        php_code.push_str(&format!(
            "  $out['{k}'] = {};\n",
            php.replace("IDS[", "$ids[")
        ));
    }
    php_code.push_str("  $out['loop'] = []; while (have_posts()) { the_post(); $e = [];\n");
    for (k, php, _) in &lp {
        php_code.push_str(&format!("    $e['{k}'] = {php};\n"));
    }
    php_code.push_str("    $out['loop'][] = $e; }\n  wp_reset_postdata();\n  $all[] = $out;\n}\necho json_encode($all);");
    let php_out = php_json(db, user, &php_code);
    let ctx = ctx(&app, "/", user);
    let mut problems = Vec::new();
    for (ci, args) in cases.iter().enumerate() {
        with_globals_mut(&ctx, |g| {
            g.previousday = None;
            g.previousweekday = None;
            g.currentday = None;
            g.authordata = None;
            g.page = None;
        });
        rf_query::set_global_post(&ctx, None);
        let q = WpQuery::empty();
        set_main_query(&ctx, q.clone());
        q.query(&ctx, args).expect("query");
        rf_query::register_globals(&ctx);
        let mut o = Map::new();
        for (k, _, f) in &gp {
            o.insert((*k).into(), f(&ctx, &ids));
        }
        let mut lv = Vec::new();
        while c::have_posts(&ctx) {
            c::the_post(&ctx);
            let mut e = Map::new();
            for (k, _, f) in &lp {
                e.insert((*k).into(), f(&ctx, &ids));
            }
            lv.push(Value::Object(e));
        }
        c::wp_reset_postdata(&ctx);
        o.insert("loop".into(), Value::Array(lv));
        let (a, b) = (normalize(&php_out[ci]), normalize(&Value::Object(o)));
        let (Value::Object(pa), Value::Object(rb)) = (&a, &b) else {
            panic!("bad output")
        };
        for (k, pv) in pa {
            let rv = rb.get(k).unwrap_or(&Value::Null);
            if k == "loop" {
                let (pl, rl) = (pv.as_array().unwrap(), rv.as_array().unwrap());
                if pl.len() != rl.len() {
                    problems.push(format!(
                        "case {ci} {args} loop len php {} rust {}",
                        pl.len(),
                        rl.len()
                    ));
                    continue;
                }
                for (n, (pe, re)) in pl.iter().zip(rl).enumerate() {
                    for (lk, lpv) in pe.as_object().unwrap() {
                        let lrv = re.get(lk).unwrap_or(&Value::Null);
                        // Known divergence: the attachment image comes from the rf-media
                        // slot (`ThemeBridge::wp_get_attachment_image`), whose fallback
                        // renders nothing, so the excerpt built from prepend_attachment()
                        // differs.
                        if lk == "excerpt" && args.get("attachment_id").is_some() {
                            continue;
                        }
                        if lpv != lrv {
                            problems.push(format!(
                                "case {ci} {args} loop[{n}].{lk}:\n  php : {lpv}\n  rust: {lrv}"
                            ));
                        }
                    }
                }
            } else if pv != rv {
                problems.push(format!("case {ci} {args} {k}:\n  php : {pv}\n  rust: {rv}"));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{} mismatches:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn cpt_tags_match_php_logged_out() {
    run(0);
}

#[test]
fn cpt_tags_match_php_as_admin() {
    run(1);
}
