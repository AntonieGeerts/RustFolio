//! The core widget classes (`wp-includes/widgets/*.php`).
//!
//! Each submodule holds one class: a [`crate::widget::WidgetImpl`] plus a constructor
//! registered by PHP class name in [`register_classes`]. The inline HTML of the PHP
//! templates is reproduced byte for byte (see [`crate::util::t`]).

use crate::util::{self, esc_attr, t, trim};
use crate::widget::{WidgetConstructor, WpWidget, register_widget_class};
use rf_core::{AppBuilder, Ctx};
use std::sync::Arc;

pub mod archives;
pub mod block;
pub mod calendar;
pub mod categories;
pub mod custom_html;
pub mod links;
pub mod media;
pub mod meta;
pub mod nav_menu;
pub mod pages;
pub mod recent_comments;
pub mod recent_posts;
pub mod rss;
pub mod search;
pub mod tag_cloud;
pub mod text;

/// Register every core widget class with the boot [`crate::widget::WidgetClassRegistry`].
pub fn register_classes(b: &mut AppBuilder) {
    type Ctor = fn(&Ctx) -> WpWidget;
    let classes: [(&str, Ctor); 19] = [
        ("WP_Widget_Pages", pages::new),
        ("WP_Widget_Calendar", calendar::new),
        ("WP_Widget_Archives", archives::new),
        ("WP_Widget_Links", links::new),
        ("WP_Widget_Media_Audio", media::new_audio),
        ("WP_Widget_Media_Image", media::new_image),
        ("WP_Widget_Media_Gallery", media::new_gallery),
        ("WP_Widget_Media_Video", media::new_video),
        ("WP_Widget_Meta", meta::new),
        ("WP_Widget_Search", search::new),
        ("WP_Widget_Text", text::new),
        ("WP_Widget_Categories", categories::new),
        ("WP_Widget_Recent_Posts", recent_posts::new),
        ("WP_Widget_Recent_Comments", recent_comments::new),
        ("WP_Widget_RSS", rss::new),
        ("WP_Widget_Tag_Cloud", tag_cloud::new),
        ("WP_Nav_Menu_Widget", nav_menu::new),
        ("WP_Widget_Custom_HTML", custom_html::new),
        ("WP_Widget_Block", block::new),
    ];
    for (class, f) in classes {
        let ctor: WidgetConstructor = Arc::new(f);
        register_widget_class(b, class, ctor);
    }
}

/// The common "Title:" paragraph of the widget forms (ids/names not escaped, as in most
/// core forms; they never contain characters `esc_attr()` would change).
pub(crate) const TITLE_P: &str = "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"widefat\" id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" />\n\t\t</p>\n";

/// Render [`TITLE_P`].
pub(crate) fn title_p(ctx: &Ctx, w: &WpWidget, title: &str) -> String {
    let id = w.get_field_id("title");
    t(TITLE_P, &[&id, &util::__(ctx, "Title:"), &id, &w.get_field_name("title"), &esc_attr(ctx, title)])
}

/// The `navigation_widgets_format` check + `<nav aria-label="…">` opener. Returns whether
/// the html5 format is used (the caller closes the `</nav>`).
pub(crate) fn nav_open(ctx: &Ctx, title: &str, default_title: &str) -> bool {
    if util::navigation_widgets_format(ctx) == "html5" {
        let title = trim(&util::strip_tags(title)).to_string();
        let aria_label = if !title.is_empty() && title != "0" { title } else { default_title.to_string() };
        ctx.echo(&format!("<nav aria-label=\"{}\">", esc_attr(ctx, &aria_label)));
        true
    } else {
        false
    }
}

/// `wp_print_inline_script_tag( wp_remove_surrounding_empty_script_tags( ob_get_clean() ) .
/// "\n//# sourceURL=" . rawurlencode( __METHOD__ ) )`.
pub(crate) fn print_script(ctx: &Ctx, buffered: &str, method: &str) {
    let data = format!("{}\n//# sourceURL={}", rf_assets::tags::wp_remove_surrounding_empty_script_tags(buffered), util::rawurlencode(method));
    rf_assets::tags::wp_print_inline_script_tag(ctx, &data, Default::default());
}

/// The dropdown helper script shared (modulo the change handler) by the Archives and
/// Categories widgets: `<script>( ( dropdownId ) => { … })( "id" );</script>`.
pub(crate) fn dropdown_script(on_change_body: &str, dropdown_id: &str) -> String {
    format!(
        "<script>\n( ( dropdownId ) => {{\n\tconst dropdown = document.getElementById( dropdownId );\n\tfunction onSelectChange() {{\n\t\tsetTimeout( () => {{\n\t\t\tif ( 'escape' === dropdown.dataset.lastkey ) {{\n\t\t\t\treturn;\n\t\t\t}}\n{on_change_body}\t\t}}, 250 );\n\t}}\n\tfunction onKeyUp( event ) {{\n\t\tif ( 'Escape' === event.key ) {{\n\t\t\tdropdown.dataset.lastkey = 'escape';\n\t\t}} else {{\n\t\t\tdelete dropdown.dataset.lastkey;\n\t\t}}\n\t}}\n\tfunction onClick() {{\n\t\tdelete dropdown.dataset.lastkey;\n\t}}\n\tdropdown.addEventListener( 'keyup', onKeyUp );\n\tdropdown.addEventListener( 'click', onClick );\n\tdropdown.addEventListener( 'change', onSelectChange );\n}})( {} );\n</script>",
        util::json_hex_tag_unescaped_slashes(&rf_core::Value::String(dropdown_id.to_string()))
    )
}
