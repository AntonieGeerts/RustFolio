//! `WP_Widget_Categories` (class-wp-widget-categories.php).

use crate::util::{__, arg, checked1, esc_attr, esc_url, get, isset, not_empty, parse_args, s, sanitize_text_field, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Categories;

/// `new WP_Widget_Categories()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_categories", "description": __(ctx, "A list or dropdown of categories."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Categories", "categories", &__(ctx, "Categories"), ops, json!({}), Arc::new(Categories))
}

impl WidgetImpl for Categories {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let default_title = __(ctx, "Categories");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let count = if not_empty(instance, "count") { "1" } else { "0" };
        let hierarchical = if not_empty(instance, "hierarchical") { "1" } else { "0" };
        let dropdown = not_empty(instance, "dropdown");
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let mut cat_args = json!({"orderby": "name", "show_count": count, "hierarchical": hierarchical});
        if dropdown {
            ctx.echo(&format!("<form action=\"{}\" method=\"get\">", esc_url(ctx, &rf_core::links::home_url(ctx, ""))));
            // `static $first_dropdown = true;`
            let first = crate::state::with_mut(ctx, |st| !std::mem::replace(&mut st.categories_first_dropdown_used, true));
            let dropdown_id = if first { "cat".to_string() } else { format!("{}-dropdown-{}", w.id_base, w.number_s()) };
            ctx.echo(&format!("<label class=\"screen-reader-text\" for=\"{}\">{}</label>", esc_attr(ctx, &dropdown_id), title));
            cat_args["show_option_none"] = json!(__(ctx, "Select Category"));
            cat_args["id"] = json!(dropdown_id);
            let a = apply_filters(ctx, "widget_categories_dropdown_args", cat_args, std::slice::from_ref(instance));
            rf_query::category_template::wp_dropdown_categories(ctx, &a);
            ctx.echo("</form>");
            let script = format!("\n{}\n\n\t\t\t", super::dropdown_script("\t\t\tif ( dropdown.value && parseInt( dropdown.value ) > 0 && dropdown instanceof HTMLSelectElement ) {\n\t\t\t\tdropdown.parentElement.submit();\n\t\t\t}\n", &dropdown_id));
            super::print_script(ctx, &script, "WP_Widget_Categories::widget");
        } else {
            let html5 = super::nav_open(ctx, &title, &default_title);
            ctx.echo("\n\t\t\t<ul>\n\t\t\t\t");
            cat_args["title_li"] = json!("");
            let a = apply_filters(ctx, "widget_categories_args", cat_args, std::slice::from_ref(instance));
            rf_query::category_template::wp_list_categories(ctx, &a);
            ctx.echo("\t\t\t</ul>\n\n\t\t\t");
            if html5 {
                ctx.echo("</nav>");
            }
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        for k in ["count", "hierarchical", "dropdown"] {
            instance.insert(k.into(), json!(if not_empty(new, k) { 1 } else { 0 }));
        }
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": ""})));
        let flag = |k: &str| json!(isset(&i, k) && truthy(get(&i, k)));
        ctx.echo(&super::title_p(ctx, w, &s(get(&i, "title"))));
        let mut out = String::from("\n\t\t<p>\n");
        let fields = [("dropdown", "Display as dropdown"), ("count", "Show post counts"), ("hierarchical", "Show hierarchy")];
        for (n, (k, label)) in fields.iter().enumerate() {
            let id = w.get_field_id(k);
            out.push_str(&t("\t\t\t<input type=\"checkbox\" class=\"checkbox\" id=\"@@\" name=\"@@\"@@ />\n\t\t\t<label for=\"@@\">@@</label>\n", &[&id, &w.get_field_name(k), &checked1(&flag(k)), &id, &__(ctx, label)]));
            out.push_str(if n < 2 { "\t\t\t<br />\n\n" } else { "\t\t</p>\n\t\t" });
        }
        ctx.echo(&out);
        Value::Null
    }
}
