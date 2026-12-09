//! More template-tag differential tests on a site with a static front page, a posts page,
//! a privacy-policy page, a page template, long / teaser / noteaser posts and revisions.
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

const EXTRA_FIXTURE: &str = r#"
$ids = IDS;
$mk = function($title,$date,$extra=[]) { return wp_insert_post(array_merge(['post_title'=>$title,'post_content'=>"Content of $title",'post_status'=>'publish','post_date'=>$date,'post_author'=>1],$extra)); };
$x = [];
$x['front'] = $mk('Front Page','2025-01-07 00:00:00',['post_type'=>'page','post_name'=>'front']);
$x['blog'] = $mk('Blog','2025-01-08 00:00:00',['post_type'=>'page','post_name'=>'blog']);
$x['privacy'] = $mk('Privacy Policy','2025-01-09 00:00:00',['post_type'=>'page','post_name'=>'privacy-policy']);
$x['tpl'] = $mk('Templated','2025-01-10 00:00:00',['post_type'=>'page','post_name'=>'templated','page_template'=>'templates/full-width.php']);
update_post_meta($x['tpl'], '_wp_page_template', 'templates/full-width.php');
$words = implode(' ', array_map(fn($i) => "word$i", range(1, 70)));
$x['long'] = $mk('Long & "quoted" <b>title</b>','2025-04-01 12:34:56',['post_content'=>"Intro text here.<!--more Read on!-->$words"]);
$x['noteaser'] = $mk('No teaser','2025-04-02 06:00:00',['post_content'=>"Teaser part<!--more--><!--noteaser-->Hidden rest"]);
$x['blocks'] = $mk('Blocky','2025-04-03 06:00:00',['post_content'=>"<!-- wp:paragraph -->\n<p>Block para one with <strong>bold</strong> text.</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->\n<p>Second para.</p>\n<!-- /wp:paragraph -->"]);
wp_update_post(['ID'=>$ids['p1'],'post_title'=>'Alpha apple','post_content'=>'apple banana split revised']);
add_post_meta($x['long'], 'mood', 'happy'); add_post_meta($x['long'], 'mood', 'sad'); add_post_meta($x['long'], '_hidden', 'x');
$revs = wp_get_post_revisions($ids['p1']); $x['rev'] = (int) array_key_first($revs);
global $wpdb; $wpdb->update($wpdb->posts, ['post_modified' => '2025-01-20 10:00:00', 'post_modified_gmt' => '2025-01-20 10:00:00'], ['ID' => $x['rev']]); clean_post_cache($x['rev']);
$wpdb->update($wpdb->posts, ['post_modified' => '2025-02-01 08:00:00', 'post_modified_gmt' => '2025-02-01 08:00:00'], ['ID' => $ids['p1']]); clean_post_cache($ids['p1']);
update_option('show_on_front','page'); update_option('page_on_front',$x['front']); update_option('page_for_posts',$x['blog']);
update_option('wp_page_for_privacy_policy',$x['privacy']);
update_option('blogdescription', 'Just & another <site>');
update_option('posts_per_page', 4);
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
        (
            "body_class_arr",
            "get_body_class(['one two', 'three'])",
            |c, _| json!(pt::get_body_class(c, &json!(["one two", "three"]))),
        ),
        ("archive_title", "get_the_archive_title()", |c, _| {
            json!(gt::get_the_archive_title(c))
        }),
        ("qoid", "get_queried_object_id()", |c, _| {
            json!(c::get_queried_object_id(c))
        }),
        ("spt", "single_post_title('» ', false)", |c, _| {
            s(gt::single_post_title(c, "» ", false))
        }),
        (
            "flags",
            "[is_home(), is_front_page(), is_page(), is_singular(), is_privacy_policy(), is_archive(), is_404(), is_paged(), is_page_template(), is_page_template('templates/full-width.php'), is_page(['blog', 'front']), is_singular('page'), is_single(), is_attachment()]",
            |c, _| {
                let n = Value::Null;
                json!([
                    c::is_home(c),
                    c::is_front_page(c),
                    c::is_page(c, &n),
                    c::is_singular(c, &n),
                    c::is_privacy_policy(c),
                    c::is_archive(c),
                    c::is_404(c),
                    c::is_paged(c),
                    pt::is_page_template(c, &n),
                    pt::is_page_template(c, &json!("templates/full-width.php")),
                    c::is_page(c, &json!(["blog", "front"])),
                    c::is_singular(c, &json!("page")),
                    c::is_single(c, &n),
                    c::is_attachment(c, &n)
                ])
            },
        ),
        (
            "cond_args",
            "[is_category(['cat-b', 'Nope']), is_category(IDS['cat_b']), is_category('Cat B'), is_category((string) IDS['cat_b']), is_tag('tag-one'), is_tag(['Tag One']), is_author('bob-b'), is_author(['Bob B']), is_author(IDS['bob']), is_author('bobby'), is_page('Blog'), is_page(IDS['blog']), is_page('blog'), is_page((string) IDS['front']), is_single(['Alpha apple', 'Long &amp; x']), is_single(IDS['long']), is_single('long-quoted-btitle-b'), is_singular(['post', 'page']), is_attachment('pic'), is_feed('rss2'), is_post_type_archive('post'), is_tax('category'), is_tax('post_format', 'aside'), is_tax('post_format', 'post-format-aside'), is_page([]), is_category([])]",
            |c, ids| {
                let id = |k: &str| json!(i(ids, k));
                json!([
                    c::is_category(c, &json!(["cat-b", "Nope"])),
                    c::is_category(c, &id("cat_b")),
                    c::is_category(c, &json!("Cat B")),
                    c::is_category(c, &json!(i(ids, "cat_b").to_string())),
                    c::is_tag(c, &json!("tag-one")),
                    c::is_tag(c, &json!(["Tag One"])),
                    c::is_author(c, &json!("bob-b")),
                    c::is_author(c, &json!(["Bob B"])),
                    c::is_author(c, &id("bob")),
                    c::is_author(c, &json!("bobby")),
                    c::is_page(c, &json!("Blog")),
                    c::is_page(c, &id("blog")),
                    c::is_page(c, &json!("blog")),
                    c::is_page(c, &json!(i(ids, "front").to_string())),
                    c::is_single(c, &json!(["Alpha apple", "Long &amp; x"])),
                    c::is_single(c, &id("long")),
                    c::is_single(c, &json!("long-quoted-btitle-b")),
                    c::is_singular(c, &json!(["post", "page"])),
                    c::is_attachment(c, &json!("pic")),
                    c::is_feed(c, &json!("rss2")),
                    c::is_post_type_archive(c, &json!("post")),
                    c::is_tax(c, &json!("category"), &Value::Null),
                    c::is_tax(c, &json!("post_format"), &json!("aside")),
                    c::is_tax(c, &json!("post_format"), &json!("post-format-aside")),
                    c::is_page(c, &json!([])),
                    c::is_category(c, &json!([]))
                ])
            },
        ),
        ("list_pages", "wp_list_pages(['echo' => 0])", |c, _| {
            json!(pt::wp_list_pages(c, &json!({"echo": 0})))
        }),
        (
            "list_pages2",
            "wp_list_pages(['echo' => 0, 'title_li' => '', 'exclude' => IDS['blog'], 'link_before' => '<span>', 'link_after' => '</span>', 'show_date' => 'modified', 'date_format' => 'Y', 'item_spacing' => 'discard', 'sort_column' => 'menu_order, post_title', 'sort_order' => 'DESC'])",
            |c, ids| {
                json!(pt::wp_list_pages(
                    c,
                    &json!({"echo": 0, "title_li": "", "exclude": i(ids, "blog"), "link_before": "<span>", "link_after": "</span>", "show_date": "modified", "date_format": "Y", "item_spacing": "discard", "sort_column": "menu_order, post_title", "sort_order": "DESC"})
                ))
            },
        ),
        (
            "list_pages3",
            "wp_list_pages(['echo' => 0, 'include' => [IDS['front'], IDS['blog']], 'title_li' => '<b>Pages</b>', 'authors' => '1', 'depth' => -1])",
            |c, ids| {
                json!(pt::wp_list_pages(
                    c,
                    &json!({"echo": 0, "include": [i(ids, "front"), i(ids, "blog")], "title_li": "<b>Pages</b>", "authors": "1", "depth": -1})
                ))
            },
        ),
        (
            "page_menu",
            "wp_page_menu(['echo' => false, 'show_home' => true])",
            |c, _| {
                json!(pt::wp_page_menu(
                    c,
                    &json!({"echo": false, "show_home": true})
                ))
            },
        ),
        (
            "page_menu2",
            "wp_page_menu(['echo' => false, 'show_home' => 'Start', 'menu_class' => 'nav', 'container' => 'nav', 'menu_id' => 'm1', 'before' => '<ol>', 'after' => '</ol>', 'depth' => 1])",
            |c, _| {
                json!(pt::wp_page_menu(
                    c,
                    &json!({"echo": false, "show_home": "Start", "menu_class": "nav", "container": "nav", "menu_id": "m1", "before": "<ol>", "after": "</ol>", "depth": 1})
                ))
            },
        ),
        (
            "page_menu_none",
            "wp_page_menu(['echo' => false, 'include' => '999999'])",
            |c, _| {
                json!(pt::wp_page_menu(
                    c,
                    &json!({"echo": false, "include": "999999"})
                ))
            },
        ),
        (
            "dropdown_pages",
            "wp_dropdown_pages(['echo' => 0, 'depth' => 2, 'name' => 'pid', 'id' => 'pidx', 'class' => 'c1', 'value_field' => 'post_name', 'selected' => 'child-page', 'show_option_no_change' => 'Same', 'option_none_value' => '-1', 'show_option_none' => 'None'])",
            |c, _| {
                json!(pt::wp_dropdown_pages(
                    c,
                    &json!({"echo": 0, "depth": 2, "name": "pid", "id": "pidx", "class": "c1", "value_field": "post_name", "selected": "child-page", "show_option_no_change": "Same", "option_none_value": "-1", "show_option_none": "None"})
                ))
            },
        ),
        (
            "dropdown_pages_empty",
            "wp_dropdown_pages(['echo' => 0, 'include' => '999999'])",
            |c, _| {
                json!(pt::wp_dropdown_pages(
                    c,
                    &json!({"echo": 0, "include": "999999"})
                ))
            },
        ),
        (
            "list_cats_depth",
            "wp_list_categories(['echo' => 0, 'depth' => 1, 'show_count' => true, 'orderby' => 'count', 'order' => 'DESC', 'hide_title_if_empty' => true])",
            |c, _| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "depth": 1, "show_count": true, "orderby": "count", "order": "DESC", "hide_title_if_empty": true}),
                ))
            },
        ),
        (
            "list_cats_child",
            "wp_list_categories(['echo' => 0, 'child_of' => IDS['cat_a'], 'separator' => ' | ', 'style' => 'none'])",
            |c, ids| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "child_of": i(ids, "cat_a"), "separator": " | ", "style": "none"}),
                ))
            },
        ),
        (
            "list_cats_none",
            "wp_list_categories(['echo' => 0, 'exclude_tree' => IDS['cat_a'], 'show_option_none' => 'Nothing', 'hide_empty' => 1, 'title_li' => ''])",
            |c, ids| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "exclude_tree": i(ids, "cat_a"), "show_option_none": "Nothing", "hide_empty": 1, "title_li": ""}),
                ))
            },
        ),
        (
            "list_cats_feedimg",
            "wp_list_categories(['echo' => 0, 'feed_image' => 'http://x/i.png', 'feed_type' => 'atom', 'number' => 1, 'use_desc_for_title' => 0])",
            |c, _| {
                s(ct::wp_list_categories(
                    c,
                    &json!({"echo": 0, "feed_image": "http://x/i.png", "feed_type": "atom", "number": 1, "use_desc_for_title": 0}),
                ))
            },
        ),
        (
            "dropdown_tags",
            "wp_dropdown_categories(['echo' => 0, 'taxonomy' => 'post_tag', 'name' => 'tg', 'class' => 'k', 'id' => 'tid', 'orderby' => 'name', 'show_option_none' => 'Pick', 'option_none_value' => '', 'aria_describedby' => 'desc'])",
            |c, _| {
                json!(ct::wp_dropdown_categories(
                    c,
                    &json!({"echo": 0, "taxonomy": "post_tag", "name": "tg", "class": "k", "id": "tid", "orderby": "name", "show_option_none": "Pick", "option_none_value": "", "aria_describedby": "desc"})
                ))
            },
        ),
        (
            "dropdown_none",
            "wp_dropdown_categories(['echo' => 0, 'include' => '999999', 'show_option_none' => 'Nada'])",
            |c, _| {
                json!(ct::wp_dropdown_categories(
                    c,
                    &json!({"echo": 0, "include": "999999", "show_option_none": "Nada"})
                ))
            },
        ),
        (
            "dropdown_none2",
            "wp_dropdown_categories(['echo' => 0, 'include' => '999999', 'hide_if_empty' => true])",
            |c, _| {
                json!(ct::wp_dropdown_categories(
                    c,
                    &json!({"echo": 0, "include": "999999", "hide_if_empty": true})
                ))
            },
        ),
        (
            "dropdown_depth",
            "wp_dropdown_categories(['echo' => 0, 'hierarchical' => true, 'depth' => 1, 'hide_empty' => false, 'show_count' => 1, 'selected' => IDS['cat_a']])",
            |c, ids| {
                json!(ct::wp_dropdown_categories(
                    c,
                    &json!({"echo": 0, "hierarchical": true, "depth": 1, "hide_empty": false, "show_count": 1, "selected": i(ids, "cat_a")})
                ))
            },
        ),
        (
            "cloud_sep",
            "wp_tag_cloud(['echo' => false, 'separator' => ' * ', 'unit' => 'em', 'smallest' => 1, 'largest' => 2.5, 'exclude' => IDS['tag_two']])",
            |c, ids| {
                ct::wp_tag_cloud(c, &json!({"echo": false, "separator": " * ", "unit": "em", "smallest": 1, "largest": 2.5, "exclude": i(ids, "tag_two")})).unwrap_or(Value::Null)
            },
        ),
        (
            "cloud_empty",
            "wp_tag_cloud(['echo' => false, 'include' => '999999'])",
            |c, _| {
                ct::wp_tag_cloud(c, &json!({"echo": false, "include": "999999"}))
                    .unwrap_or(Value::Null)
            },
        ),
        (
            "cloud_count",
            "wp_tag_cloud(['echo' => false, 'show_count' => true, 'orderby' => 'count', 'order' => 'ASC', 'number' => 0])",
            |c, _| {
                ct::wp_tag_cloud(c, &json!({"echo": false, "show_count": true, "orderby": "count", "order": "ASC", "number": 0})).unwrap_or(Value::Null)
            },
        ),
        (
            "arch_asc",
            "wp_get_archives(['echo' => 0, 'order' => 'ASC', 'limit' => 3, 'type' => 'monthly', 'format' => 'option', 'show_post_count' => 1])",
            |c, _| {
                s(gt::wp_get_archives(
                    c,
                    &json!({"echo": 0, "order": "ASC", "limit": 3, "type": "monthly", "format": "option", "show_post_count": 1}),
                ))
            },
        ),
        (
            "arch_year",
            "wp_get_archives(['echo' => 0, 'type' => 'daily', 'year' => 2025, 'monthnum' => 2])",
            |c, _| {
                s(gt::wp_get_archives(
                    c,
                    &json!({"echo": 0, "type": "daily", "year": 2025, "monthnum": 2}),
                ))
            },
        ),
        (
            "arch_pbp",
            "wp_get_archives(['echo' => 0, 'type' => 'postbypost', 'limit' => 3, 'before' => '-', 'after' => '+', 'format' => 'custom'])",
            |c, _| {
                s(gt::wp_get_archives(
                    c,
                    &json!({"echo": 0, "type": "postbypost", "limit": 3, "before": "-", "after": "+", "format": "custom"}),
                ))
            },
        ),
        (
            "arch_bad",
            "wp_get_archives(['echo' => 0, 'type' => 'bogus'])",
            |c, _| s(gt::wp_get_archives(c, &json!({"echo": 0, "type": "bogus"}))),
        ),
        ("cal", "get_calendar(['display' => false])", |c, _| {
            s(gt::get_calendar(c, &json!({"display": false})))
        }),
        (
            "cal_page",
            "get_calendar(['display' => false, 'post_type' => 'page', 'initial' => false])",
            |c, _| {
                s(gt::get_calendar(
                    c,
                    &json!({"display": false, "post_type": "page", "initial": false}),
                ))
            },
        ),
        ("pagenum", "get_pagenum_link(2)", |c, _| {
            json!(rf_query::links::get_pagenum_link(c, 2, true))
        }),
        (
            "paginate",
            "paginate_links(['total' => 5, 'current' => 3, 'prev_next' => false, 'end_size' => 2, 'mid_size' => 0, 'add_args' => ['foo' => 'b r'], 'add_fragment' => '#x', 'before_page_number' => '<i>', 'after_page_number' => '</i>'])",
            |c, _| {
                gt::paginate_links(c, &json!({"total": 5, "current": 3, "prev_next": false, "end_size": 2, "mid_size": 0, "add_args": {"foo": "b r"}, "add_fragment": "#x", "before_page_number": "<i>", "after_page_number": "</i>"})).unwrap_or(Value::Null)
            },
        ),
        (
            "paginate_arr",
            "paginate_links(['total' => 4, 'current' => 1, 'type' => 'array', 'base' => 'http://e.x/page/%#%/', 'format' => '', 'prev_text' => 'P', 'next_text' => 'N', 'aria_current' => 'step'])",
            |c, _| {
                gt::paginate_links(c, &json!({"total": 4, "current": 1, "type": "array", "base": "http://e.x/page/%#%/", "format": "", "prev_text": "P", "next_text": "N", "aria_current": "step"})).unwrap_or(Value::Null)
            },
        ),
        (
            "paginate_all",
            "paginate_links(['total' => 12, 'current' => 7, 'show_all' => true, 'type' => 'list'])",
            |c, _| {
                gt::paginate_links(
                    c,
                    &json!({"total": 12, "current": 7, "show_all": true, "type": "list"}),
                )
                .unwrap_or(Value::Null)
            },
        ),
        (
            "authors_args",
            "wp_list_authors(['echo' => false, 'show_fullname' => true, 'style' => 'none', 'exclude_admin' => false, 'orderby' => 'post_count', 'order' => 'DESC', 'optioncount' => 1])",
            |c, _| {
                json!(at::wp_list_authors(
                    c,
                    &json!({"echo": false, "show_fullname": true, "style": "none", "exclude_admin": false, "orderby": "post_count", "order": "DESC", "optioncount": 1})
                ))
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
            "feed_links_extra2",
            "(function() { ob_start(); feed_links_extra(['separator' => '|', 'singletitle' => '%3$s']); return ob_get_clean(); })()",
            |c, _| {
                cap(c, || {
                    gt::feed_links_extra(c, &json!({"separator": "|", "singletitle": "%3$s"}));
                })
            },
        ),
        (
            "feed_links",
            "(function() { ob_start(); feed_links(); return ob_get_clean(); })()",
            |c, _| {
                cap(c, || {
                    gt::feed_links(c, &Value::Null);
                })
            },
        ),
        (
            "feed_link",
            "[get_feed_link(), get_feed_link('comments_rss2'), get_feed_link('atom'), feed_content_type('atom')]",
            |c, _| {
                json!([
                    rf_query::links::get_feed_link(c, ""),
                    rf_query::links::get_feed_link(c, "comments_rss2"),
                    rf_query::links::get_feed_link(c, "atom"),
                    rf_query::links::feed_content_type(c, "atom")
                ])
            },
        ),
        (
            "search_links",
            "[get_search_link(), get_search_link('a b/c'), get_search_feed_link('x y', 'atom'), get_search_comments_feed_link()]",
            |c, _| {
                json!([
                    rf_query::links::get_search_link(c, ""),
                    rf_query::links::get_search_link(c, "a b/c"),
                    rf_query::links::get_search_feed_link(c, "x y", "atom"),
                    rf_query::links::get_search_comments_feed_link(c, "", "")
                ])
            },
        ),
        (
            "pcfl",
            "[get_post_comments_feed_link(IDS['front']), get_post_comments_feed_link(IDS['p1'], 'atom'), get_post_comments_feed_link(IDS['att']), get_post_type_archive_feed_link('post'), get_post_type_archive_feed_link('page')]",
            |c, ids| {
                json!([
                    rf_query::links::get_post_comments_feed_link(c, i(ids, "front"), ""),
                    rf_query::links::get_post_comments_feed_link(c, i(ids, "p1"), "atom"),
                    rf_query::links::get_post_comments_feed_link(c, i(ids, "att"), ""),
                    rf_query::links::get_post_type_archive_feed_link(c, "post", ""),
                    rf_query::links::get_post_type_archive_feed_link(c, "page", "")
                ])
            },
        ),
        (
            "rev_title",
            "[wp_post_revision_title(IDS['rev']), wp_post_revision_title(IDS['rev'], false), wp_post_revision_title(IDS['p1']), wp_post_revision_title(IDS['att'])]",
            |c, ids| {
                json!([
                    pt::wp_post_revision_title(c, i(ids, "rev"), true),
                    pt::wp_post_revision_title(c, i(ids, "rev"), false),
                    pt::wp_post_revision_title(c, i(ids, "p1"), true),
                    pt::wp_post_revision_title(c, i(ids, "att"), true)
                ])
            },
        ),
        (
            "rev_title_exp",
            "(function() use ($ids) { add_filter('pre_get_avatar', '__return_empty_string'); $r = [wp_post_revision_title_expanded($ids['rev']), wp_post_revision_title_expanded($ids['p1'], false)]; remove_filter('pre_get_avatar', '__return_empty_string'); return $r; })()",
            |c, ids| {
                json!([
                    pt::wp_post_revision_title_expanded(c, i(ids, "rev"), true),
                    pt::wp_post_revision_title_expanded(c, i(ids, "p1"), false)
                ])
            },
        ),
        (
            "list_revs",
            "(function() use ($ids) { add_filter('pre_get_avatar', '__return_empty_string'); ob_start(); wp_list_post_revisions($ids['p1']); wp_list_post_revisions($ids['p1'], 'revision'); $o = ob_get_clean(); remove_filter('pre_get_avatar', '__return_empty_string'); return $o; })()",
            |c, ids| {
                let p = pt::post_by_id(c, i(ids, "p1"));
                cap(c, || {
                    pt::wp_list_post_revisions(c, p.as_ref(), "all");
                    pt::wp_list_post_revisions(c, p.as_ref(), "revision");
                })
            },
        ),
        (
            "att_link",
            "[wp_get_attachment_link(IDS['att'], 'thumbnail', false, false, 'Txt'), wp_get_attachment_link(IDS['att'], 'none', true), wp_get_attachment_link(999999)]",
            |c, ids| {
                json!([
                    pt::wp_get_attachment_link(
                        c,
                        i(ids, "att"),
                        "thumbnail",
                        false,
                        false,
                        "Txt",
                        &Value::Null
                    ),
                    pt::wp_get_attachment_link(
                        c,
                        i(ids, "att"),
                        "none",
                        true,
                        false,
                        "",
                        &Value::Null
                    ),
                    pt::wp_get_attachment_link(
                        c,
                        999999,
                        "thumbnail",
                        false,
                        false,
                        "",
                        &Value::Null
                    )
                ])
            },
        ),
        (
            "search_form",
            "get_search_form(['echo' => false, 'aria_label' => 'Site \"x\"'])",
            |c, _| {
                json!(gt::get_search_form(
                    c,
                    &json!({"echo": false, "aria_label": "Site \"x\""})
                ))
            },
        ),
        (
            "search_form_x",
            "(function() { add_filter('search_form_format', fn() => 'xhtml'); $r = get_search_form(false); remove_all_filters('search_form_format'); return $r; })()",
            |c, _| {
                rf_core::hooks::add_filter(c, "search_form_format", "t", 10, |_, _, _| {
                    json!("xhtml")
                });
                let r = gt::get_search_form(c, &json!(false));
                rf_core::hooks::remove_filter(c, "search_form_format", "t", None);
                json!(r)
            },
        ),
        ("search_query", "get_search_query(false)", |c, _| {
            json!(gt::get_search_query(c, false))
        }),
        ("month_title", "single_month_title('-', false)", |c, _| {
            s(gt::single_month_title(c, "-", false))
        }),
        ("archive_desc", "get_the_archive_description()", |c, _| {
            json!(gt::get_the_archive_description(c))
        }),
    ]
}

fn loop_probes() -> Vec<(&'static str, &'static str, RustProbe)> {
    vec![
        ("id", "get_the_ID()", |c, _| json!(pt::get_the_id(c))),
        ("title", "get_the_title()", |c, _| {
            json!(pt::get_the_title(c, None))
        }),
        ("the_title", "the_title('<h1>', '</h1>', false)", |c, _| {
            s(pt::the_title(c, "<h1>", "</h1>", false))
        }),
        (
            "title_attr",
            "the_title_attribute(['echo' => false, 'before' => '[', 'after' => ']'])",
            |c, _| json!(pt::get_the_title_attribute(c, "[", "]", None)),
        ),
        ("post_class", "get_post_class(['a b', 'c'])", |c, _| {
            json!(pt::get_post_class(c, &json!(["a b", "c"]), None))
        }),
        ("content", "get_the_content()", |c, _| {
            json!(pt::get_the_content(c, None, false, None))
        }),
        ("content_more", "get_the_content('More &raquo;')", |c, _| {
            json!(pt::get_the_content(c, Some("More &raquo;"), false, None))
        }),
        ("content_strip", "get_the_content(null, true)", |c, _| {
            json!(pt::get_the_content(c, None, true, None))
        }),
        ("excerpt", "get_the_excerpt()", |c, _| {
            json!(pt::get_the_excerpt(c, None))
        }),
        ("has_excerpt", "has_excerpt()", |c, _| {
            json!(pt::has_excerpt(c, None))
        }),
        ("pw_required", "post_password_required()", |c, _| {
            json!(pt::post_password_required(c, None))
        }),
        (
            "weekday",
            "(function() { ob_start(); the_weekday(); return ob_get_clean(); })()",
            |c, _| cap(c, || gt::the_weekday(c)),
        ),
        (
            "weekday_date",
            "(function() { ob_start(); the_weekday_date('<', '>'); return ob_get_clean(); })()",
            |c, _| cap(c, || gt::the_weekday_date(c, "<", ">")),
        ),
        (
            "date_xml",
            "(function() { ob_start(); the_date_xml(); return ob_get_clean(); })()",
            |c, _| cap(c, || gt::the_date_xml(c)),
        ),
        ("mod_time", "get_the_modified_time('H:i')", |c, _| {
            s(gt::get_the_modified_time(c, "H:i", None))
        }),
        (
            "ptime",
            "get_post_time('l jS F Y', false, null, true)",
            |c, _| s(gt::get_post_time(c, "l jS F Y", false, None, true)),
        ),
        ("ptime_g", "get_post_modified_time('G', true)", |c, _| {
            s(gt::get_post_modified_time(c, "G", true, None, false))
        }),
        (
            "link_pages",
            "wp_link_pages(['echo' => 0, 'next_or_number' => 'next', 'before' => '<nav>', 'after' => '</nav>', 'separator' => ' | '])",
            |c, _| {
                json!(pt::wp_link_pages(
                    c,
                    &json!({"echo": 0, "next_or_number": "next", "before": "<nav>", "after": "</nav>", "separator": " | "})
                ))
            },
        ),
        (
            "link_pages2",
            "wp_link_pages(['echo' => 0, 'link_before' => '<b>', 'link_after' => '</b>', 'pagelink' => 'Page %', 'aria_current' => 'step'])",
            |c, _| {
                json!(pt::wp_link_pages(
                    c,
                    &json!({"echo": 0, "link_before": "<b>", "link_after": "</b>", "pagelink": "Page %", "aria_current": "step"})
                ))
            },
        ),
        ("custom", "post_custom('mood')", |c, _| {
            pt::post_custom(c, "mood")
        }),
        (
            "the_meta",
            "(function() { add_filter('deprecated_function_trigger_error', '__return_false'); ob_start(); the_meta(); return ob_get_clean(); })()",
            |c, _| {
                cap(c, || {
                    pt::the_meta(c);
                })
            },
        ),
        ("custom1", "post_custom('price')", |c, _| {
            pt::post_custom(c, "price")
        }),
        ("author_link", "get_the_author_link()", |c, _| {
            json!(at::get_the_author_link(c, true))
        }),
        ("tpl_slug", "get_page_template_slug()", |c, _| {
            json!(
                rf_query::post_template::post_by_id(c, pt::get_the_id(c).unwrap_or(0))
                    .map(|p| rf_query::template::get_page_template_slug(c, &p))
                    .unwrap_or_default()
            )
        }),
        ("pcfl", "get_post_comments_feed_link()", |c, _| {
            json!(rf_query::links::get_post_comments_feed_link(c, 0, ""))
        }),
        ("guid", "get_the_guid()", |c, _| {
            json!(pt::get_the_guid(c, None))
        }),
        ("new_day", "is_new_day()", |c, _| {
            json!(gt::is_new_day(c) as i64)
        }),
        ("parent", "has_post_parent()", |c, _| {
            json!(pt::has_post_parent(c, None))
        }),
    ]
}

fn cases(ids: &Value) -> Vec<Value> {
    let i = |k: &str| id(ids, k);
    vec![
        json!({}),
        json!({"page_id": i("front")}),
        json!({"pagename": "blog"}),
        json!({"pagename": "blog", "paged": 2}),
        json!({"page_id": i("privacy")}),
        json!({"pagename": "templated"}),
        json!({"pagename": "parent-page/child-page"}),
        json!({"p": i("long")}),
        json!({"p": i("noteaser")}),
        json!({"p": i("p6")}),
        json!({"p": i("p6"), "page": 2}),
        json!({"p": i("p7")}),
        json!({"cat": i("cat_b")}),
        json!({"s": "<script>\"x\"", "paged": 3}),
        json!({"m": "20250220"}),
        json!({"year": 2025, "monthnum": 4}),
        json!({"post_type": "page", "posts_per_page": -1, "orderby": "title", "order": "ASC"}),
        json!({"posts_per_page": 10}),
        json!({"p": i("p3")}),
        json!({"post_format": "post-format-aside"}),
        json!({"author": i("bob"), "paged": 2, "posts_per_page": 1}),
        json!({"tag": "tag-one"}),
        json!({"p": i("closed")}),
        json!({"attachment_id": i("att")}),
        json!({"s": "apple"}),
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
        "rf_test_query_extra"
    } else {
        "rf_test_query_extra_admin"
    };
    let Some((app, mut ids)) = setup(db) else {
        return;
    };
    let x = php_json(db, 1, &EXTRA_FIXTURE.replace("IDS", &php_arg(&ids)));
    if let (Value::Object(m), Value::Object(xm)) = (&mut ids, x) {
        m.extend(xm);
    }
    let cases = cases(&ids);
    let gp = global_probes();
    let lp = loop_probes();
    let mut php_code = format!(
        "$all = []; global $wp, $wp_the_query, $wp_query; $ids = {};\n$cases = {};\n",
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
fn extra_tags_match_php_logged_out() {
    run(0);
}

#[test]
fn extra_tags_match_php_as_admin() {
    run(1);
}
