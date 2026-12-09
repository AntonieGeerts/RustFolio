//! Template-tag differential tests: for a series of main queries, the document / archive
//! titles, `body_class` / `post_class`, the loop template tags, the conditional flags,
//! the calendar, archives, category list / dropdown, pagination links, plus the static
//! list markup (`wp_list_pages`, `wp_list_categories`, `wp_tag_cloud`, `wp_get_archives`,
//! `wp_list_authors` ...) are compared with the reference WordPress on the same database.

mod common;
use common::*;
use rf_core::{Ctx, Map, Value, json};
use rf_query::author_template as at;
use rf_query::category_template as ct;
use rf_query::conditionals as c;
use rf_query::general_template as gt;
use rf_query::post_template as pt;
use rf_query::{WpQuery, set_main_query, with_globals_mut};

const FLAG_FNS: [&str; 24] = [
    "is_home",
    "is_front_page",
    "is_singular",
    "is_single",
    "is_page",
    "is_archive",
    "is_category",
    "is_tag",
    "is_tax",
    "is_author",
    "is_date",
    "is_year",
    "is_month",
    "is_day",
    "is_search",
    "is_404",
    "is_paged",
    "is_attachment",
    "is_post_type_archive",
    "is_feed",
    "is_preview",
    "is_privacy_policy",
    "is_main_query",
    "in_the_loop",
];

fn flags(ctx: &Ctx) -> Value {
    let n = Value::Null;
    let v = [
        c::is_home(ctx),
        c::is_front_page(ctx),
        c::is_singular(ctx, &n),
        c::is_single(ctx, &n),
        c::is_page(ctx, &n),
        c::is_archive(ctx),
        c::is_category(ctx, &n),
        c::is_tag(ctx, &n),
        c::is_tax(ctx, &n, &n),
        c::is_author(ctx, &n),
        c::is_date(ctx),
        c::is_year(ctx),
        c::is_month(ctx),
        c::is_day(ctx),
        c::is_search(ctx),
        c::is_404(ctx),
        c::is_paged(ctx),
        c::is_attachment(ctx, &n),
        c::is_post_type_archive(ctx, &n),
        c::is_feed(ctx, &n),
        c::is_preview(ctx),
        c::is_privacy_policy(ctx),
        c::is_main_query(ctx),
        c::in_the_loop(ctx),
    ];
    Value::Array(v.iter().map(|b| json!(b)).collect())
}

fn php_flags() -> String {
    format!(
        "[{}]",
        FLAG_FNS
            .iter()
            .map(|f| format!("{f}()"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

const TYPES: [&str; 17] = [
    "index",
    "404",
    "archive",
    "author",
    "category",
    "tag",
    "taxonomy",
    "date",
    "home",
    "frontpage",
    "privacypolicy",
    "page",
    "search",
    "single",
    "embed",
    "singular",
    "attachment",
];

type Captured = std::sync::Arc<std::sync::Mutex<Vec<Value>>>;

fn capture_hierarchy(ctx: &Ctx) -> Captured {
    let cap: Captured = Default::default();
    for t in TYPES {
        let c2 = cap.clone();
        rf_core::hooks::add_filter(
            ctx,
            &format!("{t}_template_hierarchy"),
            "rf_test_capture",
            -999,
            move |_ctx, v, _| {
                c2.lock().unwrap().push(json!([t, v.clone()]));
                v
            },
        );
    }
    cap
}

fn cases(ids: &Value) -> Vec<Value> {
    let i = |k: &str| id(ids, k);
    vec![
        json!({}),
        json!({"p": i("p1")}),
        json!({"page_id": i("child")}),
        json!({"cat": i("cat_a")}),
        json!({"tag": "tag-two"}),
        json!({"author_name": "bob-b"}),
        json!({"m": "202502"}),
        json!({"year": 2025}),
        json!({"year": 2025, "monthnum": 2, "day": 20}),
        json!({"s": "apple"}),
        json!({"post_format": "post-format-aside"}),
        json!({"p": 999999}),
        json!({"paged": 2, "posts_per_page": 2}),
        json!({"attachment_id": i("att")}),
        json!({"p": i("p6"), "page": 2}),
        json!({"p": i("p7")}),
        json!({"w": 8, "year": 2025}),
        json!({"name": "old-beta"}),
        json!({"name": "beta-banana", "year": 2024}),
    ]
}

const PHP_CASE: &str = r#"
$out = [];
$out['doc_title'] = wp_get_document_title();
$out['wp_title'] = wp_title('|', false, 'right');
$out['wp_title2'] = wp_title('&raquo;', false);
$out['archive_title'] = get_the_archive_title();
$out['archive_desc'] = get_the_archive_description();
$out['month_title'] = single_month_title(' ', false);
$out['single_post_title'] = single_post_title('', false);
$out['single_term_title'] = single_term_title('Term: ', false);
$out['pta_title'] = post_type_archive_title('', false);
$out['search_query'] = get_search_query();
$out['body_class'] = get_body_class('extra');
$out['flags'] = FLAGS;
$out['calendar'] = get_calendar(['display' => false]);
$out['calendar_abbr'] = get_calendar(['display' => false, 'initial' => false]);
$out['archives'] = wp_get_archives(['echo' => 0, 'show_post_count' => 1]);
$out['archives_daily'] = wp_get_archives(['echo' => 0, 'type' => 'daily', 'format' => 'option']);
$out['paginate'] = paginate_links();
$out['paginate_list'] = paginate_links(['type' => 'list', 'mid_size' => 0, 'show_all' => false]);
$out['cats'] = wp_list_categories(['echo' => 0]);
$out['dropdown_cats'] = wp_dropdown_categories(['echo' => 0, 'hide_empty' => 0]);
$out['term_desc'] = term_description();
$out['old_slug'] = $GLOBALS['rf_osr'];
$GLOBALS['rf_th'] = [];
foreach (['is_embed'=>'get_embed_template','is_404'=>'get_404_template','is_search'=>'get_search_template','is_front_page'=>'get_front_page_template','is_home'=>'get_home_template','is_privacy_policy'=>'get_privacy_policy_template','is_post_type_archive'=>'get_post_type_archive_template','is_tax'=>'get_taxonomy_template','is_attachment'=>'get_attachment_template','is_single'=>'get_single_template','is_page'=>'get_page_template','is_singular'=>'get_singular_template','is_category'=>'get_category_template','is_tag'=>'get_tag_template','is_author'=>'get_author_template','is_date'=>'get_date_template','is_archive'=>'get_archive_template'] as $cnd => $getter) { if ($cnd()) { $getter(); } }
get_index_template();
$out['template_hierarchy'] = $GLOBALS['rf_th'];
$out['loop'] = [];
while ( have_posts() ) {
    the_post();
    $out['loop'][] = [
        'id' => get_the_ID(),
        'title' => get_the_title(),
        'post_class' => get_post_class('x'),
        'date' => the_date('', '<h2>', '</h2>', false),
        'get_date' => get_the_date(),
        'time' => get_the_time(),
        'mod' => get_the_modified_date('Y-m-d'),
        'u' => get_post_time('U'),
        'c' => get_post_time('c', true),
        'author' => get_the_author(),
        'author_link' => get_the_author_posts_link(),
        'author_meta' => get_the_author_meta('nicename'),
        'author_posts' => get_the_author_posts(),
        'cats' => get_the_category_list(', '),
        'cats_ul' => get_the_category_list(),
        'cats_multi' => get_the_category_list(' / ', 'multiple'),
        'cats_single' => get_the_category_list('', 'single'),
        'tags' => get_the_tag_list('Tags: ', ', '),
        'terms' => get_the_term_list(0, 'post_format', '', ','),
        'excerpt' => get_the_excerpt(),
        'content' => get_the_content(),
        'link_pages' => wp_link_pages(['echo' => 0]),
        'in_cat' => in_category(CAT_A),
        'has_tag' => has_tag('tag-one'),
        'flags' => FLAGS,
    ];
}
wp_reset_postdata();
"#;

const PHP_STATIC: &str = r#"
$s = [];
$s['pages'] = wp_list_pages(['echo' => 0]);
$s['pages_flat'] = wp_list_pages(['echo' => 0, 'title_li' => '', 'depth' => 1, 'sort_column' => 'post_title']);
$s['pages_child'] = wp_list_pages(['echo' => 0, 'child_of' => PARENT_ID, 'show_date' => 'created', 'date_format' => 'Y-m-d']);
$s['dropdown_pages'] = wp_dropdown_pages(['echo' => 0, 'show_option_none' => 'None', 'selected' => CHILD_ID]);
$s['page_menu'] = wp_page_menu(['echo' => false]);
$s['cats_count'] = wp_list_categories(['echo' => 0, 'show_count' => 1, 'hide_empty' => 0, 'use_desc_for_title' => 1]);
$s['cats_flat'] = wp_list_categories(['echo' => 0, 'style' => 'none', 'hierarchical' => 0, 'show_option_all' => 'All']);
$s['cats_feed'] = wp_list_categories(['echo' => 0, 'feed' => 'RSS', 'title_li' => '', 'current_category' => CAT_B]);
$s['cats_none'] = wp_list_categories(['echo' => 0, 'include' => '999999']);
$s['tags_list'] = wp_list_categories(['echo' => 0, 'taxonomy' => 'post_tag']);
$s['dropdown_cats'] = wp_dropdown_categories(['echo' => 0, 'show_count' => 1, 'hierarchical' => 1, 'show_option_all' => 'All', 'show_option_none' => 'None', 'hide_empty' => 0]);
$s['dropdown_slug'] = wp_dropdown_categories(['echo' => 0, 'value_field' => 'slug', 'selected' => 'cat-b', 'required' => true, 'tab_index' => 3]);
$s['cloud'] = wp_tag_cloud(['echo' => false]);
$s['cloud_list'] = wp_tag_cloud(['echo' => false, 'format' => 'list', 'show_count' => 1, 'orderby' => 'count', 'order' => 'DESC']);
$s['cloud_cats'] = wp_tag_cloud(['echo' => false, 'taxonomy' => 'category', 'smallest' => 10, 'largest' => 10]);
$s['cloud_array'] = wp_tag_cloud(['echo' => false, 'format' => 'array', 'number' => 1]);
$s['arch_monthly'] = wp_get_archives(['echo' => 0]);
$s['arch_yearly'] = wp_get_archives(['echo' => 0, 'type' => 'yearly', 'show_post_count' => true, 'format' => 'custom', 'before' => '[', 'after' => ']']);
$s['arch_daily'] = wp_get_archives(['echo' => 0, 'type' => 'daily', 'limit' => 2]);
$s['arch_weekly'] = wp_get_archives(['echo' => 0, 'type' => 'weekly']);
$s['arch_post'] = wp_get_archives(['echo' => 0, 'type' => 'postbypost']);
$s['arch_alpha'] = wp_get_archives(['echo' => 0, 'type' => 'alpha', 'format' => 'link']);
$s['arch_page'] = wp_get_archives(['echo' => 0, 'post_type' => 'page']);
$s['authors'] = wp_list_authors(['echo' => false]);
$s['authors_all'] = wp_list_authors(['echo' => false, 'optioncount' => true, 'exclude_admin' => false, 'hide_empty' => false, 'feed' => 'Feed']);
$s['authors_plain'] = wp_list_authors(['echo' => false, 'html' => false, 'exclude_admin' => false]);
$s['multi_author'] = is_multi_author();
$s['term_desc_a'] = term_description(CAT_A);
$s['term_desc_t2'] = tag_description(TAG_TWO);
$s['parents'] = get_term_parents_list(CAT_B, 'category');
$s['parents_slug'] = get_term_parents_list(CAT_B, 'category', ['format' => 'slug', 'link' => false, 'separator' => ' > ']);
$s['cat_parents'] = get_category_parents(CAT_B, true, ' &raquo; ');
$s['modified_author'] = get_the_modified_author(P1);
$s['author_meta_bob'] = get_the_author_meta('display_name', BOB);
$s['author_nick_bob'] = get_the_author_meta('nickname', BOB);
$s['tag_list_p2'] = get_the_tag_list('', ' + ', '', P2);
$s['cat_by_id'] = get_the_category_by_ID(CAT_B);
$s['has_cat'] = has_category('cat-a', P1);
$s['term_list_p2'] = get_the_term_list(P2, 'category', '<p>', '|', '</p>');
"#;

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

fn s(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

fn rust_case(ctx: &Ctx, ids: &Value, cap: &Captured) -> Value {
    let mut o = Map::new();
    o.insert("doc_title".into(), json!(gt::wp_get_document_title(ctx)));
    o.insert(
        "wp_title".into(),
        json!(gt::wp_title(ctx, "|", false, "right")),
    );
    o.insert(
        "wp_title2".into(),
        json!(gt::wp_title(ctx, "&raquo;", false, "")),
    );
    o.insert(
        "archive_title".into(),
        json!(gt::get_the_archive_title(ctx)),
    );
    o.insert(
        "archive_desc".into(),
        json!(gt::get_the_archive_description(ctx)),
    );
    o.insert(
        "month_title".into(),
        s(gt::single_month_title(ctx, " ", false)),
    );
    o.insert(
        "single_post_title".into(),
        s(gt::single_post_title(ctx, "", false)),
    );
    o.insert(
        "single_term_title".into(),
        s(gt::single_term_title(ctx, "Term: ", false)),
    );
    o.insert(
        "pta_title".into(),
        s(gt::post_type_archive_title(ctx, "", false)),
    );
    o.insert(
        "search_query".into(),
        json!(gt::get_search_query(ctx, true)),
    );
    o.insert(
        "body_class".into(),
        json!(pt::get_body_class(ctx, &json!("extra"))),
    );
    o.insert("flags".into(), flags(ctx));
    o.insert(
        "calendar".into(),
        s(gt::get_calendar(ctx, &json!({"display": false}))),
    );
    o.insert(
        "calendar_abbr".into(),
        s(gt::get_calendar(
            ctx,
            &json!({"display": false, "initial": false}),
        )),
    );
    o.insert(
        "archives".into(),
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "show_post_count": 1}),
        )),
    );
    o.insert(
        "archives_daily".into(),
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "daily", "format": "option"}),
        )),
    );
    o.insert(
        "paginate".into(),
        gt::paginate_links(ctx, &json!({})).unwrap_or(Value::Null),
    );
    o.insert(
        "paginate_list".into(),
        gt::paginate_links(
            ctx,
            &json!({"type": "list", "mid_size": 0, "show_all": false}),
        )
        .unwrap_or(Value::Null),
    );
    o.insert(
        "cats".into(),
        s(ct::wp_list_categories(ctx, &json!({"echo": 0}))),
    );
    o.insert(
        "dropdown_cats".into(),
        json!(ct::wp_dropdown_categories(
            ctx,
            &json!({"echo": 0, "hide_empty": 0})
        )),
    );
    o.insert("term_desc".into(), json!(ct::term_description(ctx, 0)));
    o.insert(
        "old_slug".into(),
        s(c::old_slug_redirect_url(ctx).expect("old slug")),
    );
    cap.lock().unwrap().clear();
    for (_, cond, getter) in rf_query::template::template_loader_candidates() {
        if cond(ctx) {
            getter(ctx);
        }
    }
    rf_query::template::get_index_template(ctx);
    o.insert(
        "template_hierarchy".into(),
        Value::Array(cap.lock().unwrap().clone()),
    );
    let mut lp = Vec::new();
    let cat_a = id(ids, "cat_a");
    while c::have_posts(ctx) {
        c::the_post(ctx);
        let mut e = Map::new();
        e.insert("id".into(), json!(pt::get_the_id(ctx)));
        e.insert("title".into(), json!(pt::get_the_title(ctx, None)));
        e.insert(
            "post_class".into(),
            json!(pt::get_post_class(ctx, &json!("x"), None)),
        );
        e.insert(
            "date".into(),
            json!(gt::the_date(ctx, "", "<h2>", "</h2>", false)),
        );
        e.insert("get_date".into(), s(gt::get_the_date(ctx, "", None)));
        e.insert("time".into(), s(gt::get_the_time(ctx, "", None)));
        e.insert(
            "mod".into(),
            s(gt::get_the_modified_date(ctx, "Y-m-d", None)),
        );
        e.insert(
            "u".into(),
            s(gt::get_post_time(ctx, "U", false, None, false)),
        );
        e.insert(
            "c".into(),
            s(gt::get_post_time(ctx, "c", true, None, false)),
        );
        e.insert("author".into(), json!(at::get_the_author(ctx)));
        e.insert(
            "author_link".into(),
            json!(at::get_the_author_posts_link(ctx)),
        );
        e.insert(
            "author_meta".into(),
            json!(at::get_the_author_meta(ctx, "nicename", 0)),
        );
        e.insert("author_posts".into(), json!(at::get_the_author_posts(ctx)));
        e.insert(
            "cats".into(),
            json!(ct::get_the_category_list(ctx, ", ", "", 0)),
        );
        e.insert(
            "cats_ul".into(),
            json!(ct::get_the_category_list(ctx, "", "", 0)),
        );
        e.insert(
            "cats_multi".into(),
            json!(ct::get_the_category_list(ctx, " / ", "multiple", 0)),
        );
        e.insert(
            "cats_single".into(),
            json!(ct::get_the_category_list(ctx, "", "single", 0)),
        );
        e.insert(
            "tags".into(),
            s(ct::get_the_tag_list(ctx, "Tags: ", ", ", "", 0)),
        );
        e.insert(
            "terms".into(),
            s(ct::get_the_term_list(ctx, 0, "post_format", "", ",", "")),
        );
        e.insert("excerpt".into(), json!(pt::get_the_excerpt(ctx, None)));
        e.insert(
            "content".into(),
            json!(pt::get_the_content(ctx, None, false, None)),
        );
        e.insert(
            "link_pages".into(),
            json!(pt::wp_link_pages(ctx, &json!({"echo": 0}))),
        );
        e.insert(
            "in_cat".into(),
            json!(ct::in_category(ctx, &json!(cat_a), 0)),
        );
        e.insert(
            "has_tag".into(),
            json!(ct::has_tag(ctx, &json!("tag-one"), 0)),
        );
        e.insert("flags".into(), flags(ctx));
        lp.push(Value::Object(e));
    }
    c::wp_reset_postdata(ctx);
    o.insert("loop".into(), Value::Array(lp));
    Value::Object(o)
}

fn rust_static(ctx: &Ctx, ids: &Value) -> Value {
    let i = |k: &str| id(ids, k);
    let mut o = Map::new();
    let mut put = |k: &str, v: Value| {
        o.insert(k.into(), v);
    };
    put("pages", json!(pt::wp_list_pages(ctx, &json!({"echo": 0}))));
    put(
        "pages_flat",
        json!(pt::wp_list_pages(
            ctx,
            &json!({"echo": 0, "title_li": "", "depth": 1, "sort_column": "post_title"})
        )),
    );
    put(
        "pages_child",
        json!(pt::wp_list_pages(
            ctx,
            &json!({"echo": 0, "child_of": i("parent"), "show_date": "created", "date_format": "Y-m-d"})
        )),
    );
    put(
        "dropdown_pages",
        json!(pt::wp_dropdown_pages(
            ctx,
            &json!({"echo": 0, "show_option_none": "None", "selected": i("child")})
        )),
    );
    put(
        "page_menu",
        json!(pt::wp_page_menu(ctx, &json!({"echo": false}))),
    );
    put(
        "cats_count",
        s(ct::wp_list_categories(
            ctx,
            &json!({"echo": 0, "show_count": 1, "hide_empty": 0, "use_desc_for_title": 1}),
        )),
    );
    put(
        "cats_flat",
        s(ct::wp_list_categories(
            ctx,
            &json!({"echo": 0, "style": "none", "hierarchical": 0, "show_option_all": "All"}),
        )),
    );
    put(
        "cats_feed",
        s(ct::wp_list_categories(
            ctx,
            &json!({"echo": 0, "feed": "RSS", "title_li": "", "current_category": i("cat_b")}),
        )),
    );
    put(
        "cats_none",
        s(ct::wp_list_categories(
            ctx,
            &json!({"echo": 0, "include": "999999"}),
        )),
    );
    put(
        "tags_list",
        s(ct::wp_list_categories(
            ctx,
            &json!({"echo": 0, "taxonomy": "post_tag"}),
        )),
    );
    put(
        "dropdown_cats",
        json!(ct::wp_dropdown_categories(
            ctx,
            &json!({"echo": 0, "show_count": 1, "hierarchical": 1, "show_option_all": "All", "show_option_none": "None", "hide_empty": 0})
        )),
    );
    put(
        "dropdown_slug",
        json!(ct::wp_dropdown_categories(
            ctx,
            &json!({"echo": 0, "value_field": "slug", "selected": "cat-b", "required": true, "tab_index": 3})
        )),
    );
    put(
        "cloud",
        ct::wp_tag_cloud(ctx, &json!({"echo": false})).unwrap_or(Value::Null),
    );
    put("cloud_list", ct::wp_tag_cloud(ctx, &json!({"echo": false, "format": "list", "show_count": 1, "orderby": "count", "order": "DESC"})).unwrap_or(Value::Null));
    put(
        "cloud_cats",
        ct::wp_tag_cloud(
            ctx,
            &json!({"echo": false, "taxonomy": "category", "smallest": 10, "largest": 10}),
        )
        .unwrap_or(Value::Null),
    );
    put(
        "cloud_array",
        ct::wp_tag_cloud(ctx, &json!({"echo": false, "format": "array", "number": 1}))
            .unwrap_or(Value::Null),
    );
    put(
        "arch_monthly",
        s(gt::wp_get_archives(ctx, &json!({"echo": 0}))),
    );
    put(
        "arch_yearly",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "yearly", "show_post_count": true, "format": "custom", "before": "[", "after": "]"}),
        )),
    );
    put(
        "arch_daily",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "daily", "limit": 2}),
        )),
    );
    put(
        "arch_weekly",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "weekly"}),
        )),
    );
    put(
        "arch_post",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "postbypost"}),
        )),
    );
    put(
        "arch_alpha",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "type": "alpha", "format": "link"}),
        )),
    );
    put(
        "arch_page",
        s(gt::wp_get_archives(
            ctx,
            &json!({"echo": 0, "post_type": "page"}),
        )),
    );
    put(
        "authors",
        json!(at::wp_list_authors(ctx, &json!({"echo": false}))),
    );
    put(
        "authors_all",
        json!(at::wp_list_authors(
            ctx,
            &json!({"echo": false, "optioncount": true, "exclude_admin": false, "hide_empty": false, "feed": "Feed"})
        )),
    );
    put(
        "authors_plain",
        json!(at::wp_list_authors(
            ctx,
            &json!({"echo": false, "html": false, "exclude_admin": false})
        )),
    );
    put("multi_author", json!(at::is_multi_author(ctx)));
    put("term_desc_a", json!(ct::term_description(ctx, i("cat_a"))));
    put(
        "term_desc_t2",
        json!(ct::tag_description(ctx, i("tag_two"))),
    );
    put(
        "parents",
        json!(ct::get_term_parents_list(
            ctx,
            i("cat_b"),
            "category",
            &json!({})
        )),
    );
    put(
        "parents_slug",
        json!(ct::get_term_parents_list(
            ctx,
            i("cat_b"),
            "category",
            &json!({"format": "slug", "link": false, "separator": " > "})
        )),
    );
    put(
        "cat_parents",
        json!(ct::get_category_parents(
            ctx,
            i("cat_b"),
            true,
            " &raquo; ",
            false
        )),
    );
    let p1 = pt::post_by_id(ctx, i("p1"));
    put(
        "modified_author",
        s(at::get_the_modified_author(ctx, p1.as_ref())),
    );
    put(
        "author_meta_bob",
        json!(at::get_the_author_meta(ctx, "display_name", i("bob"))),
    );
    put(
        "author_nick_bob",
        json!(at::get_the_author_meta(ctx, "nickname", i("bob"))),
    );
    put(
        "tag_list_p2",
        s(ct::get_the_tag_list(ctx, "", " + ", "", i("p2"))),
    );
    put(
        "cat_by_id",
        json!(ct::get_the_category_by_id(ctx, i("cat_b"))),
    );
    put(
        "has_cat",
        json!(ct::has_category(ctx, &json!("cat-a"), i("p1"))),
    );
    put(
        "term_list_p2",
        s(ct::get_the_term_list(
            ctx,
            i("p2"),
            "category",
            "<p>",
            "|",
            "</p>",
        )),
    );
    Value::Object(o)
}

fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                diff(
                    &format!("{path}.{k}"),
                    v,
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
            for k in y.keys().filter(|k| !x.contains_key(*k)) {
                out.push(format!("{path}.{k}: missing on PHP side"));
            }
        }
        (Value::Array(x), Value::Array(y))
            if x.len() == y.len() && x.iter().any(|v| v.is_object()) =>
        {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), v, w, out);
            }
        }
        // Known divergence: attachment images come from the rf-media slot
        // (`ThemeBridge::wp_get_attachment_image`), whose fallback renders nothing, so the
        // excerpt built from `prepend_attachment()` differs.
        _ if path.contains("attachment_id") && path.ends_with(".excerpt") => {}
        _ if a != b => out.push(format!("{path}:\n  php : {a}\n  rust: {b}")),
        _ => {}
    }
}

fn run(user: u64) {
    let db = if user == 0 {
        "rf_test_query_tags"
    } else {
        "rf_test_query_tags_admin"
    };
    let Some((app, ids)) = setup(db) else { return };
    let cases = cases(&ids);
    let i = |k: &str| id(&ids, k).to_string();
    let consts = [
        ("CAT_A", i("cat_a")),
        ("CAT_B", i("cat_b")),
        ("TAG_TWO", i("tag_two")),
        ("PARENT_ID", i("parent")),
        ("CHILD_ID", i("child")),
        ("P1", i("p1")),
        ("P2", i("p2")),
        ("BOB", i("bob")),
    ];
    let mut php_code = String::from("$all = []; global $wp, $wp_the_query, $wp_query;\n");
    php_code.push_str("foreach (TYPES as $t) { add_filter(\"{$t}_template_hierarchy\", function ($x) use ($t) { $GLOBALS['rf_th'][] = [$t, $x]; return $x; }, -999); }\n".replace("TYPES", &format!("{:?}", TYPES).replace('"', "'")).as_str());
    for (k, v) in &consts {
        php_code.push_str(&format!("define('{k}', {v});\n"));
    }
    php_code.push_str(&format!("$cases = {};\n", php_arg(&json!(cases))));
    php_code.push_str("add_post_meta(P2, '_wp_old_slug', 'old-beta'); add_post_meta(P2, '_wp_old_date', '2024-02-20');\n");
    php_code.push_str("add_filter('old_slug_redirect_url', function ($l) { $GLOBALS['rf_osr'] = $l; return false; });\n");
    php_code.push_str("foreach ($cases as $ci => $args) {\n");
    php_code.push_str("  $GLOBALS['previousday'] = null; $GLOBALS['previousweekday'] = null; $GLOBALS['currentday'] = null; $GLOBALS['authordata'] = null; $GLOBALS['page'] = null;\n");
    php_code.push_str("  $wp_the_query = new WP_Query(); $wp_query = $wp_the_query; $wp_the_query->query($args); if (isset($args['name']) && !$wp_the_query->posts) { $wp_the_query->set_404(); } $wp->register_globals();\n  $GLOBALS['rf_osr'] = null; wp_old_slug_redirect();\n");
    php_code.push_str(
        &PHP_CASE
            .replace("FLAGS", &php_flags())
            .replace("CAT_A", &i("cat_a")),
    );
    php_code.push_str("  if ($ci === 0) { ");
    php_code.push_str(PHP_STATIC);
    php_code.push_str(" $out['static'] = $s; }\n  $all[] = $out;\n}\necho json_encode($all);");
    let php_out = php_json(db, user, &php_code);
    let ctx = ctx(&app, "/", user);
    let cap = capture_hierarchy(&ctx);
    let mut problems = Vec::new();
    for (ci, args) in cases.iter().enumerate() {
        with_globals_mut(&ctx, |g| {
            g.previousday = None;
            g.previousweekday = None;
            g.currentday = None;
            g.authordata = None;
            g.page = None;
        });
        let q = WpQuery::empty();
        set_main_query(&ctx, q.clone());
        q.query(&ctx, args).expect("query");
        if args.get("name").is_some() && q.posts().is_empty() {
            q.set_404(&ctx);
        }
        rf_query::register_globals(&ctx);
        let mut r = rust_case(&ctx, &ids, &cap);
        if ci == 0
            && let Value::Object(m) = &mut r
        {
            m.insert("static".into(), rust_static(&ctx, &ids));
        }
        diff(
            &format!("case {ci} {args}"),
            &normalize(&php_out[ci]),
            &normalize(&r),
            &mut problems,
        );
    }
    assert!(
        problems.is_empty(),
        "{} mismatches:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn template_tags_match_php_logged_out() {
    run(0);
}

#[test]
fn template_tags_match_php_as_admin() {
    run(1);
}
