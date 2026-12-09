//! `WP_Widget_Meta` (class-wp-widget-meta.php) and the general-template helpers it uses
//! (`wp_register()`, `wp_loginout()`, `wp_meta()`).

use crate::util::{__, arg, esc_url, get, not_empty, parse_args, s, sanitize_text_field, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Meta;

/// `new WP_Widget_Meta()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_meta", "description": __(ctx, "Login, RSS, &amp; WordPress.org links."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Meta", "meta", &__(ctx, "Meta"), ops, json!({}), Arc::new(Meta))
}

/// `wp_loginout( $redirect, false )`.
pub fn wp_loginout(ctx: &Ctx, redirect: &str) -> String {
    let link = if !rf_models::users::is_user_logged_in(ctx) {
        format!("<a href=\"{}\">{}</a>", esc_url(ctx, &rf_core::links::wp_login_url(ctx, redirect, false)), __(ctx, "Log in"))
    } else {
        format!("<a href=\"{}\">{}</a>", esc_url(ctx, &rf_auth::nonces::wp_logout_url(ctx, redirect)), __(ctx, "Log out"))
    };
    s(&apply_filters(ctx, "loginout", json!(link), &[]))
}

/// `wp_register( $before, $after, false )`.
pub fn wp_register(ctx: &Ctx, before: &str, after: &str) -> String {
    let link = if !rf_models::users::is_user_logged_in(ctx) {
        if rf_core::php::truthy(&rf_core::options::get_option(ctx, "users_can_register")) {
            format!("{before}<a href=\"{}\">{}</a>{after}", esc_url(ctx, &rf_rewrite::canonical::wp_registration_url(ctx)), __(ctx, "Register"))
        } else {
            String::new()
        }
    } else if crate::util::current_user_can(ctx, "read") {
        format!("{before}<a href=\"{}\">{}</a>{after}", rf_core::links::admin_url(ctx, ""), __(ctx, "Site Admin"))
    } else {
        String::new()
    };
    s(&apply_filters(ctx, "register", json!(link), &[]))
}

/// `wp_meta()`.
pub fn wp_meta(ctx: &Ctx) {
    do_action(ctx, "wp_meta", &[]);
}

impl WidgetImpl for Meta {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let default_title = __(ctx, "Meta");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        ctx.echo(&arg(args, "before_widget"));
        if rf_core::php::truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let html5 = super::nav_open(ctx, &title, &default_title);
        ctx.echo("\n\t\t<ul>\n\t\t\t");
        ctx.echo(&wp_register(ctx, "<li>", "</li>"));
        ctx.echo(&t(
            "\t\t\t<li>@@</li>\n\t\t\t<li><a href=\"@@\">@@</a></li>\n\t\t\t<li><a href=\"@@\">@@</a></li>\n\n\t\t\t",
            &[
                &wp_loginout(ctx, ""),
                &esc_url(ctx, &rf_core::bloginfo::get_bloginfo(ctx, "rss2_url", "raw")),
                &__(ctx, "Entries feed"),
                &esc_url(ctx, &rf_core::bloginfo::get_bloginfo(ctx, "comments_rss2_url", "raw")),
                &__(ctx, "Comments feed"),
            ],
        ));
        let powered = format!("<li><a href=\"{}\">{}</a></li>", esc_url(ctx, &__(ctx, "https://wordpress.org/")), __(ctx, "WordPress.org"));
        ctx.echo(&s(&apply_filters(ctx, "widget_meta_poweredby", json!(powered), std::slice::from_ref(instance))));
        wp_meta(ctx);
        ctx.echo("\n\t\t</ul>\n\n\t\t");
        if html5 {
            ctx.echo("</nav>");
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": ""})));
        ctx.echo(&format!("{}\t\t", super::title_p(ctx, w, &s(get(&i, "title")))));
        Value::Null
    }
}
