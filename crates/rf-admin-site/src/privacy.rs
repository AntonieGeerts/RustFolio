//! Privacy tools: `export-personal-data.php`, `erase-personal-data.php`,
//! `WP_Privacy_Requests_Table` (+ the export/removal subclasses), the request actions of
//! `wp-admin/includes/privacy-tools.php`, the `wp-privacy-export-personal-data` /
//! `wp-privacy-erase-personal-data` Ajax handlers, the core personal-data exporters
//! (user, comments) and eraser (comments), and the export file (`.zip`) generator.

use crate::util::*;
use indexmap::IndexMap;
use rf_admin::ajax::{wp_error_to_json, wp_send_json_error, wp_send_json_success};
use rf_admin::list_table::{Cell, ListTable, ListTableBase, base_handle_row_actions};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{add_settings_error, settings_errors, submit_button};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Response, RfError, RfResult, Value, WpError, json};
use rf_login::user_request::{WpUserRequest, wp_get_user_request};
use std::sync::Arc;

/// Which privacy request screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestKind {
    /// `export_personal_data` (`WP_Privacy_Data_Export_Requests_List_Table`).
    Export,
    /// `remove_personal_data` (`WP_Privacy_Data_Removal_Requests_List_Table`).
    Removal,
}

impl RequestKind {
    /// `$this->request_type`.
    pub fn request_type(self) -> &'static str {
        match self {
            RequestKind::Export => "export_personal_data",
            RequestKind::Removal => "remove_personal_data",
        }
    }
    /// The screen file (`get_admin_url()`).
    pub fn page(self) -> &'static str {
        match self {
            RequestKind::Export => "export-personal-data.php",
            RequestKind::Removal => "erase-personal-data.php",
        }
    }
}

// ---------------------------------------------------------------------------------------
// Personal data exporter / eraser callbacks (the `callback` names in the filters).
// ---------------------------------------------------------------------------------------

/// An exporter or eraser callback: `( $email_address, $page ) => array|WP_Error`.
pub type PersonalDataCallback = Arc<dyn Fn(&Ctx, &str, i64) -> RfResult<Value> + Send + Sync>;

/// Slot: callables behind the string `callback` names of `wp_privacy_personal_data_exporters`
/// / `wp_privacy_personal_data_erasers` entries (PHP's `is_callable()` / `call_user_func()`).
/// This crate registers the core ones; plugins/crates add theirs at boot.
#[derive(Default, Clone)]
pub struct PersonalDataCallbacks {
    pub callbacks: IndexMap<String, PersonalDataCallback>,
}

fn callbacks(ctx: &Ctx) -> PersonalDataCallbacks {
    ctx.reg::<PersonalDataCallbacks>().cloned().unwrap_or_default()
}

/// `wp_register_user_personal_data_exporter( $exporters )`.
pub fn wp_register_user_personal_data_exporter(ctx: &Ctx, exporters: Value) -> Value {
    let mut m = as_map(exporters);
    m.insert("wordpress-user".into(), json!({"exporter_friendly_name": __(ctx, "WordPress User"), "callback": "wp_user_personal_data_exporter"}));
    Value::Object(m)
}

/// `wp_register_comment_personal_data_exporter( $exporters )`.
pub fn wp_register_comment_personal_data_exporter(ctx: &Ctx, exporters: Value) -> Value {
    let mut m = as_map(exporters);
    m.insert("wordpress-comments".into(), json!({"exporter_friendly_name": __(ctx, "WordPress Comments"), "callback": "wp_comments_personal_data_exporter"}));
    Value::Object(m)
}

/// `wp_register_comment_personal_data_eraser( $erasers )`.
pub fn wp_register_comment_personal_data_eraser(ctx: &Ctx, erasers: Value) -> Value {
    let mut m = as_map(erasers);
    m.insert("wordpress-comments".into(), json!({"eraser_friendly_name": __(ctx, "WordPress Comments"), "callback": "wp_comments_personal_data_eraser"}));
    Value::Object(m)
}

fn as_map(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
        _ => Map::new(),
    }
}

/// `wp_user_personal_data_exporter( $email_address )`.
pub fn wp_user_personal_data_exporter(ctx: &Ctx, email_address: &str) -> RfResult<Value> {
    let email_address = email_address.trim();
    let Some(user) = rf_models::users::get_user_by(ctx, "email", email_address)? else {
        return Ok(json!({"data": [], "done": true}));
    };
    let props: [(&str, String); 11] = [
        ("ID", __(ctx, "User ID")),
        ("user_login", __(ctx, "User Login Name")),
        ("user_nicename", __(ctx, "User Nice Name")),
        ("user_email", __(ctx, "User Email")),
        ("user_url", __(ctx, "User URL")),
        ("user_registered", __(ctx, "User Registration Date")),
        ("display_name", __(ctx, "User Display Name")),
        ("nickname", __(ctx, "User Nickname")),
        ("first_name", __(ctx, "User First Name")),
        ("last_name", __(ctx, "User Last Name")),
        ("description", __(ctx, "User Description")),
    ];
    let mut user_data: Vec<Value> = Vec::new();
    for (key, name) in &props {
        let value = match *key {
            "ID" => user.id.to_string(),
            "user_login" => user.user_login.clone(),
            "user_nicename" => user.user_nicename.clone(),
            "user_email" => user.user_email.clone(),
            "user_url" => user.user_url.clone(),
            "user_registered" => user.user_registered.clone(),
            "display_name" => user.display_name.clone(),
            _ => vs(&rf_models::users::get_user_meta(ctx, user.id, key, true)),
        };
        if truthy(&json!(value)) {
            user_data.push(json!({"name": name, "value": value}));
        }
    }
    let reserved: Vec<String> = props.iter().map(|(_, n)| n.clone()).collect();
    let extra = apply_filters(ctx, "wp_privacy_additional_user_profile_data", json!([]), &[json!({"ID": user.id}), json!(reserved)]);
    if let Value::Array(items) = extra {
        for item in items {
            let n = item.get("name").map(vs).unwrap_or_default();
            if !reserved.contains(&n) {
                user_data.push(item);
            }
        }
    }
    let mut data = vec![json!({
        "group_id": "user",
        "group_label": __(ctx, "User"),
        "group_description": __(ctx, "User&#8217;s profile data."),
        "item_id": format!("user-{}", user.id),
        "data": user_data,
    })];
    let loc = rf_models::users::get_user_meta(ctx, user.id, "community-events-location", false);
    if let Some(first) = loc.as_array().and_then(|a| a.first()) {
        let location = meta_value(first);
        let mut ld = Vec::new();
        for (key, name) in [("description", __(ctx, "City")), ("country", __(ctx, "Country")), ("latitude", __(ctx, "Latitude")), ("longitude", __(ctx, "Longitude")), ("ip", __(ctx, "IP"))] {
            if let Some(v) = location.get(key).filter(|v| truthy(v)) {
                ld.push(json!({"name": name, "value": v}));
            }
        }
        data.push(json!({
            "group_id": "community-events-location",
            "group_label": __(ctx, "Community Events Location"),
            "group_description": __(ctx, "User&#8217;s location data used for the Community Events in the WordPress Events and News dashboard widget."),
            "item_id": format!("community-events-location-{}", user.id),
            "data": ld,
        }));
    }
    let tokens = rf_models::users::get_user_meta(ctx, user.id, "session_tokens", false);
    if let Some(first) = tokens.as_array().and_then(|a| a.first()) {
        let sessions = meta_value(first);
        if let Value::Object(sessions) = sessions {
            for (token_key, session) in sessions {
                let mut sd = Vec::new();
                for (key, name) in [("expiration", __(ctx, "Expiration")), ("ip", __(ctx, "IP")), ("ua", __(ctx, "User Agent")), ("login", __(ctx, "Last Login"))] {
                    if let Some(v) = session.get(key).filter(|v| truthy(v)) {
                        let value = if key == "expiration" || key == "login" {
                            json!(rf_l10n::date::date_i18n(ctx, "F d, Y H:i A", Some(value_intval(v)), false))
                        } else {
                            v.clone()
                        };
                        sd.push(json!({"name": name, "value": value}));
                    }
                }
                data.push(json!({
                    "group_id": "session-tokens",
                    "group_label": __(ctx, "Session Tokens"),
                    "group_description": __(ctx, "User&#8217;s Session Tokens data."),
                    "item_id": format!("session-tokens-{}-{token_key}", user.id),
                    "data": sd,
                }));
            }
        }
    }
    Ok(json!({"data": data, "done": true}))
}

/// A raw meta value: unserialized when it is a serialized string.
fn meta_value(v: &Value) -> Value {
    match v {
        Value::String(s) => rf_core::php::maybe_unserialize(s),
        other => other.clone(),
    }
}

fn comments_by_email(ctx: &Ctx, email: &str, page: i64, include_unapproved: bool) -> RfResult<Vec<rf_models::Comment>> {
    let mut args = json!({
        "author_email": email,
        "number": 500,
        "paged": page,
        "orderby": "comment_ID",
        "order": "ASC",
        "update_comment_meta_cache": false,
    });
    if include_unapproved {
        args["include_unapproved"] = json!(true);
        args.as_object_mut().map(|m| m.shift_remove("update_comment_meta_cache"));
    }
    Ok(match rf_models::comments::get_comments(ctx, &args)? {
        rf_models::comments::CommentsResult::Comments(c) => c,
        _ => Vec::new(),
    })
}

/// `wp_comments_personal_data_exporter( $email_address, $page )`.
pub fn wp_comments_personal_data_exporter(ctx: &Ctx, email_address: &str, page: i64) -> RfResult<Value> {
    let comments = comments_by_email(ctx, email_address, page, false)?;
    let mut data = Vec::new();
    for c in &comments {
        let mut cd = Vec::new();
        let props = [
            ("comment_author", __(ctx, "Comment Author")),
            ("comment_author_email", __(ctx, "Comment Author Email")),
            ("comment_author_url", __(ctx, "Comment Author URL")),
            ("comment_author_IP", __(ctx, "Comment Author IP")),
            ("comment_agent", __(ctx, "Comment Author User Agent")),
            ("comment_date", __(ctx, "Comment Date")),
            ("comment_content", __(ctx, "Comment Content")),
            ("comment_link", __(ctx, "Comment URL")),
        ];
        for (key, name) in props {
            let value = match key {
                "comment_author" => c.comment_author.clone(),
                "comment_author_email" => c.comment_author_email.clone(),
                "comment_author_url" => c.comment_author_url.clone(),
                "comment_author_IP" => c.comment_author_ip.clone(),
                "comment_agent" => c.comment_agent.clone(),
                "comment_date" => c.comment_date.clone(),
                "comment_content" => vs(&apply_filters(ctx, "get_comment_text", json!(c.comment_content), &[rf_models::comments::comment_to_value(c), json!([])])),
                _ => {
                    let link = rf_models::comments::template::get_comment_link(ctx, c, &json!([]))?;
                    format!("<a href=\"{}\" target=\"_blank\">{}</a>", esc_url(ctx, &link), esc_html(ctx, &link))
                }
            };
            if truthy(&json!(value)) {
                cd.push(json!({"name": name, "value": value}));
            }
        }
        data.push(json!({
            "group_id": "comments",
            "group_label": __(ctx, "Comments"),
            "group_description": __(ctx, "User&#8217;s comment data."),
            "item_id": format!("comment-{}", c.comment_id),
            "data": cd,
        }));
    }
    Ok(json!({"data": data, "done": comments.len() < 500}))
}

/// `wp_privacy_anonymize_ip( $ip_addr, $ipv6_fallback )`. `inet_pton()` always exists here, so
/// the fallback flag never changes the result (an unparsable IPv6 address yields `::`).
pub fn wp_privacy_anonymize_ip(ip_addr: &str, _ipv6_fallback: bool) -> String {
    if ip_addr.is_empty() {
        return "0.0.0.0".into();
    }
    let mut ip = ip_addr.to_string();
    let mut ip_prefix = String::new();
    // Detect what kind of IP address this is.
    let is_ipv6 = ip.matches(':').count() > 1;
    let is_ipv4 = ip.matches('.').count() == 3;
    if is_ipv6 && is_ipv4 {
        // IPv6 compatibility mode, temporarily strip the IPv6 part, and treat it like IPv4.
        ip_prefix = "::ffff:".into();
        ip = ip.replace("::ffff:", "").replace("::FFFF:", "");
        let lower = ip.to_ascii_lowercase();
        if lower.starts_with("[::ffff:") {
            ip = ip[8..].to_string();
        }
    } else if is_ipv6 {
        // IPv6 addresses will always be enclosed in [] if there's a port.
        let left = ip.find('[');
        let right = ip.find(']');
        let percent = ip.find('%');
        let netmask = "ffff:ffff:ffff:0000:0000:0000:0000:0000";
        // Strip the port (and [] from IPv6 addresses), if they exist.
        if let (Some(l), Some(r)) = (left, right) {
            ip = ip[l + 1..r].to_string();
        }
        // Strip the reachability scope.
        if let Some(p) = percent.and_then(|_| ip.find('%')) {
            ip.truncate(p);
        }
        let Ok(addr) = ip.parse::<std::net::Ipv6Addr>() else {
            return "::".into();
        };
        let mask: std::net::Ipv6Addr = netmask.parse().unwrap_or(std::net::Ipv6Addr::UNSPECIFIED);
        let a = addr.octets();
        let m = mask.octets();
        let mut out = [0u8; 16];
        for i in 0..16 {
            out[i] = a[i] & m[i];
        }
        return std::net::Ipv6Addr::from(out).to_string();
    } else if is_ipv4 {
        // Strip any port and partially anonymize the IP.
        if let Some(p) = ip.rfind(':') {
            ip.truncate(p);
        }
        if let Some(p) = ip.rfind('.') {
            ip = format!("{}.0", &ip[..p]);
        }
        return format!("{ip_prefix}{ip}");
    } else {
        return "0.0.0.0".into();
    }
    if let Some(p) = ip.rfind(':') {
        ip.truncate(p);
    }
    if let Some(p) = ip.rfind('.') {
        ip = format!("{}.0", &ip[..p]);
    }
    format!("{ip_prefix}{ip}")
}

/// `wp_comments_personal_data_eraser( $email_address, $page )`.
pub fn wp_comments_personal_data_eraser(ctx: &Ctx, email_address: &str, page: i64) -> RfResult<Value> {
    if email_address.is_empty() {
        return Ok(json!({"items_removed": false, "items_retained": false, "messages": [], "done": true}));
    }
    let comments = comments_by_email(ctx, email_address, page, true)?;
    let anon_author = __(ctx, "Anonymous");
    let mut messages: Vec<Value> = Vec::new();
    let (mut items_removed, mut items_retained) = (false, false);
    for c in &comments {
        let ip = vs(&apply_filters(ctx, "wp_privacy_anonymize_data", json!(wp_privacy_anonymize_ip(&c.comment_author_ip, false)), &[json!("ip"), json!(c.comment_author_ip)]));
        let anonymized = json!({
            "comment_agent": "",
            "comment_author": anon_author,
            "comment_author_email": "",
            "comment_author_IP": ip,
            "comment_author_url": "",
            "user_id": 0,
        });
        let anon_message = apply_filters(ctx, "wp_anonymize_comment", json!(true), &[rf_models::comments::comment_to_value(c), anonymized.clone()]);
        if anon_message != json!(true) {
            match &anon_message {
                Value::String(s) if !s.is_empty() => messages.push(json!(esc_html(ctx, s))),
                _ => messages.push(json!(sprintf(&__(ctx, "Comment %d contains personal data but could not be anonymized."), &[&c.comment_id.to_string()]))),
            }
            items_retained = true;
            continue;
        }
        let table = format!("{}comments", ctx.db().prefix);
        let updated = ctx.db().query(
            &format!("UPDATE `{table}` SET `comment_agent` = '', `comment_author` = ?, `comment_author_email` = '', `comment_author_IP` = ?, `comment_author_url` = '', `user_id` = 0 WHERE `comment_ID` = ?"),
            (anon_author.clone(), ip, c.comment_id),
        )?;
        if updated > 0 {
            items_removed = true;
            rf_models::comments::clean_comment_cache(ctx, &[c.comment_id]);
        } else {
            items_retained = true;
        }
    }
    Ok(json!({"items_removed": items_removed, "items_retained": items_retained, "messages": messages, "done": comments.len() < 500}))
}

// ---------------------------------------------------------------------------------------
// privacy-tools.php
// ---------------------------------------------------------------------------------------

/// `_wp_privacy_resend_request( $request_id )`.
pub fn _wp_privacy_resend_request(ctx: &Ctx, request_id: u64) -> RfResult<Result<(), WpError>> {
    let post = rf_models::posts::get_post(ctx, request_id)?;
    if !post.is_some_and(|p| p.post_type == "user_request") {
        return Ok(Err(WpError::new("privacy_request_error", __(ctx, "Invalid personal data request."))));
    }
    match rf_login::user_request::wp_send_user_request(ctx, request_id)? {
        Err(e) => Ok(Err(e)),
        Ok(()) => Ok(Ok(())),
    }
}

/// `_wp_privacy_completed_request( $request_id )`: `Ok(id)` / `Err`.
pub fn _wp_privacy_completed_request(ctx: &Ctx, request_id: u64) -> RfResult<Result<u64, WpError>> {
    if wp_get_user_request(ctx, request_id)?.is_none() {
        return Ok(Err(WpError::new("privacy_request_error", __(ctx, "Invalid personal data request."))));
    }
    rf_models::meta::update_post_meta(ctx, request_id, "_wp_user_request_completed_timestamp", json!(ctx.time()), &Value::Null)?;
    rf_models::posts::insert::wp_update_post(ctx, &json!({"ID": request_id, "post_status": "request-completed"}), false)
}

/// `_wp_personal_data_handle_actions()`.
pub fn _wp_personal_data_handle_actions(ctx: &Ctx) -> RfResult<()> {
    if let Some(retry) = ctx.req.post.get("privacy_action_email_retry") {
        check_admin_referer(ctx, "bulk-privacy_requests", "_wpnonce")?;
        let first_key = match retry {
            Value::Object(m) => m.keys().next().cloned().unwrap_or_default(),
            Value::Array(a) if !a.is_empty() => "0".into(),
            _ => "0".into(),
        };
        let request_id = rf_core::php::intval(&first_key).unsigned_abs();
        match _wp_privacy_resend_request(ctx, request_id)? {
            Err(e) => add_settings_error(ctx, "privacy_action_email_retry", "privacy_action_email_retry", e.get_error_message(), "error"),
            Ok(()) => add_settings_error(ctx, "privacy_action_email_retry", "privacy_action_email_retry", &__(ctx, "Confirmation request sent again successfully."), "success"),
        }
        return Ok(());
    }
    if !post_isset(ctx, "action") {
        return Ok(());
    }
    let action = post(ctx, "action").filter(|a| truthy(&json!(a))).map(|a| sanitize_key(ctx, &a)).unwrap_or_default();
    if action != "add_export_personal_data_request" && action != "add_remove_personal_data_request" {
        return Ok(());
    }
    check_admin_referer(ctx, "personal-data-request", "_wpnonce")?;
    if !post_isset(ctx, "type_of_action") || !post_isset(ctx, "username_or_email_for_privacy_request") {
        add_settings_error(ctx, "action_type", "action_type", &__(ctx, "Invalid personal data action."), "error");
    }
    let action_type = sanitize_text_field(ctx, &post(ctx, "type_of_action").unwrap_or_default());
    let username_or_email = sanitize_text_field(ctx, &post(ctx, "username_or_email_for_privacy_request").unwrap_or_default());
    let mut email_address = String::new();
    let status = if post_isset(ctx, "send_confirmation_email") { "pending" } else { "confirmed" };
    if !rf_login::user_request::_wp_privacy_action_request_types().contains(&action_type.as_str()) {
        add_settings_error(ctx, "action_type", "action_type", &__(ctx, "Invalid personal data action."), "error");
    }
    if rf_formatting::sanitize::is_email(ctx, &username_or_email).is_none() {
        match rf_models::users::get_user_by(ctx, "login", &username_or_email)? {
            None => add_settings_error(
                ctx,
                "username_or_email_for_privacy_request",
                "username_or_email_for_privacy_request",
                &__(ctx, "Unable to add this request. A valid email address or username must be supplied."),
                "error",
            ),
            Some(u) => email_address = u.user_email,
        }
    } else {
        email_address = username_or_email;
    }
    if email_address.is_empty() {
        return Ok(());
    }
    let request_id = match rf_login::user_request::wp_create_user_request(ctx, &email_address, &action_type, &json!([]), status)? {
        Err(e) => {
            add_settings_error(ctx, "username_or_email_for_privacy_request", "username_or_email_for_privacy_request", e.get_error_message(), "error");
            return Ok(());
        }
        Ok(0) => {
            add_settings_error(ctx, "username_or_email_for_privacy_request", "username_or_email_for_privacy_request", &__(ctx, "Unable to initiate confirmation request."), "error");
            return Ok(());
        }
        Ok(id) => id,
    };
    let message = if status == "pending" {
        let _ = rf_login::user_request::wp_send_user_request(ctx, request_id)?;
        __(ctx, "Confirmation request initiated successfully.")
    } else {
        __(ctx, "Request added successfully.")
    };
    add_settings_error(ctx, "username_or_email_for_privacy_request", "username_or_email_for_privacy_request", &message, "success");
    Ok(())
}

/// `_wp_personal_data_cleanup_requests()`: marks expired pending requests as failed.
pub fn _wp_personal_data_cleanup_requests(ctx: &Ctx) -> RfResult<()> {
    let expires = value_intval(&apply_filters(ctx, "user_request_key_expiration", json!(86400), &[]));
    // date_query `before "$expires seconds ago"` on post_modified (site-local time).
    let local_now = rf_l10n::date::current_time_timestamp(ctx, false);
    let before = chrono::DateTime::from_timestamp(local_now - expires, 0).map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
    let posts = format!("{}posts", ctx.db().prefix);
    let ids: Vec<u64> = ctx
        .db()
        .get_col(
            &format!("SELECT ID FROM `{posts}` WHERE post_type = 'user_request' AND post_status = 'request-pending' AND post_modified < ? ORDER BY post_date DESC"),
            (before,),
        )?
        .into_iter()
        .filter_map(|s: String| s.parse().ok())
        .collect();
    for id in ids {
        let _ = rf_models::posts::insert::wp_update_post(ctx, &json!({"ID": id, "post_status": "request-failed", "post_password": ""}), false)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// WP_Privacy_Requests_Table
// ---------------------------------------------------------------------------------------

/// `WP_Privacy_Data_Export_Requests_List_Table` / `WP_Privacy_Data_Removal_Requests_List_Table`.
pub struct WpPrivacyRequestsTable {
    pub base: ListTableBase,
    pub kind: RequestKind,
    pub items: Vec<WpUserRequest>,
}

fn table_columns(ctx: &Ctx) -> IndexMap<String, String> {
    let mut c = IndexMap::new();
    c.insert("cb".into(), "<input type=\"checkbox\" />".into());
    c.insert("email".into(), __(ctx, "Requester"));
    c.insert("status".into(), __(ctx, "Status"));
    c.insert("created_timestamp".into(), __(ctx, "Requested"));
    c.insert("next_steps".into(), __(ctx, "Next steps"));
    c
}

impl WpPrivacyRequestsTable {
    pub fn new(ctx: &Ctx, kind: RequestKind) -> Self {
        let base = ListTableBase::new(ctx, "privacy_requests", "privacy_request", false, None, table_columns(ctx));
        WpPrivacyRequestsTable { base, kind, items: Vec::new() }
    }

    fn admin_url(&self, ctx: &Ctx) -> String {
        admin_url(ctx, self.kind.page())
    }

    /// `get_request_counts()`.
    fn get_request_counts(&self, ctx: &Ctx) -> RfResult<IndexMap<String, i64>> {
        let posts = format!("{}posts", ctx.db().prefix);
        let rows = ctx.db().get_results(
            &format!("SELECT post_status, COUNT( * ) AS num_posts\n\t\t\t\tFROM `{posts}`\n\t\t\t\tWHERE post_type = ?\n\t\t\t\tAND post_name = ?\n\t\t\t\tGROUP BY post_status"),
            ("user_request", self.kind.request_type()),
        )?;
        let mut counts: IndexMap<String, i64> = rf_models::post_types::get_post_stati(ctx, &json!({}), "and").into_iter().map(|s| (s, 0)).collect();
        for r in rows {
            counts.insert(r.s("post_status").to_string(), r.s("num_posts").parse().unwrap_or(0));
        }
        Ok(counts)
    }

    /// `process_bulk_action()`.
    pub fn process_bulk_action(&mut self, ctx: &Ctx) -> RfResult<()> {
        let action = self.current_action(ctx).unwrap_or_default();
        let ids: Vec<u64> = match ctx.req.param_value("request_id") {
            Some(v) => wp_parse_id_list(v),
            None => Vec::new(),
        };
        if ids.is_empty() {
            return Ok(());
        }
        check_admin_referer(ctx, "bulk-privacy_requests", "_wpnonce")?;
        let (mut count, mut failures) = (0i64, 0i64);
        match action.as_str() {
            "resend" => {
                for id in ids {
                    if _wp_privacy_resend_request(ctx, id)?.is_ok() {
                        count += 1;
                    } else {
                        failures += 1;
                    }
                }
                if failures > 0 {
                    let m = sprintf(&_n(ctx, "%d confirmation request failed to resend.", "%d confirmation requests failed to resend.", failures), &[&failures.to_string()]);
                    add_settings_error(ctx, "bulk_action", "bulk_action", &m, "error");
                }
                if count > 0 {
                    let m = sprintf(&_n(ctx, "%d confirmation request re-sent successfully.", "%d confirmation requests re-sent successfully.", count), &[&count.to_string()]);
                    add_settings_error(ctx, "bulk_action", "bulk_action", &m, "success");
                }
            }
            "complete" => {
                for id in ids {
                    if matches!(_wp_privacy_completed_request(ctx, id)?, Ok(n) if n > 0) {
                        count += 1;
                    }
                }
                let m = sprintf(&_n(ctx, "%d request marked as complete.", "%d requests marked as complete.", count), &[&count.to_string()]);
                add_settings_error(ctx, "bulk_action", "bulk_action", &m, "success");
            }
            "delete" => {
                for id in ids {
                    if rf_models::posts::delete::wp_delete_post(ctx, id, true)?.is_some() {
                        count += 1;
                    } else {
                        failures += 1;
                    }
                }
                if failures > 0 {
                    let m = sprintf(&_n(ctx, "%d request failed to delete.", "%d requests failed to delete.", failures), &[&failures.to_string()]);
                    add_settings_error(ctx, "bulk_action", "bulk_action", &m, "error");
                }
                if count > 0 {
                    let m = sprintf(&_n(ctx, "%d request deleted successfully.", "%d requests deleted successfully.", count), &[&count.to_string()]);
                    add_settings_error(ctx, "bulk_action", "bulk_action", &m, "success");
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let per_page = self.get_items_per_page(ctx, &format!("{}_requests_per_page", self.kind.request_type()), 20);
        let paged = req(ctx, "paged").map(|p| rf_core::php::intval(&p).abs()).unwrap_or(0);
        let mut args = json!({
            "post_type": "user_request",
            "post_name__in": [self.kind.request_type()],
            "posts_per_page": per_page,
            "offset": if req_isset(ctx, "paged") { (paged - 1).max(0) * per_page } else { 0 },
            "post_status": "any",
            "s": req(ctx, "s").map(|s| sanitize_text_field(ctx, &s)).unwrap_or_default(),
        });
        if let Some(o) = req(ctx, "orderby") {
            match o.as_str() {
                "requester" => args["orderby"] = json!("post_title"),
                "requested" => args["orderby"] = json!("post_date"),
                _ => {}
            }
        }
        if let Some(o) = req(ctx, "order") {
            let up = o.to_ascii_uppercase();
            if up == "ASC" || up == "DESC" {
                args["order"] = json!(up);
            }
        }
        if req_nonempty(ctx, "filter-status") {
            args["post_status"] = json!(sanitize_text_field(ctx, &req(ctx, "filter-status").unwrap_or_default()));
        }
        let q = rf_query::WpQuery::new(ctx, &args);
        let mut items = Vec::new();
        for p in q.posts() {
            if let Some(r) = wp_get_user_request(ctx, p.id)? {
                items.push(r);
            }
        }
        self.items = items;
        self.set_pagination_args(ctx, q.found_posts(), per_page, None)?;
        Ok(())
    }

    /// `get_timestamp_as_date( $timestamp )`.
    fn get_timestamp_as_date(&self, ctx: &Ctx, timestamp: i64) -> String {
        if timestamp == 0 {
            return String::new();
        }
        // PHP `time()` (the current time, not the request time).
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_else(|_| ctx.time());
        let diff = now - timestamp;
        if (0..86400).contains(&diff) {
            return sprintf(&__(ctx, "%s ago"), &[&rf_l10n::number::human_time_diff(ctx, timestamp, None)]);
        }
        sprintf(
            &__(ctx, "%1$s at %2$s"),
            &[&rf_l10n::date::date_i18n(ctx, &__(ctx, "Y/m/d"), Some(timestamp), false), &rf_l10n::date::date_i18n(ctx, &__(ctx, "g:i a"), Some(timestamp), false)],
        )
    }

    fn complete_link(&self, ctx: &Ctx, item: &WpUserRequest) -> String {
        let url = format!("{}{}action=complete&request_id%5B0%5D={}", self.admin_url(ctx), if self.admin_url(ctx).contains('?') { "&" } else { "?" }, item.id);
        format!(
            "<span><a href=\"{}\" class=\"complete-request\" aria-label=\"{}\">{}</a></span>",
            esc_url(ctx, &wp_nonce_url(ctx, &url, "bulk-privacy_requests")),
            esc_attr(ctx, &sprintf(&__(ctx, "Mark export request for &#8220;%s&#8221; as completed."), &[&item.email])),
            __(ctx, "Complete request")
        )
    }

    /// `column_email( $item )`.
    fn column_email(&self, ctx: &Ctx, item: &WpUserRequest) -> String {
        let mut row_actions: IndexMap<String, String> = IndexMap::new();
        match self.kind {
            RequestKind::Export => {
                let exporters = apply_filters(ctx, "wp_privacy_personal_data_exporters", json!([]), &[]);
                let count = php_count(&exporters);
                let nonce = create_nonce(ctx, &format!("wp-privacy-export-personal-data-{}", item.id));
                let mut m = format!(
                    "<span class=\"export-personal-data\" data-exporters-count=\"{}\" data-request-id=\"{}\" data-nonce=\"{}\">",
                    esc_attr(ctx, &count.to_string()),
                    esc_attr(ctx, &item.id.to_string()),
                    esc_attr(ctx, &nonce)
                );
                m.push_str(&format!(
                    "<span class=\"export-personal-data-idle\"><button type=\"button\" class=\"button-link export-personal-data-handle\">{}</button></span><span class=\"export-personal-data-processing hidden\">{} <span class=\"export-progress\"></span></span><span class=\"export-personal-data-success hidden\"><button type=\"button\" class=\"button-link export-personal-data-handle\">{}</button></span><span class=\"export-personal-data-failed hidden\">{} <button type=\"button\" class=\"button-link export-personal-data-handle\">{}</button></span>",
                    __(ctx, "Download personal data"),
                    __(ctx, "Downloading data..."),
                    __(ctx, "Download personal data again"),
                    __(ctx, "Download failed."),
                    __(ctx, "Retry")
                ));
                m.push_str("</span>");
                row_actions.insert("download-data".into(), m);
            }
            RequestKind::Removal => {
                if item.status != "request-confirmed" {
                    let erasers = apply_filters(ctx, "wp_privacy_personal_data_erasers", json!([]), &[]);
                    let count = php_count(&erasers);
                    let nonce = create_nonce(ctx, &format!("wp-privacy-erase-personal-data-{}", item.id));
                    let mut m = format!(
                        "<span class=\"remove-personal-data force-remove-personal-data\" data-erasers-count=\"{}\" data-request-id=\"{}\" data-nonce=\"{}\">",
                        esc_attr(ctx, &count.to_string()),
                        esc_attr(ctx, &item.id.to_string()),
                        esc_attr(ctx, &nonce)
                    );
                    m.push_str(&format!(
                        "<span class=\"remove-personal-data-idle\"><button type=\"button\" class=\"button-link remove-personal-data-handle\">{}</button></span><span class=\"remove-personal-data-processing hidden\">{} <span class=\"erasure-progress\"></span></span><span class=\"remove-personal-data-success hidden\">{}</span><span class=\"remove-personal-data-failed hidden\">{} <button type=\"button\" class=\"button-link remove-personal-data-handle\">{}</button></span>",
                        __(ctx, "Force erase personal data"),
                        __(ctx, "Erasing data..."),
                        __(ctx, "Erasure completed."),
                        __(ctx, "Force erasure has failed."),
                        __(ctx, "Retry")
                    ));
                    m.push_str("</span>");
                    row_actions.insert("remove-data".into(), m);
                }
            }
        }
        if item.status != "request-completed" {
            row_actions.insert("complete-request".into(), self.complete_link(ctx, item));
        }
        format!(
            "<a href=\"{}\">{}</a> {}",
            esc_url(ctx, &format!("mailto:{}", item.email)),
            esc_html(ctx, &item.email),
            rf_admin::list_table::row_actions(ctx, &row_actions, false)
        )
    }

    /// `column_status( $item )` (echoes; returns null).
    fn column_status(&self, ctx: &Ctx, item: &WpUserRequest) -> String {
        let status = rf_models::posts::get_post_status(ctx, item.id).ok().flatten().unwrap_or_default();
        let Some(obj) = rf_models::post_types::get_post_status_object(ctx, &status).filter(|o| !o.label.is_empty()) else {
            return "-".into();
        };
        let timestamp = match status.as_str() {
            "request-confirmed" => item.confirmed_timestamp,
            "request-completed" => item.completed_timestamp,
            _ => 0,
        };
        let mut out = format!("<span class=\"status-label status-{}\">{}", esc_attr(ctx, &status), esc_html(ctx, &obj.label));
        if timestamp != 0 {
            out.push_str(&format!("<span class=\"status-date\">{}</span>", self.get_timestamp_as_date(ctx, timestamp)));
        }
        out.push_str("</span>");
        out
    }

    /// `column_next_steps( $item )` (echoes).
    fn column_next_steps(&self, ctx: &Ctx, item: &WpUserRequest) -> String {
        let page = self.kind.page();
        match item.status.as_str() {
            "request-pending" => esc_html__(ctx, "Waiting for confirmation"),
            "request-confirmed" => match self.kind {
                RequestKind::Export => {
                    let count = php_count(&apply_filters(ctx, "wp_privacy_personal_data_exporters", json!([]), &[]));
                    let nonce = create_nonce(ctx, &format!("wp-privacy-export-personal-data-{}", item.id));
                    format!(
                        "<div class=\"export-personal-data\" data-send-as-email=\"1\" data-exporters-count=\"{}\" data-request-id=\"{}\" data-nonce=\"{}\">\t\t\t\t<span class=\"export-personal-data-idle\"><button type=\"button\" class=\"button-link export-personal-data-handle\">{}</button></span>\n\t\t\t\t<span class=\"export-personal-data-processing hidden\">{} <span class=\"export-progress\"></span></span>\n\t\t\t\t<span class=\"export-personal-data-success success-message hidden\">{}</span>\n\t\t\t\t<span class=\"export-personal-data-failed hidden\">{} <button type=\"button\" class=\"button-link export-personal-data-handle\">{}</button></span>\n\t\t\t\t</div>",
                        esc_attr(ctx, &count.to_string()),
                        esc_attr(ctx, &item.id.to_string()),
                        esc_attr(ctx, &nonce),
                        __(ctx, "Send export link"),
                        __(ctx, "Sending email..."),
                        __(ctx, "Email sent."),
                        __(ctx, "Email could not be sent."),
                        __(ctx, "Retry")
                    )
                }
                RequestKind::Removal => {
                    let count = php_count(&apply_filters(ctx, "wp_privacy_personal_data_erasers", json!([]), &[]));
                    let nonce = create_nonce(ctx, &format!("wp-privacy-erase-personal-data-{}", item.id));
                    format!(
                        "<div class=\"remove-personal-data\" data-force-erase=\"1\" data-erasers-count=\"{}\" data-request-id=\"{}\" data-nonce=\"{}\">\t\t\t\t<span class=\"remove-personal-data-idle\"><button type=\"button\" class=\"button-link remove-personal-data-handle\">{}</button></span>\n\t\t\t\t<span class=\"remove-personal-data-processing hidden\">{} <span class=\"erasure-progress\"></span></span>\n\t\t\t\t<span class=\"remove-personal-data-success success-message hidden\" >{}</span>\n\t\t\t\t<span class=\"remove-personal-data-failed hidden\">{} <button type=\"button\" class=\"button-link remove-personal-data-handle\">{}</button></span>\n\t\t\t\t</div>",
                        esc_attr(ctx, &count.to_string()),
                        esc_attr(ctx, &item.id.to_string()),
                        esc_attr(ctx, &nonce),
                        __(ctx, "Erase personal data"),
                        __(ctx, "Erasing data..."),
                        __(ctx, "Erasure completed."),
                        __(ctx, "Data erasure has failed."),
                        __(ctx, "Retry")
                    )
                }
            },
            "request-failed" => format!(
                "<button type=\"submit\" class=\"button-link\" name=\"privacy_action_email_retry[{0}]\" id=\"privacy_action_email_retry[{0}]\">{1}</button>",
                item.id,
                __(ctx, "Retry")
            ),
            "request-completed" => {
                let url = format!("{}?action=delete&request_id%5B0%5D={}", admin_url(ctx, page), item.id);
                format!("<a href=\"{}\">{}</a>", esc_url(ctx, &wp_nonce_url(ctx, &url, "bulk-privacy_requests")), esc_html__(ctx, "Remove request"))
            }
            _ => String::new(),
        }
    }

    fn single_row(&mut self, ctx: &Ctx, item: &WpUserRequest) {
        e(ctx, &format!("<tr id=\"request-{}\" class=\"status-{}\">", esc_attr(ctx, &item.id.to_string()), esc_attr(ctx, &item.status)));
        let cols: Vec<String> = self.get_column_info(ctx).columns.keys().cloned().collect();
        let screen_id = self.base.screen_id();
        let mut cells: IndexMap<String, Cell> = IndexMap::new();
        for c in cols {
            let cell = match c.as_str() {
                "cb" => Cell::Cb(sprintf(
                    "<input type=\"checkbox\" name=\"request_id[]\" id=\"requester_%1$s\" value=\"%1$s\" /><label for=\"requester_%1$s\"><span class=\"screen-reader-text\">%2$s</span></label><span class=\"spinner\"></span>",
                    &[&esc_attr(ctx, &item.id.to_string()), &sprintf(&__(ctx, "Select %s"), &[&esc_html(ctx, &item.email)])],
                )),
                "email" => Cell::Content(self.column_email(ctx, item)),
                "status" => Cell::Content(self.column_status(ctx, item)),
                "created_timestamp" => Cell::Content(self.get_timestamp_as_date(ctx, item.created_timestamp)),
                "next_steps" => Cell::Content(self.column_next_steps(ctx, item)),
                _ => Cell::Content(ctx.capture(|| do_action(ctx, &format!("manage_{screen_id}_custom_column"), &[json!(c), item.to_value()]))),
            };
            cells.insert(c, cell);
        }
        let email = item.email.clone();
        self.single_row_columns(
            ctx,
            &email,
            &mut |name, _, _, _| match cells.get(name) {
                Some(Cell::Cb(s)) => Cell::Cb(s.clone()),
                Some(Cell::Raw(s)) => Cell::Raw(s.clone()),
                Some(Cell::Content(s)) => Cell::Content(s.clone()),
                None => Cell::Content(String::new()),
            },
            &mut |name, primary| base_handle_row_actions(ctx, name, primary),
        );
        e(ctx, "</tr>");
    }
}

fn php_count(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.len(),
        Value::Array(a) => a.len(),
        Value::Null => 0,
        _ => 1,
    }
}

fn wp_parse_id_list(v: &Value) -> Vec<u64> {
    let list: Vec<String> = match v {
        Value::Array(a) => a.iter().map(vs).collect(),
        Value::Object(m) => m.values().map(vs).collect(),
        other => {
            let s = vs(other);
            regex::Regex::new(r"[\s,]+").map(|re| re.split(&s).map(str::to_string).collect()).unwrap_or_default()
        }
    };
    let mut out: Vec<u64> = Vec::new();
    for s in list {
        let n = rf_core::php::intval(&s).unsigned_abs();
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

impl ListTable for WpPrivacyRequestsTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        table_columns(ctx)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        for item in self.items.clone() {
            self.single_row(ctx, &item);
        }
    }
    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        let desc_first = get_isset(ctx, "orderby");
        json!({"email": "requester", "created_timestamp": ["requested", desc_first]})
    }
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "email".into()
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        json!({
            "resend": __(ctx, "Resend confirmation requests"),
            "complete": __(ctx, "Mark requests as completed"),
            "delete": __(ctx, "Delete requests"),
        })
    }
    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let current_status = req(ctx, "filter-status").map(|s| sanitize_text_field(ctx, &s)).unwrap_or_default();
        let counts = self.get_request_counts(ctx).unwrap_or_default();
        let total: i64 = counts.values().sum::<i64>().abs();
        let admin_url = self.admin_url(ctx);
        let mut links: Vec<(String, String, String, bool)> = Vec::new();
        let all_label = sprintf(&_nx(ctx, "All <span class=\"count\">(%s)</span>", "All <span class=\"count\">(%s)</span>", total, "requests"), &[&number_format_i18n(ctx, total)]);
        links.push(("all".into(), esc_url(ctx, &admin_url), all_label, current_status.is_empty()));
        for status in rf_models::post_types::_wp_privacy_statuses().keys() {
            let Some(obj) = rf_models::post_types::get_post_status_object(ctx, status) else { continue };
            let n = counts.get(*status).copied().unwrap_or(0).abs();
            if n == 0 {
                continue;
            }
            let label = sprintf(&rf_l10n::l10n::translate_nooped_plural(ctx, &rf_l10n::l10n::NoopedPlural { singular: obj.label_count.0.clone(), plural: obj.label_count.1.clone(), context: None, domain: None }, n, "default"), &[&number_format_i18n(ctx, n)]);
            let link = rf_core::util::add_query_arg(&[("filter-status", Some(status))], &admin_url);
            links.push((status.to_string(), esc_url(ctx, &link), label, *status == current_status));
        }
        rf_admin::list_table::get_views_links(ctx, &links)
    }
}

// ---------------------------------------------------------------------------------------
// Screens
// ---------------------------------------------------------------------------------------

/// `wp-admin/export-personal-data.php`.
pub fn export_personal_data_php(ctx: &Ctx) -> RfResult<Response> {
    privacy_screen(ctx, RequestKind::Export)
}

/// `wp-admin/erase-personal-data.php`.
pub fn erase_personal_data_php(ctx: &Ctx) -> RfResult<Response> {
    privacy_screen(ctx, RequestKind::Removal)
}

fn privacy_screen(ctx: &Ctx, kind: RequestKind) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let export = kind == RequestKind::Export;
    if export {
        if !can(ctx, "export_others_personal_data") {
            return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to export personal data on this site.")));
        }
    } else if !can(ctx, "erase_others_personal_data") || !can(ctx, "delete_users") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to erase personal data on this site.")));
    }
    let title = if export { __(ctx, "Export Personal Data") } else { __(ctx, "Erase Personal Data") };
    rf_admin::state::set_title(ctx, &title);
    help_tabs(ctx, export);
    _wp_personal_data_handle_actions(ctx)?;
    _wp_personal_data_cleanup_requests(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "privacy-tools");
    let option = if export { "export_personal_data_requests_per_page" } else { "remove_personal_data_requests_per_page" };
    rf_admin::screen::add_screen_option(ctx, "per_page", json!({"default": 20, "option": option}));
    let mut table = WpPrivacyRequestsTable::new(ctx, kind);
    {
        let screen = table.base.screen.clone();
        let mut sc = screen.borrow_mut();
        let (v, p, l) = if export {
            (__(ctx, "Filter export personal data list"), __(ctx, "Export personal data list navigation"), __(ctx, "Export personal data list"))
        } else {
            (__(ctx, "Filter erase personal data list"), __(ctx, "Erase personal data list navigation"), __(ctx, "Erase personal data list"))
        };
        sc.set_screen_reader_content(ctx, &[("heading_views", &v), ("heading_pagination", &p), ("heading_list", &l)]);
    }
    table.process_bulk_action(ctx)?;
    table.prepare_items(ctx)?;
    admin_header(ctx)?;
    e(ctx, "\n<div class=\"wrap nosubsub\">\n\t<h1>");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n\t<p>");
    if export {
        e(ctx, &__(ctx, "This tool helps site owners comply with local laws and regulations by exporting known data for a given user in a .zip file."));
    } else {
        e(ctx, &__(ctx, "This tool helps site owners comply with local laws and regulations by deleting or anonymizing known data for a given user."));
    }
    e(ctx, "</p>\n\t<hr class=\"wp-header-end\" />\n\n\t");
    settings_errors(ctx, "", false, false);
    e(ctx, "\n\t<form action=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, kind.page())));
    e(ctx, "\" method=\"post\" class=\"wp-privacy-request-form\">\n\t\t<h2>");
    e(ctx, &if export { esc_html__(ctx, "Add Data Export Request") } else { esc_html__(ctx, "Add Data Erasure Request") });
    e(ctx, if export { "</h2>\n\t\t<div class=\"wp-privacy-request-form-field\">\n\t\t<table class=\"form-table\">\n\t\t\t\t<tr>\n\t\t\t\t\t<th scope=\"row\">\n\t\t\t\t\t\t<label for=\"username_or_email_for_privacy_request\">" } else { "</h2>\n\t\t<div class=\"wp-privacy-request-form-field\">\n\t\t\t<table class=\"form-table\">\n\t\t\t\t<tr>\n\t\t\t\t\t<th scope=\"row\">\n\t\t\t\t\t\t<label for=\"username_or_email_for_privacy_request\">" });
    e(ctx, &esc_html__(ctx, "Username or email address"));
    e(ctx, "</label>\n\t\t\t\t\t</th>\n\t\t\t\t\t<td>\n\t\t\t\t\t\t<input type=\"text\" required class=\"regular-text ltr\" id=\"username_or_email_for_privacy_request\" name=\"username_or_email_for_privacy_request\" />\n\t\t\t\t\t</td>\n\t\t\t\t</tr>\n\t\t\t\t<tr>\n\t\t\t\t\t<th scope=\"row\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Confirmation email"));
    e(ctx, if export { "\t\t\t\t\t</th>\n\t\t\t\t\t<td>\n\t\t\t\t\t\t<input type=\"checkbox\" name=\"send_confirmation_email\" id=\"send_confirmation_email\" value=\"1\" checked=\"checked\" />\n\t\t\t\t\t\t<label for=\"send_confirmation_email\">\n\t\t\t\t\t\t\t" } else { "\t\t\t\t\t</th>\n\t\t\t\t\t<td>\t\n\t\t\t\t\t\t<input type=\"checkbox\" name=\"send_confirmation_email\" id=\"send_confirmation_email\" value=\"1\" checked=\"checked\" />\n\t\t\t\t\t\t<label for=\"send_confirmation_email\">\n\t\t\t\t\t\t\t" });
    e(ctx, &if export { __(ctx, "Send personal data export confirmation email.") } else { __(ctx, "Send personal data erasure confirmation email.") });
    e(ctx, "\t\t\t\t\t\t</label>\n\t\t\t\t\t</td>\n\t\t\t\t</tr>\n\t\t\t</table>\n\t\t\t<p class=\"submit\">\n\t\t\t\t");
    submit_button(ctx, &__(ctx, "Send Request"), "secondary", "submit", false, None);
    e(ctx, "\t\t\t</p>\n\t\t</div>\n\t\t");
    e(ctx, &wp_nonce_field(ctx, "personal-data-request", "_wpnonce", true));
    if export {
        e(ctx, "\t\t<input type=\"hidden\" name=\"action\" value=\"add_export_personal_data_request\" />\n\t\t<input type=\"hidden\" name=\"type_of_action\" value=\"export_personal_data\" />\n\t</form>\n\t<hr />\n\n\t");
    } else {
        e(ctx, "\t\t<input type=\"hidden\" name=\"action\" value=\"add_remove_personal_data_request\" />\n\t\t<input type=\"hidden\" name=\"type_of_action\" value=\"remove_personal_data\" />\n\t</form>\n\t<hr />\n\n\t");
    }
    table.views(ctx);
    e(ctx, "\n\t<form class=\"search-form wp-clearfix\">\n\t\t");
    table.search_box(ctx, &__(ctx, "Search Requests"), "requests");
    let hidden = |k: &str| req(ctx, k).map(|v| esc_attr(ctx, &sanitize_text_field(ctx, &v))).unwrap_or_default();
    e(ctx, "\t\t<input type=\"hidden\" name=\"filter-status\" value=\"");
    e(ctx, &hidden("filter-status"));
    e(ctx, "\" />\n\t\t<input type=\"hidden\" name=\"orderby\" value=\"");
    e(ctx, &hidden("orderby"));
    e(ctx, "\" />\n\t\t<input type=\"hidden\" name=\"order\" value=\"");
    e(ctx, &hidden("order"));
    e(ctx, "\" />\n\t</form>\n\n\t<form method=\"post\">\n\t\t");
    table.display(ctx);
    e(ctx, "\t</form>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

fn help_tabs(ctx: &Ctx, export: bool) {
    let Some(screen) = get_current_screen(ctx) else { return };
    let mut sc = screen.borrow_mut();
    let overview = if export {
        format!(
            "<p>{}</p><p>{}</p><p>{}</p><p><strong>{}</strong></p>",
            __(ctx, "This screen is where you manage requests for an export of personal data."),
            __(ctx, "Privacy Laws around the world require businesses and online services to provide an export of some of the data they collect about an individual, and to deliver that export on request. The rights those laws enshrine are sometimes called the \"Right of Data Portability\". It allows individuals to obtain and reuse their personal data for their own purposes across different services. It allows them to move, copy or transfer personal data easily from one IT environment to another."),
            __(ctx, "The tool associates data stored in WordPress with a supplied email address, including profile data and comments."),
            __(ctx, "Note: Since this tool only gathers data from WordPress and participating plugins, you may need to do more to comply with export requests. For example, you should also send the requester some of the data collected from or stored with the 3rd party services your organization uses.")
        )
    } else {
        format!(
            "<p>{}</p><p>{}</p><p>{}</p><p><strong>{}</strong></p>",
            __(ctx, "This screen is where you manage requests to erase personal data."),
            __(ctx, "Privacy Laws around the world require businesses and online services to delete, anonymize, or forget the data they collect about an individual. The rights those laws enshrine are sometimes called the \"Right to be Forgotten\"."),
            __(ctx, "The tool associates data stored in WordPress with a supplied email address, including profile data and comments."),
            __(ctx, "Note: As this tool only gathers data from WordPress and participating plugins, you may need to do more to comply with erasure requests. For example, you are also responsible for ensuring that data collected by or stored with the 3rd party services your organization uses gets deleted.")
        )
    };
    sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &overview));
    let default_data = if export {
        format!(
            "<p>{}</p><p>{}</p><p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "WordPress collects (but <em>never</em> publishes) a limited amount of data from registered users who have logged in to the site. Generally, these users are people who contribute to the site in some way -- content, store management, and so on. With rare exceptions, these users do not include occasional visitors who might have registered to comment on articles or buy products. The data WordPress retains can include:"),
            __(ctx, "<strong>Profile Information</strong> &mdash; user email address, username, display name, nickname, first name, last name, description/bio, and registration date."),
            __(ctx, "<strong>Community Events Location</strong> &mdash; The IP Address of the user, which populates the Upcoming Community Events dashboard widget with relevant information."),
            __(ctx, "<strong>Session Tokens</strong> &mdash; User login information, IP Addresses, Expiration Date, User Agent (Browser/OS), and Last Login."),
            __(ctx, "<strong>Comments</strong> &mdash; For user comments, Email Address, IP Address, User Agent (Browser/OS), Date/Time, Comment Content, and Content URL."),
            __(ctx, "<strong>Media</strong> &mdash; A list of URLs for media files the user uploads.")
        )
    } else {
        format!(
            "<p>{}</p><p>{}</p><p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "WordPress collects (but <em>never</em> publishes) a limited amount of data from logged-in users but then deletes it or anonymizes it. That data can include:"),
            __(ctx, "<strong>Profile Information</strong> &mdash; user email address, username, display name, nickname, first name, last name, description/bio, and registration date."),
            __(ctx, "<strong>Community Events Location</strong> &mdash; The IP Address of the user which is used for the Upcoming Community Events shown in the dashboard widget."),
            __(ctx, "<strong>Session Tokens</strong> &mdash; User login information, IP Addresses, Expiration Date, User Agent (Browser/OS), and Last Login."),
            __(ctx, "<strong>Comments</strong> &mdash; WordPress does not delete comments. The software does anonymize (but, again, <em>never</em> publishes) the associated Email Address, IP Address, and User Agent (Browser/OS)."),
            __(ctx, "<strong>Media</strong> &mdash; A list of URLs for all media file uploads made by the user.")
        )
    };
    sc.add_help_tab(ctx, HelpTab::new("default-data", &__(ctx, "Default Data"), &default_data));
    let guide = format!(
        "<p>{}</p>",
        sprintf(
            &if export {
                __(ctx, "If you are not sure, check the plugin documentation or contact the plugin author to see if the plugin collects data and if it supports the Data Exporter tool. This information may be available in the <a href=\"%s\">Privacy Policy Guide</a>.")
            } else {
                __(ctx, "If you are not sure, check the plugin documentation or contact the plugin author to see if the plugin collects data and if it supports the Data Eraser tool. This information may be available in the <a href=\"%s\">Privacy Policy Guide</a>.")
            },
            &[&admin_url(ctx, "options-privacy.php?tab=policyguide")]
        )
    );
    let plugin_data = if export {
        format!(
            "<p>{}</p>{guide}<p>{}</p>",
            __(ctx, "Many plugins may collect or store personal data either in the WordPress database or remotely. Any Export Personal Data request should include data from plugins as well."),
            __(ctx, "If you are a plugin author, you can learn more about <a href=\"https://developer.wordpress.org/plugins/privacy/adding-the-personal-data-exporter-to-your-plugin/\">how to add the Personal Data Exporter to a plugin</a>.")
        )
    } else {
        format!(
            "<p>{}</p>{guide}<p>{}</p>",
            __(ctx, "Many plugins may collect or store personal data either in the WordPress database or remotely. Any Erase Personal Data request should delete data from plugins as well."),
            __(ctx, "If you are a plugin author, you can learn more about <a href=\"https://developer.wordpress.org/plugins/privacy/adding-the-personal-data-eraser-to-your-plugin/\">how to add the Personal Data Eraser to a plugin</a>.")
        )
    };
    sc.add_help_tab(ctx, HelpTab::new("plugin-data", &__(ctx, "Plugin Data"), &plugin_data));
    let doc = if export {
        __(ctx, "<a href=\"https://wordpress.org/documentation/article/tools-export-personal-data-screen/\">Documentation on Export Personal Data</a>")
    } else {
        __(ctx, "<a href=\"https://wordpress.org/documentation/article/tools-erase-personal-data-screen/\">Documentation on Erase Personal Data</a>")
    };
    sc.set_help_sidebar(&format!("<p><strong>{}</strong></p><p>{doc}</p><p>{}</p>", __(ctx, "For more information:"), __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")));
}

// ---------------------------------------------------------------------------------------
// Ajax handlers
// ---------------------------------------------------------------------------------------

fn json_err(ctx: &Ctx, msg: String) -> RfError {
    wp_send_json_error(ctx, Some(json!(msg)), None)
}

fn post_int(ctx: &Ctx, k: &str) -> i64 {
    ctx.req.post.get(k).map(value_intval).unwrap_or(0)
}

/// `wp_ajax_wp_privacy_export_personal_data()`.
pub fn wp_ajax_wp_privacy_export_personal_data(ctx: &Ctx) -> RfResult<()> {
    if !ctx.req.post.get("id").is_some_and(truthy) {
        return Err(json_err(ctx, __(ctx, "Missing request ID.")));
    }
    let request_id = post_int(ctx, "id");
    if request_id < 1 {
        return Err(json_err(ctx, __(ctx, "Invalid request ID.")));
    }
    if !can(ctx, "export_others_personal_data") {
        return Err(json_err(ctx, __(ctx, "Sorry, you are not allowed to perform this action.")));
    }
    rf_auth::nonces::check_ajax_referer(ctx, &format!("wp-privacy-export-personal-data-{request_id}"), Some("security"), true)?;
    let request_id = request_id as u64;
    let request = wp_get_user_request(ctx, request_id)?;
    let Some(request) = request.filter(|r| r.action_name == "export_personal_data") else {
        return Err(json_err(ctx, __(ctx, "Invalid request type.")));
    };
    let email_address = request.email.clone();
    if rf_formatting::sanitize::is_email(ctx, &email_address).is_none() {
        return Err(json_err(ctx, __(ctx, "A valid email address must be given.")));
    }
    if ctx.req.post.get("exporter").is_none() {
        return Err(json_err(ctx, __(ctx, "Missing exporter index.")));
    }
    let exporter_index = post_int(ctx, "exporter");
    if ctx.req.post.get("page").is_none() {
        return Err(json_err(ctx, __(ctx, "Missing page index.")));
    }
    let page = post_int(ctx, "page");
    let send_as_email = post(ctx, "sendAsEmail").is_some_and(|s| s == "true");
    let exporters = apply_filters(ctx, "wp_privacy_personal_data_exporters", json!([]), &[]);
    if !exporters.is_object() && !exporters.is_array() {
        return Err(json_err(ctx, __(ctx, "An exporter has improperly used the registration filter.")));
    }
    let exporters = as_map(exporters);
    let (response, exporter_key) = if !exporters.is_empty() {
        if exporter_index < 1 {
            return Err(json_err(ctx, __(ctx, "Exporter index cannot be negative.")));
        }
        if exporter_index as usize > exporters.len() {
            return Err(json_err(ctx, __(ctx, "Exporter index is out of range.")));
        }
        if page < 1 {
            return Err(json_err(ctx, __(ctx, "Page index cannot be less than one.")));
        }
        let (key, exporter) = exporters.iter().nth(exporter_index as usize - 1).map(|(k, v)| (k.clone(), v.clone())).unwrap_or_default();
        let Value::Object(exporter) = exporter else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected an array describing the exporter at index %s."), &[&key])));
        };
        let Some(friendly) = exporter.get("exporter_friendly_name") else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Exporter array at index %s does not include a friendly name."), &[&key])));
        };
        let friendly = vs(friendly);
        let Some(cb) = exporter.get("callback") else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Exporter does not include a callback: %s."), &[&esc_html(ctx, &friendly)])));
        };
        let Some(callback) = resolve_callback(ctx, cb) else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Exporter callback is not a valid callback: %s."), &[&esc_html(ctx, &friendly)])));
        };
        let response = callback(ctx, &email_address, page)?;
        if let Some(err) = WpError::from_value(&response) {
            return Err(wp_send_json_error(ctx, Some(wp_error_to_json(&err)), None));
        }
        if !response.is_object() && !response.is_array() {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected response as an array from exporter: %s."), &[&esc_html(ctx, &friendly)])));
        }
        let Some(data) = response.get("data") else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected data in response array from exporter: %s."), &[&esc_html(ctx, &friendly)])));
        };
        if !data.is_array() && !data.is_object() {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected data array in response array from exporter: %s."), &[&esc_html(ctx, &friendly)])));
        }
        if response.get("done").is_none() {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected done (boolean) in response array from exporter: %s."), &[&esc_html(ctx, &friendly)])));
        }
        (response, key)
    } else {
        (json!({"data": [], "done": true}), String::new())
    };
    let response = apply_filters(
        ctx,
        "wp_privacy_personal_data_export_page",
        response,
        &[json!(exporter_index), json!(email_address), json!(page), json!(request_id), json!(send_as_email), json!(exporter_key)],
    );
    if let Some(halt) = ctx.st::<ExportFileError>().borrow_mut().0.take() {
        return Err(halt);
    }
    if let Some(err) = WpError::from_value(&response) {
        return Err(wp_send_json_error(ctx, Some(wp_error_to_json(&err)), None));
    }
    Err(wp_send_json_success(ctx, Some(response), None))
}

/// `wp_ajax_wp_privacy_erase_personal_data()`.
pub fn wp_ajax_wp_privacy_erase_personal_data(ctx: &Ctx) -> RfResult<()> {
    if !ctx.req.post.get("id").is_some_and(truthy) {
        return Err(json_err(ctx, __(ctx, "Missing request ID.")));
    }
    let request_id = post_int(ctx, "id");
    if request_id < 1 {
        return Err(json_err(ctx, __(ctx, "Invalid request ID.")));
    }
    if !can(ctx, "erase_others_personal_data") || !can(ctx, "delete_users") {
        return Err(json_err(ctx, __(ctx, "Sorry, you are not allowed to perform this action.")));
    }
    rf_auth::nonces::check_ajax_referer(ctx, &format!("wp-privacy-erase-personal-data-{request_id}"), Some("security"), true)?;
    let request_id = request_id as u64;
    let Some(request) = wp_get_user_request(ctx, request_id)?.filter(|r| r.action_name == "remove_personal_data") else {
        return Err(json_err(ctx, __(ctx, "Invalid request type.")));
    };
    let email_address = request.email.clone();
    if rf_formatting::sanitize::is_email(ctx, &email_address).is_none() {
        return Err(json_err(ctx, __(ctx, "Invalid email address in request.")));
    }
    if ctx.req.post.get("eraser").is_none() {
        return Err(json_err(ctx, __(ctx, "Missing eraser index.")));
    }
    let eraser_index = post_int(ctx, "eraser");
    if ctx.req.post.get("page").is_none() {
        return Err(json_err(ctx, __(ctx, "Missing page index.")));
    }
    let page = post_int(ctx, "page");
    let erasers = as_map(apply_filters(ctx, "wp_privacy_personal_data_erasers", json!([]), &[]));
    let (response, eraser_key) = if !erasers.is_empty() {
        if eraser_index < 1 {
            return Err(json_err(ctx, __(ctx, "Eraser index cannot be less than one.")));
        }
        if eraser_index as usize > erasers.len() {
            return Err(json_err(ctx, __(ctx, "Eraser index is out of range.")));
        }
        if page < 1 {
            return Err(json_err(ctx, __(ctx, "Page index cannot be less than one.")));
        }
        let idx = eraser_index.to_string();
        let (key, eraser) = erasers.iter().nth(eraser_index as usize - 1).map(|(k, v)| (k.clone(), v.clone())).unwrap_or_default();
        let Value::Object(eraser) = eraser else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Expected an array describing the eraser at index %d."), &[&idx])));
        };
        let Some(friendly) = eraser.get("eraser_friendly_name") else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Eraser array at index %d does not include a friendly name."), &[&idx])));
        };
        let friendly = esc_html(ctx, &vs(friendly));
        let Some(cb) = eraser.get("callback") else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Eraser does not include a callback: %s."), &[&friendly])));
        };
        let Some(callback) = resolve_callback(ctx, cb) else {
            return Err(json_err(ctx, sprintf(&__(ctx, "Eraser callback is not valid: %s."), &[&friendly])));
        };
        let response = callback(ctx, &email_address, page)?;
        if let Some(err) = WpError::from_value(&response) {
            return Err(wp_send_json_error(ctx, Some(wp_error_to_json(&err)), None));
        }
        let fmt2 = |m: &str| sprintf(&__(ctx, m), &[&friendly, &idx]);
        if !response.is_object() && !response.is_array() {
            return Err(json_err(ctx, fmt2("Did not receive array from %1$s eraser (index %2$d).")));
        }
        if response.get("items_removed").is_none() {
            return Err(json_err(ctx, fmt2("Expected items_removed key in response array from %1$s eraser (index %2$d).")));
        }
        if response.get("items_retained").is_none() {
            return Err(json_err(ctx, fmt2("Expected items_retained key in response array from %1$s eraser (index %2$d).")));
        }
        let Some(messages) = response.get("messages") else {
            return Err(json_err(ctx, fmt2("Expected messages key in response array from %1$s eraser (index %2$d).")));
        };
        if !messages.is_array() && !messages.is_object() {
            return Err(json_err(ctx, fmt2("Expected messages key to reference an array in response array from %1$s eraser (index %2$d).")));
        }
        if response.get("done").is_none() {
            return Err(json_err(ctx, fmt2("Expected done flag in response array from %1$s eraser (index %2$d).")));
        }
        (response, key)
    } else {
        (json!({"items_removed": false, "items_retained": false, "messages": [], "done": true}), String::new())
    };
    let response = apply_filters(
        ctx,
        "wp_privacy_personal_data_erasure_page",
        response,
        &[json!(eraser_index), json!(email_address), json!(page), json!(request_id), json!(eraser_key)],
    );
    if let Some(halt) = ctx.st::<ExportFileError>().borrow_mut().0.take() {
        return Err(halt);
    }
    if let Some(err) = WpError::from_value(&response) {
        return Err(wp_send_json_error(ctx, Some(wp_error_to_json(&err)), None));
    }
    Err(wp_send_json_success(ctx, Some(response), None))
}

fn resolve_callback(ctx: &Ctx, cb: &Value) -> Option<PersonalDataCallback> {
    let name = match cb {
        Value::String(s) => s.clone(),
        _ => return None,
    };
    callbacks(ctx).callbacks.get(&name).cloned()
}

/// `wp_privacy_process_personal_data_export_page()` (on `wp_privacy_personal_data_export_page`).
pub fn wp_privacy_process_personal_data_export_page(ctx: &Ctx, response: Value, args: &[Value]) -> RfResult<Value> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let exporter_index = value_intval(&arg(0));
    let page = value_intval(&arg(2));
    let request_id = value_intval(&arg(3)).max(0) as u64;
    let send_as_email = truthy(&arg(4));
    if !response.is_object() || response.get("done").is_none() || !response.get("data").is_some_and(|d| d.is_array() || d.is_object()) {
        return Ok(response);
    }
    if !wp_get_user_request(ctx, request_id)?.is_some_and(|r| r.action_name == "export_personal_data") {
        return Err(json_err(ctx, __(ctx, "Invalid request ID when merging personal data to export.")));
    }
    let mut export_data: Vec<Value> = Vec::new();
    if exporter_index == 1 && page == 1 {
        rf_models::meta::update_post_meta(ctx, request_id, "_export_data_raw", json!([]), &Value::Null)?;
    } else {
        let acc = rf_models::meta::get_post_meta(ctx, request_id, "_export_data_raw", true)?;
        if truthy(&acc) {
            export_data = php_values(&acc);
        }
    }
    export_data.extend(php_values(response.get("data").unwrap_or(&Value::Null)));
    rf_models::meta::update_post_meta(ctx, request_id, "_export_data_raw", Value::Array(export_data.clone()), &Value::Null)?;
    let exporters = as_map(apply_filters(ctx, "wp_privacy_personal_data_exporters", json!([]), &[]));
    let is_last = exporters.len() as i64 == exporter_index;
    if !is_last || !truthy(response.get("done").unwrap_or(&Value::Null)) {
        return Ok(response);
    }
    let mut groups: Map<String, Value> = Map::new();
    for datum in &export_data {
        let group_id = datum.get("group_id").map(vs).unwrap_or_default();
        let group_label = datum.get("group_label").cloned().unwrap_or(Value::Null);
        let group_description = datum.get("group_description").filter(|v| truthy(v)).cloned().unwrap_or(json!(""));
        let g = groups.entry(group_id).or_insert_with(|| json!({"group_label": group_label, "group_description": group_description, "items": {}}));
        let item_id = datum.get("item_id").map(vs).unwrap_or_default();
        let items = g["items"].as_object_mut().expect("items map");
        let old = items.get(&item_id).map(php_values).unwrap_or_default();
        let mut merged = php_values(datum.get("data").unwrap_or(&Value::Null));
        merged.extend(old);
        items.insert(item_id, Value::Array(merged));
    }
    rf_models::meta::delete_post_meta(ctx, request_id, "_export_data_raw", &Value::Null)?;
    rf_models::meta::update_post_meta(ctx, request_id, "_export_data_grouped", Value::Object(groups), &Value::Null)?;
    do_action(ctx, "wp_privacy_personal_data_export_file", &[json!(request_id)]);
    if let Some(err) = ctx.st::<ExportFileError>().borrow_mut().0.take() {
        return Err(err);
    }
    rf_models::meta::delete_post_meta(ctx, request_id, "_export_data_grouped", &Value::Null)?;
    let mut response = response;
    if send_as_email {
        if let Err(e) = wp_privacy_send_personal_data_export_email(ctx, request_id)? {
            return Err(json_err(ctx, e.get_error_message().to_string()));
        }
        _wp_privacy_completed_request(ctx, request_id)?.ok();
    } else {
        let name = vs(&rf_models::meta::get_post_meta(ctx, request_id, "_export_file_name", true)?);
        let url = format!("{}{name}", wp_privacy_exports_url(ctx));
        if !url.is_empty() {
            response["url"] = json!(url);
        }
    }
    Ok(response)
}

/// `wp_privacy_process_personal_data_erasure_page()` (on `wp_privacy_personal_data_erasure_page`).
pub fn wp_privacy_process_personal_data_erasure_page(ctx: &Ctx, response: Value, args: &[Value]) -> RfResult<Value> {
    let eraser_index = args.first().map(value_intval).unwrap_or(0);
    let request_id = args.get(3).map(value_intval).unwrap_or(0).max(0) as u64;
    if !response.is_object() {
        return Ok(response);
    }
    for k in ["done", "items_removed", "items_retained", "messages"] {
        if response.get(k).is_none() {
            return Ok(response);
        }
    }
    if !wp_get_user_request(ctx, request_id)?.is_some_and(|r| r.action_name == "remove_personal_data") {
        return Err(json_err(ctx, __(ctx, "Invalid request ID when processing personal data to erase.")));
    }
    let erasers = as_map(apply_filters(ctx, "wp_privacy_personal_data_erasers", json!([]), &[]));
    if erasers.len() as i64 != eraser_index || !truthy(&response["done"]) {
        return Ok(response);
    }
    _wp_privacy_completed_request(ctx, request_id)?.ok();
    do_action(ctx, "wp_privacy_personal_data_erased", &[json!(request_id)]);
    Ok(response)
}

fn php_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        other => vec![other.clone()],
    }
}

/// A `wp_send_json_error()` raised inside the `wp_privacy_personal_data_export_file` action.
#[derive(Default)]
struct ExportFileError(Option<RfError>);

/// `wp_privacy_exports_dir()`.
pub fn wp_privacy_exports_dir(ctx: &Ctx) -> String {
    let up = rf_models::attachments::wp_upload_dir(ctx, None, true);
    let dir = format!("{}/wp-personal-data-exports/", up.basedir.trim_end_matches('/'));
    vs(&apply_filters(ctx, "wp_privacy_exports_dir", json!(dir), &[]))
}

/// `wp_privacy_exports_url()`.
pub fn wp_privacy_exports_url(ctx: &Ctx) -> String {
    let up = rf_models::attachments::wp_upload_dir(ctx, None, true);
    let url = format!("{}/wp-personal-data-exports/", up.baseurl.trim_end_matches('/'));
    vs(&apply_filters(ctx, "wp_privacy_exports_url", json!(url), &[]))
}

/// `wp_privacy_generate_personal_data_export_group_html( $group_data, $group_id, $groups_count )`.
pub fn wp_privacy_generate_personal_data_export_group_html(ctx: &Ctx, group: &Value, group_id: &str, groups_count: usize) -> String {
    let label = group.get("group_label").map(vs).unwrap_or_default();
    let id_attr = rf_formatting::sanitize::sanitize_title_with_dashes(&format!("{label}-{group_id}"), "", "display");
    let mut html = format!("<h2 id=\"{}\">{}", esc_attr(ctx, &id_attr), esc_html(ctx, &label));
    let items = php_entries_of(group.get("items").unwrap_or(&Value::Null));
    if items.len() > 1 {
        html.push_str(&format!(" <span class=\"count\">({})</span>", items.len()));
    }
    html.push_str("</h2>");
    if let Some(d) = group.get("group_description").filter(|d| truthy(d)) {
        html.push_str(&format!("<p>{}</p>", esc_html(ctx, &vs(d))));
    }
    html.push_str("<div>");
    let allowed = personal_data_export_kses();
    for (_, item) in items {
        html.push_str("<table><tbody>");
        for datum in php_values(&item) {
            let mut value = datum.get("value").map(vs).unwrap_or_default();
            if !value.contains(' ') && (value.starts_with("http://") || value.starts_with("https://")) {
                value = format!("<a href=\"{}\">{}</a>", esc_url(ctx, &value), esc_html(ctx, &value));
            }
            html.push_str(&format!(
                "<tr><th>{}</th><td>{}</td></tr>",
                esc_html(ctx, &datum.get("name").map(vs).unwrap_or_default()),
                rf_formatting::kses::wp_kses(ctx, &value, rf_formatting::kses::AllowedHtml::Html(&allowed), &[])
            ));
        }
        html.push_str("</tbody></table>");
    }
    if groups_count > 1 {
        html.push_str(&format!("<div class=\"return-to-top\"><a href=\"#top\"><span aria-hidden=\"true\">&uarr; </span> {}</a></div>", esc_html__(ctx, "Go to top")));
    }
    html.push_str("</div>");
    html
}

/// `wp_kses_allowed_html( 'personal_data_export' )`'s context (filtered `wp_kses_allowed_html`
/// over the `post` tags is approximated by the tags the core exporters emit).
fn personal_data_export_kses() -> Value {
    json!({
        "a": {"href": true, "target": true},
        "br": {},
    })
}

fn php_entries_of(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
        _ => Vec::new(),
    }
}

/// `wp_privacy_generate_personal_data_export_file( $request_id )` (on
/// `wp_privacy_personal_data_export_file`): writes `export.json` + `index.html` into a zip.
pub fn wp_privacy_generate_personal_data_export_file(ctx: &Ctx, request_id: u64) -> RfResult<()> {
    let fail = |ctx: &Ctx, m: String| {
        ctx.st::<ExportFileError>().borrow_mut().0 = Some(json_err(ctx, m));
        Ok(())
    };
    let Some(request) = wp_get_user_request(ctx, request_id)?.filter(|r| r.action_name == "export_personal_data") else {
        return fail(ctx, __(ctx, "Invalid request ID when generating personal data export file."));
    };
    let email = request.email.clone();
    if rf_formatting::sanitize::is_email(ctx, &email).is_none() {
        return fail(ctx, __(ctx, "Invalid email address when generating personal data export file."));
    }
    let exports_dir = wp_privacy_exports_dir(ctx);
    let exports_url = wp_privacy_exports_url(ctx);
    if std::fs::create_dir_all(&exports_dir).is_err() {
        return fail(ctx, __(ctx, "Unable to create personal data export folder."));
    }
    let index = format!("{exports_dir}index.php");
    if !std::path::Path::new(&index).exists() && std::fs::write(&index, "<?php\n// Silence is golden.\n").is_err() {
        return fail(ctx, __(ctx, "Unable to protect personal data export folder from browsing."));
    }
    let obscura = rf_core::util::wp_generate_password(32, false, false);
    let file_basename = format!("wp-personal-data-file-{obscura}");
    let title = sprintf(&__(ctx, "Personal Data Export for %s"), &[&email]);
    let about = json!({
        "group_label": _x(ctx, "About", "personal data group label"),
        "group_description": _x(ctx, "Overview of export report.", "personal data group description"),
        "items": {"about-1": [
            {"name": _x(ctx, "Report generated for", "email address"), "value": email},
            {"name": _x(ctx, "For site", "website name"), "value": get_bloginfo(ctx, "name")},
            {"name": _x(ctx, "At URL", "website URL"), "value": get_bloginfo(ctx, "url")},
            {"name": _x(ctx, "On", "date/time"), "value": rf_l10n::date::current_time_mysql(ctx, false)},
        ]},
    });
    let grouped = rf_models::meta::get_post_meta(ctx, request_id, "_export_data_grouped", true)?;
    let groups: Option<Map<String, Value>> = match grouped {
        Value::Object(m) => {
            let mut g = Map::new();
            g.insert("about".into(), about);
            for (k, v) in m {
                g.insert(k, v);
            }
            Some(g)
        }
        Value::Array(a) => {
            let mut g = Map::new();
            g.insert("about".into(), about);
            for (i, v) in a.into_iter().enumerate() {
                g.insert(i.to_string(), v);
            }
            Some(g)
        }
        _ => None,
    };
    let groups_count = groups.as_ref().map(Map::len).unwrap_or(0);
    let groups_json = rf_core::util::wp_json_encode(&groups.clone().map(Value::Object).unwrap_or(Value::Null));
    let json_report = format!("{{\"{title}\":{groups_json}}}");
    let mut html = String::from("<!DOCTYPE html>\n<html>\n<head>\n<meta http-equiv='Content-Type' content='text/html; charset=UTF-8' />\n<style>");
    html.push_str("body { color: black; font-family: Arial, sans-serif; font-size: 11pt; margin: 15px auto; width: 860px; }table { background: #f0f0f0; border: 1px solid #ddd; margin-bottom: 20px; width: 100%; }th { padding: 5px; text-align: left; width: 20%; }td { padding: 5px; }tr:nth-child(odd) { background-color: #fafafa; }.return-to-top { text-align: right; }</style><title>");
    html.push_str(&esc_html(ctx, &title));
    html.push_str("</title></head>\n<body>\n");
    html.push_str(&format!("<h1 id=\"top\">{}</h1>", esc_html__(ctx, "Personal Data Export")));
    let entries: Vec<(String, Value)> = groups.clone().map(|g| g.into_iter().collect()).unwrap_or_default();
    if groups_count > 1 {
        html.push_str(&format!("<div id=\"table_of_contents\"><h2>{}</h2><ul>", esc_html__(ctx, "Table of Contents")));
        for (gid, g) in &entries {
            let gl = g.get("group_label").map(vs).unwrap_or_default();
            let mut label = esc_html(ctx, &gl);
            let id_attr = rf_formatting::sanitize::sanitize_title_with_dashes(&format!("{gl}-{gid}"), "", "display");
            let n = php_entries_of(g.get("items").unwrap_or(&Value::Null)).len();
            if n > 1 {
                label.push_str(&format!(" <span class=\"count\">({n})</span>"));
            }
            html.push_str(&format!("<li><a href=\"#{}\">{label}</a></li>", esc_attr(ctx, &id_attr)));
        }
        html.push_str("</ul></div>");
    }
    for (gid, g) in &entries {
        html.push_str(&wp_privacy_generate_personal_data_export_group_html(ctx, g, gid, groups_count));
    }
    html.push_str("</body>\n</html>\n");
    let mut archive_filename = vs(&rf_models::meta::get_post_meta(ctx, request_id, "_export_file_name", true)?);
    let old_path = vs(&rf_models::meta::get_post_meta(ctx, request_id, "_export_file_path", true)?);
    let archive_pathname;
    if !archive_filename.is_empty() {
        archive_pathname = format!("{exports_dir}{archive_filename}");
    } else if !old_path.is_empty() {
        archive_filename = basename(&old_path, "");
        archive_pathname = old_path;
        rf_models::meta::update_post_meta(ctx, request_id, "_export_file_name", json!(archive_filename), &Value::Null)?;
        rf_models::meta::delete_post_meta(ctx, request_id, "_export_file_url", &Value::Null)?;
        rf_models::meta::delete_post_meta(ctx, request_id, "_export_file_path", &Value::Null)?;
    } else {
        archive_filename = format!("{file_basename}.zip");
        archive_pathname = format!("{exports_dir}{archive_filename}");
        rf_models::meta::update_post_meta(ctx, request_id, "_export_file_name", json!(archive_filename), &Value::Null)?;
    }
    let archive_url = format!("{exports_url}{archive_filename}");
    let _ = std::fs::remove_file(&archive_pathname);
    let zip = zip_store(&[("export.json", json_report.as_bytes()), ("index.html", html.as_bytes())], ctx.time());
    if std::fs::write(&archive_pathname, zip).is_err() {
        return fail(ctx, __(ctx, "Unable to open personal data export file (archive) for writing."));
    }
    let html_path = format!("{exports_dir}{file_basename}.html");
    let json_path = format!("{exports_dir}{file_basename}.json");
    do_action(ctx, "wp_privacy_personal_data_export_file_created", &[json!(archive_pathname), json!(archive_url), json!(html_path), json!(request_id), json!(json_path)]);
    Ok(())
}

/// A minimal deflate-compressed zip archive (what `ZipArchive::addFile()` produces).
fn zip_store(files: &[(&str, &[u8])], time: i64) -> Vec<u8> {
    use std::io::Write;
    let dt = chrono::DateTime::from_timestamp(time, 0).unwrap_or_default().naive_utc();
    use chrono::{Datelike, Timelike};
    let dos_time = ((dt.hour() << 11) | (dt.minute() << 5) | (dt.second() / 2)) as u16;
    let dos_date = ((((dt.year() - 1980).max(0) as u32) << 9) | (dt.month() << 5) | dt.day()) as u16;
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in files {
        let crc = crc32fast::hash(data);
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = enc.write_all(data);
        let comp = enc.finish().unwrap_or_default();
        let offset = out.len() as u32;
        let mut h: Vec<u8> = Vec::new();
        h.extend_from_slice(&0x04034b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&dos_time.to_le_bytes());
        h.extend_from_slice(&dos_date.to_le_bytes());
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(&comp);
        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&dos_time.to_le_bytes());
        central.extend_from_slice(&dos_date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0u8; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// `wp_privacy_send_personal_data_export_email( $request_id )`.
pub fn wp_privacy_send_personal_data_export_email(ctx: &Ctx, request_id: u64) -> RfResult<Result<(), WpError>> {
    let Some(request) = wp_get_user_request(ctx, request_id)?.filter(|r| r.action_name == "export_personal_data") else {
        return Ok(Err(WpError::new("invalid_request", __(ctx, "Invalid request ID when sending personal data export email."))));
    };
    let switched = if request.user_id != 0 {
        rf_l10n::l10n::switch_to_user_locale(ctx, request.user_id)
    } else {
        let loc = rf_l10n::l10n::get_locale(ctx);
        rf_l10n::l10n::switch_to_locale(ctx, &loc)
    };
    let expiration = value_intval(&apply_filters(ctx, "wp_privacy_export_expiration", json!(3 * 86400), &[]));
    let expiration_date = rf_l10n::date::date_i18n(ctx, &vs(&rf_core::options::get_option(ctx, "date_format")), Some(ctx.time() + expiration), false);
    let file = vs(&rf_models::meta::get_post_meta(ctx, request_id, "_export_file_name", true)?);
    let export_file_url = format!("{}{file}", wp_privacy_exports_url(ctx));
    let site_name = rf_auth::fmt::wp_specialchars_decode_quotes(&vs(&rf_core::options::get_option(ctx, "blogname")));
    let site_url = rf_core::links::home_url(ctx, "");
    let request_email = vs(&apply_filters(ctx, "wp_privacy_personal_data_email_to", json!(request.email), &[request.to_value()]));
    let email_data = json!({
        "request": request.to_value(),
        "expiration": expiration,
        "expiration_date": expiration_date,
        "message_recipient": request_email,
        "export_file_url": export_file_url,
        "sitename": site_name,
        "siteurl": site_url,
    });
    let subject = sprintf(&__(ctx, "[%s] Personal Data Export"), &[&site_name]);
    let subject = vs(&apply_filters(ctx, "wp_privacy_personal_data_email_subject", json!(subject), &[json!(site_name), email_data.clone()]));
    let text = __(ctx, "Howdy,\n\nYour request for an export of personal data has been completed. You may\ndownload your personal data by clicking on the link below. For privacy\nand security, we will automatically delete the file on ###EXPIRATION###,\nso please download it before then.\n\n###LINK###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###");
    let content = vs(&apply_filters(ctx, "wp_privacy_personal_data_email_content", json!(text), &[json!(request_id), email_data.clone()]));
    let content = content
        .replace("###EXPIRATION###", &expiration_date)
        .replace("###LINK###", &rf_formatting::escape::sanitize_url(ctx, &export_file_url, None))
        .replace("###EMAIL###", &request_email)
        .replace("###SITENAME###", &site_name)
        .replace("###SITEURL###", &rf_formatting::escape::sanitize_url(ctx, &site_url, None));
    let headers = apply_filters(ctx, "wp_privacy_personal_data_email_headers", json!(""), &[json!(subject), json!(content), json!(request_id), email_data]);
    let headers: Vec<String> = match headers {
        Value::Array(a) => a.iter().map(vs).collect(),
        v => vs(&v).lines().filter(|l| !l.is_empty()).map(str::to_string).collect(),
    };
    let ok = rf_auth::reset::wp_mail(ctx, &rf_auth::reset::MailMessage { to: request_email, subject, message: content, headers, attachments: Vec::new() });
    if switched {
        rf_l10n::l10n::restore_previous_locale(ctx);
    }
    if !ok {
        return Ok(Err(WpError::new("privacy_email_error", __(ctx, "Unable to send personal data export email."))));
    }
    Ok(Ok(()))
}

/// Install the privacy Ajax handlers, the core exporter/eraser registrations and the
/// page-processing filters (see the crate's "Wiring" docs).
pub fn register(b: &mut rf_core::AppBuilder) {
    {
        let reg = b.registry::<PersonalDataCallbacks>();
        let user: PersonalDataCallback = Arc::new(|ctx, email, _| wp_user_personal_data_exporter(ctx, email));
        let comments: PersonalDataCallback = Arc::new(wp_comments_personal_data_exporter);
        let media: PersonalDataCallback = Arc::new(rf_media::shortcodes::wp_media_personal_data_exporter);
        let eraser: PersonalDataCallback = Arc::new(wp_comments_personal_data_eraser);
        reg.callbacks.entry("wp_user_personal_data_exporter".into()).or_insert(user);
        reg.callbacks.entry("wp_comments_personal_data_exporter".into()).or_insert(comments);
        reg.callbacks.entry("wp_media_personal_data_exporter".into()).or_insert(media);
        reg.callbacks.entry("wp_comments_personal_data_eraser".into()).or_insert(eraser);
    }
    let h = &mut b.hooks;
    h.add_filter("wp_privacy_personal_data_exporters", "wp_register_comment_personal_data_exporter", 10, |ctx, v, _| wp_register_comment_personal_data_exporter(ctx, v));
    h.add_filter("wp_privacy_personal_data_exporters", "wp_register_user_personal_data_exporter", 1, |ctx, v, _| wp_register_user_personal_data_exporter(ctx, v));
    h.add_filter("wp_privacy_personal_data_erasers", "wp_register_comment_personal_data_eraser", 10, |ctx, v, _| wp_register_comment_personal_data_eraser(ctx, v));
    h.add_filter("wp_privacy_personal_data_erasure_page", "wp_privacy_process_personal_data_erasure_page", 10, |ctx, v, args| {
        match wp_privacy_process_personal_data_erasure_page(ctx, v.clone(), args) {
            Ok(r) => r,
            Err(e) => {
                ctx.st::<ExportFileError>().borrow_mut().0 = Some(e);
                v
            }
        }
    });
    h.add_filter("wp_privacy_personal_data_export_page", "wp_privacy_process_personal_data_export_page", 10, |ctx, v, args| {
        match wp_privacy_process_personal_data_export_page(ctx, v.clone(), args) {
            Ok(r) => r,
            Err(e) => {
                ctx.st::<ExportFileError>().borrow_mut().0 = Some(e);
                v
            }
        }
    });
    h.add_action("wp_privacy_personal_data_export_file", "wp_privacy_generate_personal_data_export_file", 10, |ctx, args| {
        let id = args.first().map(value_intval).unwrap_or(0).max(0) as u64;
        if let Err(e) = wp_privacy_generate_personal_data_export_file(ctx, id) {
            ctx.st::<ExportFileError>().borrow_mut().0 = Some(e);
        }
    });
    let ajax = rf_admin::ajax::ajax_handlers_mut(b);
    ajax.handlers.insert("wp-privacy-export-personal-data".into(), Arc::new(|ctx| {
        let r = wp_ajax_wp_privacy_export_personal_data(ctx);
        take_halt(ctx, r)
    }));
    ajax.handlers.insert("wp-privacy-erase-personal-data".into(), Arc::new(|ctx| {
        let r = wp_ajax_wp_privacy_erase_personal_data(ctx);
        take_halt(ctx, r)
    }));
}

/// A `wp_send_json_error()` raised inside a filter callback halts the request first.
fn take_halt(ctx: &Ctx, r: RfResult<()>) -> RfResult<()> {
    if let Some(e) = ctx.st::<ExportFileError>().borrow_mut().0.take() {
        return Err(e);
    }
    r
}
