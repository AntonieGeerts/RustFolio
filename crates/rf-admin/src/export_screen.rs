//! `wp-admin/export.php`: the export form and the `?download` WXR response
//! (`export_wp()` lives in [`crate::export`]).

use crate::bootstrap::*;
use crate::dropdowns::{wp_dropdown_categories, wp_dropdown_users};
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::submit_button;
use crate::util::*;
use rf_core::hooks::{add_action, apply_filters, do_action};
use rf_core::{Ctx, Response, RfResult, Value, json};

/// `export_add_js()`: the export-filters toggle script (hooked on `admin_head`).
pub fn export_add_js(ctx: &Ctx) {
    ctx.echo("<script>\n\tjQuery( function($) {\n\t\tvar form = $('#export-filters'),\n\t\t\tfilters = form.find('.export-filters');\n\t\tfilters.hide();\n\t\tform.find('input:radio').on( 'change', function() {\n\t\t\tfilters.slideUp('fast');\n\t\t\tswitch ( $(this).val() ) {\n\t\t\t\tcase 'attachment': $('#attachment-filters').slideDown(); break;\n\t\t\t\tcase 'posts': $('#post-filters').slideDown(); break;\n\t\t\t\tcase 'pages': $('#page-filters').slideDown(); break;\n\t\t\t}\n\t\t});\n\t} );\n</script>\n\t");
}

/// `export_date_options( $post_type )`: one `<option>` per month with content of the type.
pub fn export_date_options(ctx: &Ctx, post_type: &str) -> RfResult<()> {
    let sql = format!(
        "SELECT DISTINCT YEAR( post_date ) AS year, MONTH( post_date ) AS month\n\t\t\tFROM {}\n\t\t\tWHERE post_type = ? AND post_status != 'auto-draft'\n\t\t\tORDER BY post_date DESC",
        ctx.db().posts()
    );
    let months = ctx.db().get_results(&sql, (post_type,))?;
    if months.is_empty() || (months.len() == 1 && months[0].i64("month") == 0) {
        return Ok(());
    }
    let locale = rf_l10n::locale::wp_locale(ctx);
    for d in &months {
        if d.i64("year") == 0 {
            continue;
        }
        let month = rf_l10n::locale::zeroise(d.s("month"), 2);
        ctx.echo(&format!("<option value=\"{}\">{} {}</option>", esc_attr(ctx, &format!("{}-{month}", d.s("year"))), locale.get_month(&month), d.s("year")));
    }
    Ok(())
}

/// The `$args` `export.php?download` passes to `export_wp()` (before `export_args`).
fn download_args(ctx: &Ctx) -> Value {
    let g = |k: &str| get(ctx, k).unwrap_or_default();
    let t = |k: &str| {
        let v = g(k);
        !v.is_empty() && v != "0"
    };
    let int = |k: &str| rf_core::php::value_intval(&json!(g(k)));
    let mut a = rf_core::Map::new();
    let content = get(ctx, "content");
    let dated = |a: &mut rf_core::Map<String, Value>, p: &str| {
        if t(&format!("{p}_start_date")) || t(&format!("{p}_end_date")) {
            a.insert("start_date".into(), json!(g(&format!("{p}_start_date"))));
            a.insert("end_date".into(), json!(g(&format!("{p}_end_date"))));
        }
    };
    match content.as_deref() {
        None | Some("all") => {
            a.insert("content".into(), json!("all"));
        }
        Some("posts") => {
            a.insert("content".into(), json!("post"));
            if t("cat") {
                a.insert("category".into(), json!(int("cat")));
            }
            if t("post_author") {
                a.insert("author".into(), json!(int("post_author")));
            }
            dated(&mut a, "post");
            if t("post_status") {
                a.insert("status".into(), json!(g("post_status")));
            }
        }
        Some("pages") => {
            a.insert("content".into(), json!("page"));
            if t("page_author") {
                a.insert("author".into(), json!(int("page_author")));
            }
            dated(&mut a, "page");
            if t("page_status") {
                a.insert("status".into(), json!(g("page_status")));
            }
        }
        Some("attachment") => {
            a.insert("content".into(), json!("attachment"));
            dated(&mut a, "attachment");
        }
        Some(other) => {
            a.insert("content".into(), json!(other));
        }
    }
    Value::Object(a)
}

fn status_options(ctx: &Ctx) {
    for st in rf_models::post_types::get_post_stati_objects(ctx, &json!({"internal": false}), "and") {
        ctx.echo(&format!("\t\t\t<option value=\"{}\">{}</option>\n\t\t\t", esc_attr(ctx, &st.name), esc_html(ctx, &st.label)));
    }
}

fn date_range(ctx: &Ctx, p: &str, post_type: &str) -> RfResult<()> {
    let ids = p.replace('_', "-");
    ctx.echo(&format!(
        "\t\t<fieldset>\n\t\t<legend class=\"screen-reader-text\">\n\t\t\t{}\t\t</legend>\n\t\t<label for=\"{ids}-start-date\" class=\"label-responsive\">{}</label>\n\t\t<select name=\"{p}_start_date\" id=\"{ids}-start-date\">\n\t\t\t<option value=\"0\">{}</option>\n\t\t\t",
        __(ctx, "Date range:"),
        __(ctx, "Start date:"),
        __(ctx, "&mdash; Select &mdash;")
    ));
    export_date_options(ctx, post_type)?;
    ctx.echo(&format!(
        "\t\t</select>\n\t\t<label for=\"{ids}-end-date\" class=\"label-responsive\">{}</label>\n\t\t<select name=\"{p}_end_date\" id=\"{ids}-end-date\">\n\t\t\t<option value=\"0\">{}</option>\n\t\t\t",
        __(ctx, "End date:"),
        __(ctx, "&mdash; Select &mdash;")
    ));
    export_date_options(ctx, post_type)?;
    ctx.echo("\t\t</select>\n\t\t</fieldset>\n\t</li>\n");
    Ok(())
}

fn authors_dropdown(ctx: &Ctx, post_type: &str, name: &str) -> RfResult<()> {
    let authors = ctx.db().get_col(&format!("SELECT DISTINCT post_author FROM {} WHERE post_type = '{post_type}'", ctx.db().posts()), ())?;
    ctx.echo(&format!("\t<li>\n\t\t<label><span class=\"label-responsive\">{}</span>\n\t\t", __(ctx, "Authors:")));
    // An empty `include` array means "no restriction" to WP_User_Query, as in PHP.
    wp_dropdown_users(
        ctx,
        &json!({"include": authors, "name": name, "multi": true, "show_option_all": __(ctx, "All"), "show": "display_name_with_login"}),
    );
    ctx.echo("\t\t</label>\n\t</li>\n");
    Ok(())
}

/// `wp-admin/export.php`.
pub fn export_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "export") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to export the content of this site.")));
    }
    let title = __(ctx, "Export");
    crate::state::set_title(ctx, &title);
    add_action(ctx, "admin_head", "export_add_js", 10, |ctx: &Ctx, _: &[Value]| export_add_js(ctx));
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "You can export a file of your site&#8217;s content in order to import it into another installation or platform. The export file will be an XML file format called WXR. Posts, pages, comments, custom fields, categories, and tags can be included. You can choose for the WXR file to include only certain posts or pages by setting the dropdown filters to limit the export by category, author, date range by month, or publishing status."),
            __(ctx, "Once generated, your WXR file can be imported by another WordPress site or by another blogging platform able to access this format.")
        )));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/tools-export-screen/\">Documentation on Export</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    if get(ctx, "download").is_some() {
        let args = apply_filters(ctx, "export_args", download_args(ctx), &[]);
        return crate::export::export_wp(ctx, &args);
    }
    admin_header(ctx)?;
    ctx.echo(&format!(
        "\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<p>{}</p>\n<p>{}</p>\n<p>{}</p>\n\n<h2>{}</h2>\n<form method=\"get\" id=\"export-filters\">\n<fieldset>\n<legend class=\"screen-reader-text\">\n\t{}</legend>\n<input type=\"hidden\" name=\"download\" value=\"true\" />\n<p><label><input type=\"radio\" name=\"content\" value=\"all\" checked=\"checked\" aria-describedby=\"all-content-desc\" /> {}</label></p>\n<p class=\"description\" id=\"all-content-desc\">{}</p>\n\n<p><label><input type=\"radio\" name=\"content\" value=\"posts\" /> {}</label></p>\n<ul id=\"post-filters\" class=\"export-filters\">\n\t<li>\n\t\t<label><span class=\"label-responsive\">{}</span>\n\t\t",
        esc_html(ctx, &title),
        __(ctx, "When you click the button below WordPress will create an XML file for you to save to your computer."),
        __(ctx, "This format, which is called WordPress eXtended RSS or WXR, will contain your posts, pages, comments, custom fields, categories, and tags."),
        __(ctx, "Once you&#8217;ve saved the download file, you can use the Import function in another WordPress installation to import the content from this site."),
        __(ctx, "Choose what to export"),
        __(ctx, "Content to export"),
        __(ctx, "All content"),
        __(ctx, "This will contain all of your posts, pages, comments, custom fields, terms, navigation menus, and custom posts."),
        _x(ctx, "Posts", "post type general name"),
        __(ctx, "Categories:")
    ));
    wp_dropdown_categories(ctx, &json!({"show_option_all": __(ctx, "All")}));
    ctx.echo("\t\t</label>\n\t</li>\n");
    authors_dropdown(ctx, "post", "post_author")?;
    ctx.echo("\t<li>\n");
    date_range(ctx, "post", "post")?;
    let status_open = |ctx: &Ctx, p: &str| {
        ctx.echo(&format!(
            "\t<li>\n\t\t<label for=\"{p}-status\" class=\"label-responsive\">{}</label>\n\t\t<select name=\"{p}_status\" id=\"{p}-status\">\n\t\t\t<option value=\"0\">{}</option>\n\t\t\t",
            __(ctx, "Status:"),
            __(ctx, "All")
        ));
        status_options(ctx);
        ctx.echo("\t\t</select>\n\t</li>\n</ul>\n\n");
    };
    status_open(ctx, "post");
    ctx.echo(&format!("<p><label><input type=\"radio\" name=\"content\" value=\"pages\" /> {}</label></p>\n<ul id=\"page-filters\" class=\"export-filters\">\n", __(ctx, "Pages")));
    authors_dropdown(ctx, "page", "page_author")?;
    ctx.echo("\t<li>\n");
    date_range(ctx, "page", "page")?;
    status_open(ctx, "page");
    for pt in rf_models::post_types::get_post_types_objects(ctx, &json!({"_builtin": false, "can_export": true}), "and") {
        ctx.echo(&format!("<p><label><input type=\"radio\" name=\"content\" value=\"{}\" /> {}</label></p>\n", esc_attr(ctx, &pt.name), esc_html(ctx, &pt.label)));
    }
    ctx.echo(&format!("\n<p><label><input type=\"radio\" name=\"content\" value=\"attachment\" /> {}</label></p>\n<ul id=\"attachment-filters\" class=\"export-filters\">\n\t<li>\n", __(ctx, "Media")));
    date_range(ctx, "attachment", "attachment")?;
    ctx.echo("</ul>\n\n</fieldset>\n");
    do_action(ctx, "export_filters", &[]);
    ctx.echo("\n");
    submit_button(ctx, &__(ctx, "Download Export File"), "primary", "submit", true, None);
    ctx.echo("</form>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
