//! `WP_Application_Passwords_List_Table`
//! (wp-admin/includes/class-wp-application-passwords-list-table.php) and
//! `wp_is_site_protected_by_basic_auth()` (wp-includes/load.php).

use crate::list_table::{Cell, ListTable, ListTableBase, base_handle_row_actions};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, RfResult, Value, json};

/// `wp_is_site_protected_by_basic_auth( $context )`: `$_SERVER['PHP_AUTH_USER']`/`PHP_AUTH_PW`
/// non-empty, then the `wp_is_site_protected_by_basic_auth` filter.
pub fn wp_is_site_protected_by_basic_auth(ctx: &Ctx, context: &str) -> bool {
    let context = if !context.is_empty() {
        context.to_string()
    } else if crate::state::pagenow(ctx) == "wp-login.php" {
        "login".into()
    } else if ctx.is_admin() {
        "admin".into()
    } else {
        "front".into()
    };
    let is_protected = rf_auth::authenticate::php_auth_credentials(ctx).is_some_and(|(u, p)| !u.is_empty() || !p.is_empty());
    truthy(&apply_filters(ctx, "wp_is_site_protected_by_basic_auth", json!(is_protected), &[json!(context)]))
}

/// `WP_Application_Passwords_List_Table`.
pub struct WpApplicationPasswordsListTable {
    base: ListTableBase,
    /// `$this->items`.
    pub items: Vec<Value>,
}

/// `WP_Application_Passwords_List_Table::get_columns()`.
fn columns(ctx: &Ctx) -> IndexMap<String, String> {
    let mut c = IndexMap::new();
    c.insert("name".into(), __(ctx, "Name"));
    c.insert("created".into(), __(ctx, "Created"));
    c.insert("last_used".into(), __(ctx, "Last Used"));
    c.insert("last_ip".into(), __(ctx, "Last IP"));
    c.insert("revoke".into(), __(ctx, "Revoke"));
    c
}

impl WpApplicationPasswordsListTable {
    /// `_get_list_table( 'WP_Application_Passwords_List_Table', array( 'screen' => 'application-passwords-user' ) )`.
    pub fn new(ctx: &Ctx) -> Self {
        let base = ListTableBase::new(ctx, "", "", false, Some("application-passwords-user"), columns(ctx));
        WpApplicationPasswordsListTable { base, items: Vec::new() }
    }

    /// `prepare_items()`: the user's application passwords, newest first.
    pub fn prepare_items(&mut self, ctx: &Ctx, user_id: u64) -> RfResult<()> {
        let mut items = rf_auth::app_passwords::ApplicationPasswords::get_user_application_passwords(ctx, user_id)?;
        items.reverse();
        self.items = items;
        Ok(())
    }

    fn date_col(ctx: &Ctx, v: &Value) -> String {
        if !truthy(v) {
            "&mdash;".into()
        } else {
            rf_l10n::date::date_i18n(ctx, &__(ctx, "F j, Y"), Some(value_intval(v)), false)
        }
    }

    /// `column_{$name}()` / `column_default()`.
    fn column(&self, ctx: &Ctx, item: &Value, column_name: &str) -> String {
        match column_name {
            "name" => esc_html(ctx, &to_php_string(&item["name"])),
            "created" => Self::date_col(ctx, &item["created"]),
            "last_used" => Self::date_col(ctx, &item["last_used"]),
            "last_ip" => {
                if truthy(&item["last_ip"]) {
                    to_php_string(&item["last_ip"])
                } else {
                    "&mdash;".into()
                }
            }
            "revoke" => {
                let name = format!("revoke-application-password-{}", to_php_string(&item["uuid"]));
                format!(
                    "<button type=\"button\" name=\"{0}\" id=\"{0}\" class=\"button delete\" aria-label=\"{1}\">{2}</button>",
                    esc_attr(ctx, &name),
                    esc_attr(ctx, &sprintf(&__(ctx, "Revoke \"%s\""), &[&to_php_string(&item["name"])])),
                    __(ctx, "Revoke")
                )
            }
            _ => {
                let id = self.base.screen_id();
                ctx.capture(|| do_action(ctx, &format!("manage_{id}_custom_column"), &[json!(column_name), item.clone()]))
            }
        }
    }

    /// `single_row( $item )`.
    fn single_row(&mut self, ctx: &Ctx, item: &Value) {
        ctx.echo(&format!("<tr data-uuid=\"{}\">", esc_attr(ctx, &to_php_string(&item["uuid"]))));
        let cells: IndexMap<String, String> = columns_of(self, ctx).into_iter().map(|c| {
            let s = self.column(ctx, item, &c);
            (c, s)
        }).collect();
        self.single_row_columns(
            ctx,
            "",
            &mut |name, _, _, _| Cell::Content(cells.get(name).cloned().unwrap_or_default()),
            &mut |name, primary| base_handle_row_actions(ctx, name, primary),
        );
        ctx.echo("</tr>");
    }

    /// `print_js_template_row()`.
    pub fn print_js_template_row(&mut self, ctx: &Ctx) {
        let info = self.get_column_info(ctx);
        ctx.echo("<tr data-uuid=\"{{ data.uuid }}\">");
        let fmt = rf_core::util::wp_json_encode(&json!(__(ctx, "F j, Y")));
        for (column_name, display_name) in &info.columns {
            let is_primary = info.primary == *column_name;
            let mut classes = format!("{column_name} column-{column_name}");
            if is_primary {
                classes.push_str(" has-row-actions column-primary");
            }
            if info.hidden.contains(column_name) {
                classes.push_str(" hidden");
            }
            ctx.echo(&format!(
                "<td class=\"{}\" data-colname=\"{}\">",
                esc_attr(ctx, &classes),
                esc_attr(ctx, &wp_strip_all_tags(display_name))
            ));
            match column_name.as_str() {
                "name" => ctx.echo("{{ data.name }}"),
                "created" => ctx.echo(&format!("<# print( wp.date.dateI18n( {fmt}, data.created ) ) #>")),
                "last_used" => ctx.echo(&format!("<# print( data.last_used !== null ? wp.date.dateI18n( {fmt}, data.last_used ) : '—' ) #>")),
                "last_ip" => ctx.echo("{{ data.last_ip || '—' }}"),
                "revoke" => ctx.echo(&format!(
                    "<button type=\"button\" class=\"button delete\" aria-label=\"{}\">{}</button>",
                    esc_attr(ctx, &sprintf(&__(ctx, "Revoke \"%s\""), &["{{ data.name }}"])),
                    esc_html(ctx, &__(ctx, "Revoke"))
                )),
                _ => {
                    let id = self.base.screen_id();
                    do_action(ctx, &format!("manage_{id}_custom_column_js_template"), &[json!(column_name)]);
                }
            }
            if is_primary {
                ctx.echo(&format!(
                    "<button type=\"button\" class=\"toggle-row\"><span class=\"screen-reader-text\">{}</span></button>",
                    __(ctx, "Show more details")
                ));
            }
            ctx.echo("</td>");
        }
        ctx.echo("</tr>");
    }
}

fn columns_of(t: &mut WpApplicationPasswordsListTable, ctx: &Ctx) -> Vec<String> {
    t.get_column_info(ctx).columns.keys().cloned().collect()
}

impl ListTable for WpApplicationPasswordsListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        columns(ctx)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        for item in self.items.clone() {
            self.single_row(ctx, &item);
        }
    }
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "name".into()
    }

    /// `WP_Application_Passwords_List_Table::display_tablenav()`: no nonce, no `has_items()`
    /// check, and a "Revoke all" button in the bottom bar.
    fn display_tablenav(&mut self, ctx: &Ctx, which: &str) {
        ctx.echo(&format!("\t\t<div class=\"tablenav {}\">\n\t\t\t", esc_attr(ctx, which)));
        if which == "bottom" {
            ctx.echo(&format!(
                "\t\t\t\t<div class=\"alignright\">\n\t\t\t\t\t<button type=\"button\" name=\"revoke-all-application-passwords\" id=\"revoke-all-application-passwords\" class=\"button delete\">{}</button>\n\t\t\t\t</div>\n\t\t\t",
                __(ctx, "Revoke all application passwords")
            ));
        }
        ctx.echo("\t\t\t<div class=\"alignleft actions bulkactions\">\n\t\t\t\t");
        self.bulk_actions(ctx, which);
        ctx.echo("\t\t\t</div>\n\t\t\t");
        self.extra_tablenav(ctx, which);
        self.pagination(ctx, which);
        ctx.echo("\t\t\t<br class=\"clear\" />\n\t\t</div>\n\t\t");
    }
}

/// The per-request list table instance (`$application_passwords_list_table` in user-edit.php).
#[derive(Default)]
struct TableSlot(Option<WpApplicationPasswordsListTable>);

/// user-edit.php: `_get_list_table(...)`, `prepare_items()`, `display()`.
pub fn display_application_passwords_list_table(ctx: &Ctx, user_id: u64) -> RfResult<()> {
    let mut t = WpApplicationPasswordsListTable::new(ctx);
    t.prepare_items(ctx, user_id)?;
    t.display(ctx);
    ctx.st::<TableSlot>().borrow_mut().0 = Some(t);
    Ok(())
}

/// user-edit.php: `$application_passwords_list_table->print_js_template_row()`.
pub fn print_js_template_row(ctx: &Ctx) {
    let t = ctx.st::<TableSlot>().borrow_mut().0.take();
    let mut t = t.unwrap_or_else(|| WpApplicationPasswordsListTable::new(ctx));
    t.print_js_template_row(ctx);
}
