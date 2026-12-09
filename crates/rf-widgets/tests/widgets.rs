//! Differential tests: sidebars, core widgets (display, form, update), the_widget(),
//! widget blocks and the admin widget controls vs PHP on the same DB copy.
//!
//! No classic theme is installed, so sidebars are registered programmatically on both
//! sides (same args, same order).

mod common;
use common::*;
use rf_core::{Ctx, Value, json};
use rf_widgets::{admin, api, widget};

const SEED: &str = r#"
$menu = wp_create_nav_menu( 'Main' );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Home', 'menu-item-url' => home_url( '/' ), 'menu-item-status' => 'publish' ) );
$p = wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-object-id' => 2, 'menu-item-status' => 'publish' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-title' => 'Child <em>link</em>', 'menu-item-url' => 'https://example.com/child', 'menu-item-parent-id' => $p, 'menu-item-status' => 'publish', 'menu-item-target' => '_blank', 'menu-item-attr-title' => 'Go', 'menu-item-classes' => 'special x', 'menu-item-xfn' => 'friend' ) );
wp_update_nav_menu_item( $menu, 0, array( 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-object-id' => 1, 'menu-item-status' => 'publish' ) );
update_option( 'widget_search', array( 2 => array( 'title' => 'Find <b>it</b>' ), 3 => array( 'title' => '' ), '_multiwidget' => 1 ) );
update_option( 'widget_pages', array( 2 => array( 'title' => 'Pages', 'sortby' => 'menu_order', 'exclude' => '' ), '_multiwidget' => 1 ) );
update_option( 'widget_archives', array( 2 => array( 'title' => 'Arch', 'count' => 1, 'dropdown' => 0 ), 3 => array( 'title' => '', 'count' => 0, 'dropdown' => 1 ), '_multiwidget' => 1 ) );
update_option( 'widget_categories', array( 2 => array( 'title' => 'Cats', 'count' => 1, 'hierarchical' => 1, 'dropdown' => 0 ), 3 => array( 'title' => 'C2', 'count' => 0, 'hierarchical' => 0, 'dropdown' => 1 ), '_multiwidget' => 1 ) );
update_option( 'widget_recent-posts', array( 2 => array( 'title' => '', 'number' => 3, 'show_date' => true ), '_multiwidget' => 1 ) );
update_option( 'widget_recent-comments', array( 2 => array( 'title' => 'RC', 'number' => 5 ), '_multiwidget' => 1 ) );
update_option( 'widget_meta', array( 2 => array( 'title' => '' ), '_multiwidget' => 1 ) );
update_option( 'widget_calendar', array( 2 => array( 'title' => 'Cal' ), '_multiwidget' => 1 ) );
update_option( 'widget_text', array( 2 => array( 'title' => 'Legacy', 'text' => "Line 1\nLine 2 & <b>x</b>", 'filter' => true ), 3 => array( 'title' => 'Visual', 'text' => "<p>Hello</p>\n\nWorld", 'filter' => true, 'visual' => true ), 4 => array( 'title' => '', 'text' => 'raw <i>t</i>', 'filter' => false ), '_multiwidget' => 1 ) );
update_option( 'widget_custom_html', array( 2 => array( 'title' => 'HTML', 'content' => '<div class="x">Raw & <b>bold</b></div>' ), '_multiwidget' => 1 ) );
update_option( 'widget_tag_cloud', array( 2 => array( 'title' => '', 'count' => 1, 'taxonomy' => 'category' ), '_multiwidget' => 1 ) );
update_option( 'widget_block', array( 2 => array( 'content' => '<!-- wp:paragraph --><p>Block para</p><!-- /wp:paragraph -->' ), 3 => array( 'content' => '<!-- wp:group --><div class="wp-block-group"><!-- wp:heading --><h2 class="wp-block-heading">In block widget</h2><!-- /wp:heading --></div><!-- /wp:group -->' ), 4 => array( 'content' => '<!-- wp:widget-group {"title":"Grouped"} --><!-- wp:paragraph --><p>Inside group</p><!-- /wp:paragraph --><!-- /wp:widget-group -->' ), '_multiwidget' => 1 ) );
update_option( 'widget_media_image', array( 2 => array( 'title' => 'Img', 'url' => 'http://127.0.0.1:8081/img.png', 'alt' => 'An image', 'size' => 'full', 'link_type' => 'custom', 'link_url' => 'https://example.com', 'width' => 100, 'height' => 50, 'caption' => 'Cap' ), '_multiwidget' => 1 ) );
update_option( 'widget_nav_menu', array( 2 => array( 'title' => 'Menu', 'nav_menu' => $menu ), '_multiwidget' => 1 ) );
update_option( 'widget_rss', array( 2 => array( 'title' => 'Feed', 'url' => 'http://127.0.0.1:9/feed', 'items' => 5 ), '_multiwidget' => 1 ) );
update_option( 'sidebars_widgets', array(
	'wp_inactive_widgets' => array( 'search-3' ),
	'sidebar-1' => array( 'search-2', 'pages-2', 'archives-2', 'archives-3', 'categories-2', 'categories-3', 'recent-posts-2', 'recent-comments-2', 'meta-2', 'calendar-2' ),
	'sidebar-2' => array( 'text-2', 'text-3', 'text-4', 'custom_html-2', 'tag_cloud-2', 'block-2', 'block-3', 'block-4', 'media_image-2', 'nav_menu-2', 'rss-2' ),
	'sidebar-3' => array(),
	'array_version' => 3,
) );
echo $menu;
"#;

const PHP_PRELUDE: &str = r#"
register_sidebar( array( 'name' => 'Sidebar One', 'id' => 'sidebar-1', 'description' => 'First <b>one</b>', 'before_widget' => '<section id="%1$s" class="widget %2$s">', 'after_widget' => '</section>', 'before_title' => '<h2 class="widget-title">', 'after_title' => '</h2>' ) );
register_sidebar( array( 'name' => 'Sidebar Two', 'id' => 'sidebar-2', 'before_sidebar' => '<div id="%1$s" class="bs %2$s">', 'after_sidebar' => '</div>', 'class' => 'two' ) );
register_sidebar( array( 'name' => 'Empty', 'id' => 'sidebar-3' ) );
"#;

fn rust_prelude(ctx: &Ctx) {
    api::register_sidebar(
        ctx,
        &json!({"name": "Sidebar One", "id": "sidebar-1", "description": "First <b>one</b>", "before_widget": "<section id=\"%1$s\" class=\"widget %2$s\">", "after_widget": "</section>", "before_title": "<h2 class=\"widget-title\">", "after_title": "</h2>"}),
    );
    api::register_sidebar(ctx, &json!({"name": "Sidebar Two", "id": "sidebar-2", "before_sidebar": "<div id=\"%1$s\" class=\"bs %2$s\">", "after_sidebar": "</div>", "class": "two"}));
    api::register_sidebar(ctx, &json!({"name": "Empty", "id": "sidebar-3"}));
}

fn b(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

fn sidebar_cases() -> Vec<Case> {
    let mut c: Vec<Case> = vec![];
    for (php_idx, idx) in [("'sidebar-1'", json!("sidebar-1")), ("'sidebar-2'", json!("sidebar-2")), ("'sidebar-3'", json!("sidebar-3")), ("'Sidebar Two'", json!("Sidebar Two")), ("1", json!(1)), ("'nope'", json!("nope"))] {
        let i2 = idx.clone();
        c.push(case(&format!("$r = dynamic_sidebar( {php_idx} ); echo '|', var_export( $r, true );"), move |ctx| {
            let r = api::dynamic_sidebar(ctx, &idx);
            ctx.echo(&format!("|{}", b(r)));
        }));
        c.push(case(&format!("echo var_export( is_active_sidebar( {php_idx} ), true );"), move |ctx| ctx.echo(b(api::is_active_sidebar(ctx, &i2)))));
    }
    c.push(case("echo json_encode( wp_get_sidebars_widgets() );", |ctx| ctx.echo(&serde_json::to_string(&api::wp_get_sidebars_widgets(ctx)).unwrap())));
    c.push(case("echo var_export( is_active_widget( false, false, 'search' ), true ), var_export( is_active_widget( false, false, 'search', false ), true ), var_export( is_active_widget( false, 'nav_menu-2' ), true ), var_export( is_active_widget( false, false, 'links' ), true );", |ctx| {
        let f = |v: Option<String>| v.map(|s| format!("'{s}'")).unwrap_or_else(|| "false".into());
        ctx.echo(&f(api::is_active_widget(ctx, None, None, Some("search"), true)));
        ctx.echo(&f(api::is_active_widget(ctx, None, None, Some("search"), false)));
        ctx.echo(&f(api::is_active_widget(ctx, None, Some("nav_menu-2"), None, true)));
        ctx.echo(&f(api::is_active_widget(ctx, None, None, Some("links"), true)));
    }));
    c.push(case("echo var_export( is_dynamic_sidebar(), true ), wp_find_widgets_sidebar( 'text-3' ), '|', wp_find_widgets_sidebar( 'search-3' );", |ctx| {
        ctx.echo(b(api::is_dynamic_sidebar(ctx)));
        ctx.echo(&api::wp_find_widgets_sidebar(ctx, "text-3").unwrap_or_default());
        ctx.echo("|");
        ctx.echo(&api::wp_find_widgets_sidebar(ctx, "search-3").unwrap_or_default());
    }));
    c.push(case("echo wp_render_widget( 'search-2', 'sidebar-1' ), wp_render_widget( 'search-3', 'wp_inactive_widgets' ), wp_render_widget( 'block-4', 'sidebar-1' );", |ctx| {
        ctx.echo(&api::wp_render_widget(ctx, "search-2", Some("sidebar-1")));
        ctx.echo(&api::wp_render_widget(ctx, "search-3", Some("wp_inactive_widgets")));
        ctx.echo(&api::wp_render_widget(ctx, "block-4", Some("sidebar-1")));
    }));
    c
}

#[test]
fn sidebars_and_widget_display() {
    let db = "rf_test_widgets_display";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    compare("sidebars (anonymous)", &app, db, "/", 0, true, PHP_PRELUDE, rust_prelude, &sidebar_cases());
    compare("sidebars (admin)", &app, db, "/?p=1", 1, true, PHP_PRELUDE, rust_prelude, &sidebar_cases());
}

fn the_widget_cases() -> Vec<Case> {
    let list: Vec<(&str, &str, Value, &str, Value)> = vec![
        ("WP_Widget_Search", "array()", json!({}), "array()", json!({})),
        ("WP_Widget_Meta", "array( 'title' => 'M' )", json!({"title": "M"}), "array( 'before_widget' => '<div class=\"w %s\">', 'before_title' => '<h3>', 'after_title' => '</h3>' )", json!({"before_widget": "<div class=\"w %s\">", "before_title": "<h3>", "after_title": "</h3>"})),
        ("WP_Widget_Archives", "array( 'dropdown' => 1, 'count' => 1 )", json!({"dropdown": 1, "count": 1}), "array()", json!({})),
        ("WP_Widget_Archives", "array()", json!({}), "array()", json!({})),
        ("WP_Widget_Calendar", "array()", json!({}), "array()", json!({})),
        ("WP_Widget_Calendar", "array( 'title' => 'Again' )", json!({"title": "Again"}), "array()", json!({})),
        ("WP_Widget_Categories", "array( 'dropdown' => 1, 'hierarchical' => 1 )", json!({"dropdown": 1, "hierarchical": 1}), "array()", json!({})),
        ("WP_Widget_Categories", "array( 'count' => 1 )", json!({"count": 1}), "array()", json!({})),
        ("WP_Widget_Pages", "array( 'sortby' => 'post_title', 'exclude' => '1,3' )", json!({"sortby": "post_title", "exclude": "1,3"}), "array()", json!({})),
        ("WP_Widget_Recent_Posts", "array( 'number' => 2, 'show_date' => 1 )", json!({"number": 2, "show_date": 1}), "array()", json!({})),
        ("WP_Widget_Recent_Comments", "array( 'number' => 0 )", json!({"number": 0}), "array()", json!({})),
        ("WP_Widget_Tag_Cloud", "array( 'taxonomy' => 'post_tag' )", json!({"taxonomy": "post_tag"}), "array()", json!({})),
        ("WP_Widget_Tag_Cloud", "array( 'taxonomy' => 'category', 'count' => 1, 'title' => '' )", json!({"taxonomy": "category", "count": 1, "title": ""}), "array()", json!({})),
        ("WP_Widget_Text", "array( 'text' => \"a\\n\\nb [caption]x[/caption]\", 'filter' => 'content', 'title' => 'T' )", json!({"text": "a\n\nb [caption]x[/caption]", "filter": "content", "title": "T"}), "array()", json!({})),
        ("WP_Widget_Text", "array( 'text' => \"a\\nb\", 'filter' => 1 )", json!({"text": "a\nb", "filter": 1}), "array()", json!({})),
        ("WP_Widget_Custom_HTML", "array( 'content' => '<p>x</p>', 'title' => 'C' )", json!({"content": "<p>x</p>", "title": "C"}), "array()", json!({})),
        ("WP_Widget_Block", "array( 'content' => '<!-- wp:paragraph --><p>P</p><!-- /wp:paragraph -->' )", json!({"content": "<!-- wp:paragraph --><p>P</p><!-- /wp:paragraph -->"}), "array()", json!({})),
        ("WP_Widget_Media_Image", "array( 'url' => 'http://127.0.0.1:8081/a.jpg', 'title' => 'Pic', 'link_type' => 'file', 'width' => 20, 'height' => 10 )", json!({"url": "http://127.0.0.1:8081/a.jpg", "title": "Pic", "link_type": "file", "width": 20, "height": 10}), "array()", json!({})),
        ("WP_Widget_Media_Audio", "array( 'url' => 'http://127.0.0.1:8081/a.mp3', 'title' => 'Snd' )", json!({"url": "http://127.0.0.1:8081/a.mp3", "title": "Snd"}), "array()", json!({})),
        ("WP_Widget_Media_Video", "array( 'url' => 'http://127.0.0.1:8081/a.mp4' )", json!({"url": "http://127.0.0.1:8081/a.mp4"}), "array()", json!({})),
        ("WP_Widget_Media_Gallery", "array( 'ids' => array() )", json!({"ids": []}), "array()", json!({})),
        ("WP_Nav_Menu_Widget", "array( 'nav_menu' => 'nope' )", json!({"nav_menu": "nope"}), "array()", json!({})),
        ("WP_Widget_RSS", "array( 'url' => 'http://127.0.0.1:9/x', 'show_summary' => 1 )", json!({"url": "http://127.0.0.1:9/x", "show_summary": 1}), "array()", json!({})),
        ("WP_Widget_Nope", "array()", json!({}), "array()", json!({})),
    ];
    list.into_iter()
        .map(|(class, pi, ri, pa, ra)| {
            let class_s = class.to_string();
            case(&format!("the_widget( '{class}', {pi}, {pa} );"), move |ctx| api::the_widget(ctx, &class_s, &ri, &ra))
        })
        .collect()
}

#[test]
fn the_widget_display() {
    let db = "rf_test_widgets_the_widget";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    compare("the_widget", &app, db, "/", 0, true, PHP_PRELUDE, rust_prelude, &the_widget_cases());
}

fn form_cases() -> Vec<Case> {
    let list: Vec<(&str, &str, Value)> = vec![
        ("search", "array( 'title' => 'S \"q\"' )", json!({"title": "S \"q\""})),
        ("pages", "array()", json!({})),
        ("pages", "array( 'sortby' => 'ID', 'exclude' => '4' )", json!({"sortby": "ID", "exclude": "4"})),
        ("archives", "array( 'count' => 1, 'dropdown' => 1 )", json!({"count": 1, "dropdown": 1})),
        ("categories", "array( 'hierarchical' => 1 )", json!({"hierarchical": 1})),
        ("recent-posts", "array( 'number' => 7, 'show_date' => true )", json!({"number": 7, "show_date": true})),
        ("recent-comments", "array()", json!({})),
        ("meta", "array( 'title' => 'x' )", json!({"title": "x"})),
        ("calendar", "array()", json!({})),
        ("tag_cloud", "array( 'taxonomy' => 'category' )", json!({"taxonomy": "category"})),
        ("tag_cloud", "array()", json!({})),
        ("text", "array( 'title' => 'T', 'text' => '<b>t</b>', 'filter' => true, 'visual' => true )", json!({"title": "T", "text": "<b>t</b>", "filter": true, "visual": true})),
        ("text", "array( 'title' => 'T', 'text' => 'legacy <script>x</script>', 'filter' => false )", json!({"title": "T", "text": "legacy <script>x</script>", "filter": false})),
        ("custom_html", "array( 'title' => 'H', 'content' => '<p>&amp;</p>' )", json!({"title": "H", "content": "<p>&amp;</p>"})),
        ("nav_menu", "array( 'title' => 'N' )", json!({"title": "N"})),
        ("rss", "array( 'url' => 'https://example.com/feed', 'items' => 3, 'show_date' => 1 )", json!({"url": "https://example.com/feed", "items": 3, "show_date": 1})),
        ("rss", "array()", json!({})),
        ("media_image", "array( 'url' => 'http://127.0.0.1:8081/i.png', 'alt' => 'A' )", json!({"url": "http://127.0.0.1:8081/i.png", "alt": "A"})),
        ("media_audio", "array()", json!({})),
        ("media_video", "array( 'url' => 'https://youtu.be/x' )", json!({"url": "https://youtu.be/x"})),
        ("media_gallery", "array( 'ids' => array( 1, 2 ) )", json!({"ids": [1, 2]})),
        ("block", "array( 'content' => '<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->' )", json!({"content": "<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->"})),
    ];
    list.into_iter()
        .map(|(id_base, pi, ri)| {
            let id = id_base.to_string();
            case(&format!("$w = $GLOBALS['wp_widget_factory']->get_widget_object( '{id_base}' ); $w->_set( 5 ); $r = $w->form( {pi} ); echo '|', var_export( $r, true );"), move |ctx| {
                let w = widget::get_widget_object(ctx, &id).expect("widget");
                w._set(json!(5));
                let r = w.imp.form(ctx, &w, &ri);
                ctx.echo(&format!("|{}", match r {
                    Value::Null => "NULL".to_string(),
                    Value::String(s) => format!("'{s}'"),
                    other => other.to_string(),
                }));
            })
        })
        .collect()
}

fn update_cases() -> Vec<Case> {
    let list: Vec<(&str, &str, Value, &str, Value)> = vec![
        ("search", "array( 'title' => ' <b>Hi</b> ' )", json!({"title": " <b>Hi</b> "}), "array( 'title' => 'old' )", json!({"title": "old"})),
        ("pages", "array( 'title' => 'P', 'sortby' => 'bogus', 'exclude' => '1, 2,x' )", json!({"title": "P", "sortby": "bogus", "exclude": "1, 2,x"}), "array()", json!({})),
        ("archives", "array( 'title' => 'A', 'count' => 'on' )", json!({"title": "A", "count": "on"}), "array()", json!({})),
        ("categories", "array( 'title' => 'C', 'dropdown' => '1' )", json!({"title": "C", "dropdown": "1"}), "array()", json!({})),
        ("recent-posts", "array( 'title' => 'R', 'number' => '4', 'show_date' => '1' )", json!({"title": "R", "number": "4", "show_date": "1"}), "array()", json!({})),
        ("recent-comments", "array( 'title' => 'R', 'number' => '-3' )", json!({"title": "R", "number": "-3"}), "array()", json!({})),
        ("meta", "array( 'title' => '<i>m</i>' )", json!({"title": "<i>m</i>"}), "array()", json!({})),
        ("calendar", "array( 'title' => 'c' )", json!({"title": "c"}), "array()", json!({})),
        ("tag_cloud", "array( 'title' => 't', 'count' => '1', 'taxonomy' => 'post_tag' )", json!({"title": "t", "count": "1", "taxonomy": "post_tag"}), "array()", json!({})),
        ("text", "array( 'title' => 'x', 'text' => '<script>a</script>b', 'filter' => 'content', 'visual' => 'on' )", json!({"title": "x", "text": "<script>a</script>b", "filter": "content", "visual": "on"}), "array()", json!({})),
        ("text", "array( 'title' => 'x', 'text' => 'b', 'filter' => '' )", json!({"title": "x", "text": "b", "filter": ""}), "array( 'visual' => true )", json!({"visual": true})),
        ("custom_html", "array( 'title' => 'x<b>', 'content' => '<script>a</script>' )", json!({"title": "x<b>", "content": "<script>a</script>"}), "array()", json!({})),
        ("nav_menu", "array( 'title' => 'n', 'nav_menu' => '3' )", json!({"title": "n", "nav_menu": "3"}), "array()", json!({})),
        ("rss", "array( 'url' => 'http://127.0.0.1:9/f', 'title' => 'T', 'items' => '30', 'show_author' => 1 )", json!({"url": "http://127.0.0.1:9/f", "title": "T", "items": "30", "show_author": 1}), "array()", json!({})),
        ("media_image", "array( 'url' => 'javascript:x', 'size' => 'huge', 'width' => '12', 'link_type' => 'post', 'alt' => '<b>a</b>' )", json!({"url": "javascript:x", "size": "huge", "width": "12", "link_type": "post", "alt": "<b>a</b>"}), "array()", json!({})),
        ("media_gallery", "array( 'ids' => '1,2', 'columns' => '4', 'link_type' => 'file' )", json!({"ids": "1,2", "columns": "4", "link_type": "file"}), "array()", json!({})),
        ("block", "array( 'content' => '<p onclick=\"x\">a</p>' )", json!({"content": "<p onclick=\"x\">a</p>"}), "array()", json!({})),
    ];
    list.into_iter()
        .map(|(id_base, pn, rn, po, ro)| {
            let id = id_base.to_string();
            case(&format!("$w = $GLOBALS['wp_widget_factory']->get_widget_object( '{id_base}' ); echo json_encode( $w->update( {pn}, {po} ), JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE );"), move |ctx| {
                let w = widget::get_widget_object(ctx, &id).expect("widget");
                let r = w.imp.update(ctx, &w, &rn, &ro);
                ctx.echo(&serde_json::to_string(&r).unwrap());
            })
        })
        .collect()
}

#[test]
fn widget_forms_and_updates() {
    let db = "rf_test_widgets_forms";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    compare("forms", &app, db, "/", 1, false, PHP_PRELUDE, rust_prelude, &form_cases());
    compare("updates (admin)", &app, db, "/", 1, false, PHP_PRELUDE, rust_prelude, &update_cases());
}

fn block_cases() -> Vec<Case> {
    let list = [
        "<!-- wp:legacy-widget {\"id\":\"search-2\"} /-->",
        "<!-- wp:legacy-widget {\"id\":\"meta-2\"} /-->",
        "<!-- wp:legacy-widget {\"idBase\":\"calendar\"} /-->",
        "<!-- wp:legacy-widget {\"idBase\":\"nope\"} /-->",
        "<!-- wp:legacy-widget /-->",
        "<!-- wp:legacy-widget {\"idBase\":\"search\",\"instance\":{\"encoded\":\"YToxOntzOjU6InRpdGxlIjtzOjI6IlhYIjt9\",\"hash\":\"bad\"}} /-->",
        "<!-- wp:widget-group {\"title\":\"G <b>x</b>\"} --><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:paragraph --><p>b</p><!-- /wp:paragraph --><!-- /wp:widget-group -->",
        "<!-- wp:widget-group --><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- /wp:widget-group -->",
    ];
    let mut c: Vec<Case> = list
        .iter()
        .map(|m| {
            let m2 = m.to_string();
            case(&format!("echo do_blocks( {} );", php_str(m)), move |ctx| ctx.echo(&rf_blocks::do_blocks(ctx, &m2)))
        })
        .collect();
    // A valid encoded instance (hash computed by each side with its own salts).
    c.push(case(
        "$s = serialize( array( 'title' => 'Enc' ) ); echo do_blocks( '<!-- wp:legacy-widget {\"idBase\":\"search\",\"instance\":{\"encoded\":\"' . base64_encode( $s ) . '\",\"hash\":\"' . wp_hash( $s ) . '\"}} /-->' );",
        |ctx| {
            let s = "a:1:{s:5:\"title\";s:3:\"Enc\";}";
            use base64::Engine;
            let enc = base64::engine::general_purpose::STANDARD.encode(s);
            let hash = rf_auth::salt::wp_hash(ctx, s, "auth");
            ctx.echo(&rf_blocks::do_blocks(ctx, &format!("<!-- wp:legacy-widget {{\"idBase\":\"search\",\"instance\":{{\"encoded\":\"{enc}\",\"hash\":\"{hash}\"}}}} /-->")));
        },
    ));
    // Non-strict base64_decode(): whitespace and missing padding are tolerated.
    c.push(case(
        "$s = serialize( array( 'title' => 'Loose' ) ); echo do_blocks( '<!-- wp:legacy-widget {\"idBase\":\"search\",\"instance\":{\"encoded\":\"' . rtrim( chunk_split( base64_encode( $s ), 8, ' ' ), ' =' ) . '\",\"hash\":\"' . wp_hash( $s ) . '\"}} /-->' );",
        |ctx| {
            let s = "a:1:{s:5:\"title\";s:5:\"Loose\";}";
            use base64::Engine;
            let enc = base64::engine::general_purpose::STANDARD.encode(s);
            let chunked: Vec<String> = enc.as_bytes().chunks(8).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
            let enc = chunked.join(" ").trim_end_matches([' ', '=']).to_string();
            let hash = rf_auth::salt::wp_hash(ctx, s, "auth");
            ctx.echo(&rf_blocks::do_blocks(ctx, &format!("<!-- wp:legacy-widget {{\"idBase\":\"search\",\"instance\":{{\"encoded\":\"{enc}\",\"hash\":\"{hash}\"}}}} /-->")));
        },
    ));
    c
}

#[test]
fn widget_blocks() {
    let db = "rf_test_widgets_blocks";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    compare("blocks", &app, db, "/", 0, false, PHP_PRELUDE, rust_prelude, &block_cases());
}

fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[test]
fn admin_widget_controls() {
    let db = "rf_test_widgets_admin";
    let Some((app, _)) = app_seeded(db, SEED) else { return };
    let prelude = format!("{PHP_PRELUDE} require_once ABSPATH . 'wp-admin/includes/widgets.php'; require_once ABSPATH . 'wp-admin/includes/template.php'; $GLOBALS['sidebars_widgets'] = wp_get_sidebars_widgets();");
    let cases = vec![
        case("wp_list_widget_controls( 'sidebar-1', 'Sidebar One' );", |ctx| admin::wp_list_widget_controls(ctx, "sidebar-1", "Sidebar One")),
        case("wp_list_widget_controls( 'sidebar-3' );", |ctx| admin::wp_list_widget_controls(ctx, "sidebar-3", "")),
        case("echo next_widget_id_number( 'search' ), next_widget_id_number( 'zzz' );", |ctx| ctx.echo(&format!("{}{}", admin::next_widget_id_number(ctx, "search"), admin::next_widget_id_number(ctx, "zzz")))),
        case("wp_list_widgets();", admin::wp_list_widgets),
    ];
    compare("admin controls", &app, db, "/", 1, false, &prelude, |ctx| {
        rust_prelude(ctx);
        api::set_sidebars_widgets_global(ctx, api::wp_get_sidebars_widgets(ctx));
    }, &cases);
}
