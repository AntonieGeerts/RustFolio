//! The Toolbar: `WP_Admin_Bar` (class-wp-admin-bar.php) and `admin-bar.php`.
//!
//! The bar lives in per-request state ([`with_admin_bar`]). `admin_bar_menu` callbacks
//! (WordPress passes `&$wp_admin_bar`) receive no meaningful argument in RustFolio: they call
//! [`with_admin_bar`] / [`add_node`] / [`remove_node`] instead.
//!
//! Front end (wave 3): the `template_redirect`@0 `_wp_admin_bar_init`, `wp_body_open`@0 and
//! `wp_footer`@1000 `wp_admin_bar_render` hooks are installed by [`register_hooks`], so a
//! front-end template only has to fire those actions; [`wp_admin_bar_render`] can also be
//! called directly.

use crate::avatar::get_avatar_user;
use crate::links::*;
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{Hooks, add_action, apply_filters, apply_filters_bool, did_action, do_action, has_filter_id, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};

/// One Toolbar node (`stdClass` in PHP): `id`, `title`, `parent`, `href`, `group`, `meta`.
/// `title`/`parent`/`href` use `Value::Bool(false)` for PHP `false`.
#[derive(Clone, Debug)]
pub struct AdminBarNode {
    pub id: String,
    pub title: Value,
    pub parent: Value,
    pub href: Value,
    pub group: bool,
    pub meta: Map<String, Value>,
}

impl AdminBarNode {
    fn to_value(&self) -> Value {
        json!({"id": self.id, "title": self.title, "parent": self.parent, "href": self.href, "group": self.group, "meta": self.meta})
    }
}

#[derive(Clone, Debug)]
struct Bound {
    id: String,
    title: Value,
    parent: String,
    href: Value,
    typ: &'static str,
    meta: Map<String, Value>,
    children: Vec<String>,
}

/// `WP_Admin_Bar`.
#[derive(Default, Clone, Debug)]
pub struct WpAdminBar {
    nodes: IndexMap<String, AdminBarNode>,
    bound: bool,
    bound_nodes: IndexMap<String, Bound>,
    /// `$wp_admin_bar->user->domain` (`trailingslashit( home_url() )`).
    pub user_domain: String,
}

impl WpAdminBar {
    /// `WP_Admin_Bar::add_node( $args )` with `$args` as a PHP array (`id`, `title`, `parent`,
    /// `href`, `group`, `meta`).
    pub fn add_node(&mut self, ctx: &Ctx, args: &Value) {
        let mut args = match args {
            Value::Object(m) => m.clone(),
            _ => return,
        };
        let id_empty = args.get("id").is_none_or(|v| !truthy(v));
        if id_empty {
            let title = args.get("title").cloned().unwrap_or(Value::Bool(false));
            if !truthy(&title) {
                return;
            }
            let t = sanitize_title(ctx, to_php_string(&title).trim());
            args.insert("id".into(), json!(esc_attr(ctx, &t)));
        }
        let id = to_php_string(&args["id"]);
        let mut defaults = json!({"id": false, "title": false, "parent": false, "href": false, "group": false, "meta": {}});
        if let Some(n) = self.get_node(&id) {
            defaults = n.to_value();
        }
        let dmeta = defaults.get("meta").cloned().unwrap_or(json!({}));
        if truthy_arr(&dmeta) && args.get("meta").is_some_and(truthy_arr) {
            let merged = rf_core::util::wp_parse_args(&args["meta"], &dmeta);
            args.insert("meta".into(), merged);
        }
        let a = rf_core::util::wp_parse_args(&Value::Object(args), &defaults);
        let mut parent = a["parent"].clone();
        if let Value::String(p) = &parent {
            if p == "my-account-with-avatar" {
                parent = json!("my-account");
            } else if p == "my-blogs" {
                parent = json!("my-sites");
            }
        }
        let meta = match &a["meta"] {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        self.nodes.insert(
            id.clone(),
            AdminBarNode { id, title: a["title"].clone(), parent, href: a["href"].clone(), group: truthy(&a["group"]), meta },
        );
    }

    /// `WP_Admin_Bar::add_menu()`.
    pub fn add_menu(&mut self, ctx: &Ctx, args: &Value) {
        self.add_node(ctx, args);
    }

    /// `WP_Admin_Bar::add_group( $args )`.
    pub fn add_group(&mut self, ctx: &Ctx, args: &Value) {
        let mut a = args.clone();
        a["group"] = Value::Bool(true);
        self.add_node(ctx, &a);
    }

    /// `WP_Admin_Bar::get_node( $id )`.
    pub fn get_node(&self, id: &str) -> Option<AdminBarNode> {
        if self.bound {
            return None;
        }
        let id = if id.is_empty() { "root" } else { id };
        self.nodes.get(id).cloned()
    }

    /// `WP_Admin_Bar::get_nodes()`.
    pub fn get_nodes(&self) -> Option<IndexMap<String, AdminBarNode>> {
        if self.bound || self.nodes.is_empty() {
            return None;
        }
        Some(self.nodes.clone())
    }

    /// `WP_Admin_Bar::remove_node( $id )` / `remove_menu()`.
    pub fn remove_node(&mut self, id: &str) {
        self.nodes.shift_remove(id);
    }

    /// `WP_Admin_Bar::_bind()`. Returns whether the tree was bound (false if already bound).
    fn bind(&mut self) -> bool {
        if self.bound {
            return false;
        }
        self.nodes.shift_remove("root");
        self.nodes.insert(
            "root".into(),
            AdminBarNode { id: "root".into(), title: Value::Bool(false), parent: Value::Bool(false), href: Value::Bool(false), group: false, meta: Map::new() },
        );
        let mut b: IndexMap<String, Bound> = IndexMap::new();
        for (id, n) in &self.nodes {
            let parent = if truthy(&n.parent) { to_php_string(&n.parent) } else { "root".to_string() };
            b.insert(
                id.clone(),
                Bound { id: id.clone(), title: n.title.clone(), parent, href: n.href.clone(), typ: if n.group { "group" } else { "item" }, meta: n.meta.clone(), children: vec![] },
            );
        }
        let ids: Vec<String> = b.keys().cloned().collect();
        for id in ids {
            if id == "root" {
                continue;
            }
            let node_parent = b[&id].parent.clone();
            let Some(parent) = b.get(&node_parent).cloned() else {
                continue;
            };
            let group_class = if node_parent == "root" { "ab-top-menu" } else { "ab-submenu" };
            if b[&id].typ == "group" {
                let node = b.get_mut(&id).expect("node");
                let cur = node.meta.get("class").map(to_php_string).unwrap_or_default();
                if node.meta.get("class").is_none_or(|v| !truthy(v)) {
                    node.meta.insert("class".into(), json!(group_class));
                } else {
                    node.meta.insert("class".into(), json!(format!("{cur} {group_class}")));
                }
            }
            let mut parent_id = parent.id.clone();
            let ntype = b[&id].typ;
            if parent.typ == "item" && ntype == "item" {
                let default_id = format!("{}-default", parent.id);
                if !b.contains_key(&default_id) {
                    let mut meta = Map::new();
                    meta.insert("class".into(), json!(group_class));
                    b.insert(
                        default_id.clone(),
                        Bound { id: default_id.clone(), title: Value::Bool(false), parent: parent.id.clone(), href: Value::Bool(false), typ: "group", meta, children: vec![] },
                    );
                    b.get_mut(&parent.id).expect("parent").children.push(default_id.clone());
                }
                parent_id = default_id;
            } else if parent.typ == "group" && ntype == "group" {
                let container_id = format!("{}-container", parent.id);
                if !b.contains_key(&container_id) {
                    b.insert(
                        container_id.clone(),
                        Bound { id: container_id.clone(), title: Value::Bool(false), parent: String::new(), href: Value::Bool(false), typ: "container", meta: Map::new(), children: vec![parent.id.clone()] },
                    );
                    let gp_id = b[&parent.id].parent.clone();
                    if b.contains_key(&gp_id) {
                        b.get_mut(&container_id).expect("c").parent = gp_id.clone();
                        let gp = b.get_mut(&gp_id).expect("gp");
                        match gp.children.iter().position(|c| *c == parent.id) {
                            Some(i) => gp.children[i] = container_id.clone(),
                            None => gp.children.push(container_id.clone()),
                        }
                    }
                    b.get_mut(&parent.id).expect("p").parent = container_id.clone();
                }
                parent_id = container_id;
            }
            b.get_mut(&id).expect("node").parent = parent_id.clone();
            b.get_mut(&parent_id).expect("parent").children.push(id.clone());
        }
        self.bound_nodes = b;
        self.bound = true;
        true
    }

    /// `WP_Admin_Bar::render()`.
    pub fn render(&mut self, ctx: &Ctx) {
        if self.bind() {
            self.render_root(ctx);
        }
    }

    fn render_root(&self, ctx: &Ctx) {
        let mut class = "nojq nojs".to_string();
        if wp_is_mobile(ctx) {
            class.push_str(" mobile");
        }
        ctx.echo(&format!("\t\t<div id=\"wpadminbar\" class=\"{class}\">\n\t\t\t"));
        if !ctx.is_admin() && did_action(ctx, "wp_body_open") == 0 {
            ctx.echo(&format!("\t\t\t\t<a class=\"screen-reader-shortcut\" href=\"#wp-toolbar\" tabindex=\"1\">{}</a>\n\t\t\t", __(ctx, "Skip to toolbar")));
        }
        ctx.echo(&format!("\t\t\t<div class=\"quicklinks\" id=\"wp-toolbar\" role=\"navigation\" aria-label=\"{}\">\n\t\t\t\t", esc_attr__(ctx, "Toolbar")));
        if let Some(root) = self.bound_nodes.get("root") {
            for g in &root.children {
                self.render_group(ctx, g, "");
            }
        }
        ctx.echo("\t\t\t</div>\n\t\t</div>\n\n\t\t");
    }

    fn render_container(&self, ctx: &Ctx, n: &Bound) {
        if n.typ != "container" || n.children.is_empty() {
            return;
        }
        ctx.echo(&format!("<div id=\"{}\" class=\"ab-group-container\">", esc_attr(ctx, &format!("wp-admin-bar-{}", n.id))));
        for g in &n.children {
            self.render_group(ctx, g, "");
        }
        ctx.echo("</div>");
    }

    fn render_group(&self, ctx: &Ctx, id: &str, menu_title: &str) {
        let Some(n) = self.bound_nodes.get(id) else { return };
        if n.typ == "container" {
            self.render_container(ctx, n);
            return;
        }
        if n.typ != "group" || n.children.is_empty() {
            return;
        }
        let class = match n.meta.get("class") {
            Some(c) if truthy(c) => format!(" class=\"{}\"", esc_attr(ctx, to_php_string(c).trim())),
            _ => String::new(),
        };
        let gid = esc_attr(ctx, &format!("wp-admin-bar-{}", n.id));
        if menu_title.is_empty() {
            ctx.echo(&format!("<ul role='menu' id='{gid}'{class}>"));
        } else {
            ctx.echo(&format!("<ul role='menu' aria-label='{}' id='{gid}'{class}>", esc_attr(ctx, menu_title)));
        }
        for c in &n.children {
            self.render_item(ctx, c);
        }
        ctx.echo("</ul>");
    }

    fn render_item(&self, ctx: &Ctx, id: &str) {
        let Some(n) = self.bound_nodes.get(id) else { return };
        if n.typ != "item" {
            return;
        }
        let is_parent = !n.children.is_empty();
        let has_link = truthy(&n.href);
        let is_root_top = n.parent == "root-default";
        let is_top_secondary = n.parent == "top-secondary";
        let tabindex = match n.meta.get("tabindex") {
            Some(Value::Number(x)) => Some(x.as_f64().unwrap_or(0.0) as i64),
            Some(Value::String(s)) if s.trim().parse::<f64>().is_ok() => Some(s.trim().parse::<f64>().unwrap_or(0.0) as i64),
            _ => None,
        };
        let mut aria = tabindex.map(|t| format!(" tabindex=\"{t}\"")).unwrap_or_default();
        aria.push_str(" role=\"menuitem\"");
        let mut menuclass = String::new();
        let mut arrow = "";
        if is_parent {
            menuclass = "menupop ".into();
            aria.push_str(" aria-expanded=\"false\"");
        }
        if let Some(c) = n.meta.get("class").filter(|c| truthy(c)) {
            menuclass.push_str(&to_php_string(c));
        }
        if !is_root_top && !is_top_secondary && is_parent {
            arrow = "<span class=\"wp-admin-bar-arrow\" aria-hidden=\"true\"></span>";
        }
        if !menuclass.is_empty() {
            menuclass = format!(" class=\"{}\"", esc_attr(ctx, menuclass.trim()));
        }
        ctx.echo(&format!("<li role='group' id='{}'{menuclass}>", esc_attr(ctx, &format!("wp-admin-bar-{}", n.id))));
        if has_link {
            ctx.echo(&format!("<a class='ab-item'{aria} href='{}'", esc_url(ctx, &to_php_string(&n.href))));
        } else {
            ctx.echo(&format!("<div class=\"ab-item ab-empty-item\"{aria}"));
        }
        for attr in ["onclick", "target", "title", "rel", "lang", "dir"] {
            let Some(v) = n.meta.get(attr).filter(|v| truthy(v)) else { continue };
            if attr == "onclick" {
                ctx.echo(&format!(" {attr}='{}'", esc_js(ctx, &to_php_string(v))));
            } else {
                ctx.echo(&format!(" {attr}='{}'", esc_attr(ctx, &to_php_string(v))));
            }
        }
        let title = if n.title == Value::Bool(false) { String::new() } else { to_php_string(&n.title) };
        ctx.echo(&format!(">{arrow}{title}"));
        ctx.echo(if has_link { "</a>" } else { "</div>" });
        if is_parent {
            ctx.echo("<div class=\"ab-sub-wrapper\">");
            let mt = n.meta.get("menu_title").filter(|v| truthy(v)).map(to_php_string).unwrap_or_default();
            for g in &n.children {
                self.render_group(ctx, g, &mt);
            }
            ctx.echo("</div>");
        }
        if let Some(h) = n.meta.get("html").filter(|v| truthy(v)) {
            ctx.echo(&to_php_string(h));
        }
        ctx.echo("</li>");
    }
}

fn truthy_arr(v: &Value) -> bool {
    match v {
        Value::Object(m) => !m.is_empty(),
        Value::Array(a) => !a.is_empty(),
        v => truthy(v),
    }
}

/// Per-request Toolbar state (`$wp_admin_bar`, `$show_admin_bar`, the `$rendered` static).
#[derive(Default)]
pub struct AdminBarState {
    pub bar: Option<WpAdminBar>,
    pub rendered: bool,
    pub show_admin_bar: Option<bool>,
}

/// Run `f` on `$wp_admin_bar` (None when the bar was not initialized).
pub fn with_admin_bar<R>(ctx: &Ctx, f: impl FnOnce(&mut WpAdminBar) -> R) -> Option<R> {
    let st = ctx.st::<AdminBarState>();
    let mut st = st.borrow_mut();
    st.bar.as_mut().map(f)
}

/// `$wp_admin_bar->add_node( $args )`.
pub fn add_node(ctx: &Ctx, args: Value) {
    let st = ctx.st::<AdminBarState>();
    let bar = st.borrow_mut().bar.take();
    if let Some(mut bar) = bar {
        bar.add_node(ctx, &args);
        st.borrow_mut().bar = Some(bar);
    }
}

/// `$wp_admin_bar->add_group( $args )`.
pub fn add_group(ctx: &Ctx, mut args: Value) {
    args["group"] = Value::Bool(true);
    add_node(ctx, args);
}

/// `$wp_admin_bar->remove_node( $id )`.
pub fn remove_node(ctx: &Ctx, id: &str) {
    with_admin_bar(ctx, |b| b.remove_node(id));
}

/// `$wp_admin_bar->get_node( $id )`.
pub fn get_node(ctx: &Ctx, id: &str) -> Option<AdminBarNode> {
    with_admin_bar(ctx, |b| b.get_node(id)).flatten()
}

/// `show_admin_bar( $show )`.
pub fn show_admin_bar(ctx: &Ctx, show: bool) {
    ctx.st::<AdminBarState>().borrow_mut().show_admin_bar = Some(show);
}

/// `_get_admin_bar_pref( $context, $user )`.
pub fn _get_admin_bar_pref(ctx: &Ctx, context: &str, user: u64) -> bool {
    let pref = rf_models::users::get_user_option(ctx, &format!("show_admin_bar_{context}"), user);
    if pref == Value::Bool(false) {
        return true;
    }
    to_php_string(&pref) == "true"
}

/// `is_admin_bar_showing()`.
pub fn is_admin_bar_showing(ctx: &Ctx) -> bool {
    {
        let env = ctx.env();
        if env.xmlrpc_request || env.doing_ajax || env.iframe_request || env.rest_request {
            return false;
        }
    }
    if wp_is_json_request(ctx) {
        return false;
    }
    if ctx.is_admin() {
        return true;
    }
    let st = ctx.st::<AdminBarState>();
    let cur = st.borrow().show_admin_bar;
    let cur = match cur {
        Some(v) => v,
        None => {
            if !ctx.is_user_logged_in() || ctx.env().pagenow == "wp-login.php" {
                false
            } else {
                _get_admin_bar_pref(ctx, "front", 0)
            }
        }
    };
    let v = apply_filters_bool(ctx, "show_admin_bar", cur, &[]);
    st.borrow_mut().show_admin_bar = Some(v);
    v
}

/// `wp_is_json_request()`.
pub fn wp_is_json_request(ctx: &Ctx) -> bool {
    let accept = ctx.req.header("accept").unwrap_or("");
    if accept.contains("application/json") || accept.contains("+json") {
        return true;
    }
    let ct = ctx.req.header("content-type").unwrap_or("");
    let ct = ct.split(';').next().unwrap_or("").trim();
    ct == "application/json" || ct.ends_with("+json")
}

/// `_wp_admin_bar_init()`.
pub fn _wp_admin_bar_init(ctx: &Ctx) -> bool {
    if !is_admin_bar_showing(ctx) {
        return false;
    }
    let class = apply_filters(ctx, "wp_admin_bar_class", json!("WP_Admin_Bar"), &[]);
    if to_php_string(&class) != "WP_Admin_Bar" {
        tracing::debug!("wp_admin_bar_class filter ignored: {}", to_php_string(&class));
    }
    let bar = WpAdminBar { user_domain: format!("{}/", home_url(ctx, "").trim_end_matches(['/', '\\'])), ..Default::default() };
    ctx.st::<AdminBarState>().borrow_mut().bar = Some(bar);
    initialize(ctx);
    add_menus(ctx);
    true
}

/// `WP_Admin_Bar::initialize()` (the hook/enqueue part).
fn initialize(ctx: &Ctx) {
    add_action(ctx, "wp_head", "wp_admin_bar_header", 10, |ctx, _| wp_admin_bar_header(ctx));
    add_action(ctx, "admin_head", "wp_admin_bar_header", 10, |ctx, _| wp_admin_bar_header(ctx));
    let mut header_callback = String::new();
    if rf_themejson::theme_env::current_theme_supports(ctx, "admin-bar") {
        let a = rf_themejson::theme_env::get_theme_support(ctx, "admin-bar");
        header_callback = a.get(0).and_then(|x| x.get("callback")).map(to_php_string).unwrap_or_default();
    }
    if header_callback.is_empty() {
        header_callback = "_admin_bar_bump_cb".into();
    }
    if header_callback == "_admin_bar_bump_cb" {
        add_action(ctx, "wp_head", "_admin_bar_bump_cb", 10, |ctx, _| _admin_bar_bump_cb(ctx));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "admin-bar");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "admin-bar");
    do_action(ctx, "admin_bar_init", &[]);
}

/// `wp_admin_bar_header()` (deprecated; only runs if a theme re-adds it after the enqueue
/// hook removed it).
pub fn wp_admin_bar_header(ctx: &Ctx) {
    ctx.echo("\t<style media=\"print\">#wpadminbar { display:none; }</style>\n\t");
}

/// `_admin_bar_bump_cb()` (deprecated).
pub fn _admin_bar_bump_cb(ctx: &Ctx) {
    ctx.echo("\t<style media=\"screen\">\n\thtml { margin-top: 32px !important; }\n\t@media screen and ( max-width: 782px ) {\n\t  html { margin-top: 46px !important; }\n\t}\n\t</style>\n\t");
}

type NodeFn = fn(&Ctx);

/// `WP_Admin_Bar::add_menus()`.
fn add_menus(ctx: &Ctx) {
    let mut list: Vec<(&str, i32, NodeFn)> = vec![
        ("wp_admin_bar_my_account_menu", 0, wp_admin_bar_my_account_menu),
        ("wp_admin_bar_my_account_item", 9991, wp_admin_bar_my_account_item),
        ("wp_admin_bar_recovery_mode_menu", 9992, wp_admin_bar_recovery_mode_menu),
        ("wp_admin_bar_search_menu", 9999, wp_admin_bar_search_menu),
        ("wp_admin_bar_sidebar_toggle", 0, wp_admin_bar_sidebar_toggle),
        ("wp_admin_bar_wp_menu", 10, wp_admin_bar_wp_menu),
        ("wp_admin_bar_my_sites_menu", 20, wp_admin_bar_my_sites_menu),
        ("wp_admin_bar_site_menu", 30, wp_admin_bar_site_menu),
        ("wp_admin_bar_edit_site_menu", 40, wp_admin_bar_edit_site_menu),
        ("wp_admin_bar_customize_menu", 40, wp_admin_bar_customize_menu),
        ("wp_admin_bar_updates_menu", 50, wp_admin_bar_updates_menu),
        ("wp_admin_bar_command_palette_menu", 55, wp_admin_bar_command_palette_menu),
    ];
    let (net, user) = {
        let e = ctx.env();
        (e.is_network_admin, e.is_user_admin)
    };
    if !net && !user {
        list.push(("wp_admin_bar_comments_menu", 60, wp_admin_bar_comments_menu));
        list.push(("wp_admin_bar_new_content_menu", 70, wp_admin_bar_new_content_menu));
    }
    list.push(("wp_admin_bar_edit_menu", 80, wp_admin_bar_edit_menu));
    list.push(("wp_admin_bar_add_secondary_groups", 200, wp_admin_bar_add_secondary_groups));
    for (id, prio, f) in list {
        add_action(ctx, "admin_bar_menu", id, prio, move |ctx, _| f(ctx));
    }
    do_action(ctx, "add_admin_bar_menus", &[]);
}

/// `wp_admin_bar_render()`.
pub fn wp_admin_bar_render(ctx: &Ctx) {
    let st = ctx.st::<AdminBarState>();
    if st.borrow().rendered {
        return;
    }
    if !is_admin_bar_showing(ctx) || st.borrow().bar.is_none() {
        return;
    }
    do_action(ctx, "admin_bar_menu", &[json!("WP_Admin_Bar")]);
    do_action(ctx, "wp_before_admin_bar_render", &[]);
    let bar = st.borrow_mut().bar.take();
    if let Some(mut bar) = bar {
        bar.render(ctx);
        st.borrow_mut().bar = Some(bar);
    }
    do_action(ctx, "wp_after_admin_bar_render", &[]);
    st.borrow_mut().rendered = true;
}

fn read_or_false(ctx: &Ctx, url: String) -> Value {
    if can(ctx, "read") { json!(url) } else { Value::Bool(false) }
}

/// `wp_admin_bar_wp_menu()`.
pub fn wp_admin_bar_wp_menu(ctx: &Ctx) {
    let about = read_or_false(ctx, self_admin_url(ctx, "about.php"));
    let contribute = read_or_false(ctx, self_admin_url(ctx, "contribute.php"));
    let mut args = json!({
        "id": "wp-logo",
        "title": format!("<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span>", __(ctx, "About WordPress")),
        "href": about,
        "meta": {"menu_title": __(ctx, "About WordPress")},
    });
    if !truthy(&about) {
        args["meta"] = json!({"tabindex": 0});
    }
    add_node(ctx, args);
    if truthy(&about) {
        add_node(ctx, json!({"parent": "wp-logo", "id": "about", "title": __(ctx, "About WordPress"), "href": about}));
    }
    if truthy(&contribute) {
        add_node(ctx, json!({"parent": "wp-logo", "id": "contribute", "title": __(ctx, "Get Involved"), "href": contribute}));
    }
    for (id, title, href) in [
        ("wporg", "WordPress.org", "https://wordpress.org/"),
        ("documentation", "Documentation", "https://wordpress.org/documentation/"),
        ("learn", "Learn WordPress", "https://learn.wordpress.org/"),
        ("support-forums", "Support", "https://wordpress.org/support/forums/"),
        ("feedback", "Feedback", "https://wordpress.org/support/forum/requests-and-feedback"),
    ] {
        add_node(ctx, json!({"parent": "wp-logo-external", "id": id, "title": __(ctx, title), "href": __(ctx, href)}));
    }
}

/// `wp_admin_bar_sidebar_toggle()`.
pub fn wp_admin_bar_sidebar_toggle(ctx: &Ctx) {
    if ctx.is_admin() {
        add_node(
            ctx,
            json!({"id": "menu-toggle", "title": format!("<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span>", __(ctx, "Menu")), "href": "#"}),
        );
    }
}

/// `wp_admin_bar_my_account_item()`.
pub fn wp_admin_bar_my_account_item(ctx: &Ctx) {
    let uid = current_user_id(ctx);
    if uid == 0 {
        return;
    }
    let profile = read_or_false(ctx, get_edit_profile_url(ctx, uid, "admin"));
    let user = rf_models::users::wp_get_current_user(ctx);
    let howdy = sprintf(&__(ctx, "Howdy, %s"), &[&format!("<span class=\"display-name\">{}</span>", esc_html(ctx, &user.display_name))]);
    let avatar = get_avatar_user(ctx, uid, 28);
    add_node(
        ctx,
        json!({
            "id": "my-account", "parent": "top-secondary", "title": format!("{howdy}{avatar}"), "href": profile,
            "meta": {
                "class": if avatar.is_empty() { "" } else { "with-avatar" },
                "menu_title": wp_strip_all_tags(&howdy),
                "tabindex": if truthy(&profile) { json!("") } else { json!(0) },
            }
        }),
    );
}

/// `wp_admin_bar_my_account_menu()`.
pub fn wp_admin_bar_my_account_menu(ctx: &Ctx) {
    let uid = current_user_id(ctx);
    if uid == 0 {
        return;
    }
    let user = rf_models::users::wp_get_current_user(ctx);
    let profile = read_or_false(ctx, get_edit_profile_url(ctx, uid, "admin"));
    add_group(ctx, json!({"parent": "my-account", "id": "user-actions"}));
    let mut info = get_avatar_user(ctx, uid, 64);
    info.push_str(&format!("<span class='display-name'>{}</span>", esc_html(ctx, &user.display_name)));
    if user.display_name != user.user_login {
        info.push_str(&format!("<span class='username'>{}</span>", esc_html(ctx, &user.user_login)));
    }
    if truthy(&profile) {
        info.push_str(&format!("<span class='display-name edit-profile'>{}</span>", __(ctx, "Edit Profile")));
    }
    add_node(ctx, json!({"parent": "user-actions", "id": "user-info", "title": info, "href": profile}));
    add_node(ctx, json!({"parent": "user-actions", "id": "logout", "title": __(ctx, "Log Out"), "href": rf_auth::nonces::wp_logout_url(ctx, "")}));
}

/// `wp_admin_bar_site_menu()`.
pub fn wp_admin_bar_site_menu(ctx: &Ctx) {
    if !ctx.is_user_logged_in() {
        return;
    }
    // is_user_member_of_blog(): single site — any user with a role/caps on the site.
    let user = rf_models::users::wp_get_current_user(ctx);
    if user.caps.is_empty() && !can(ctx, "manage_network") {
        return;
    }
    let mut blogname = get_bloginfo(ctx, "name");
    if blogname.is_empty() {
        let re = regex::Regex::new(r"^(https?://)?(www\.)?").expect("regex");
        blogname = re.replace(&home_url(ctx, ""), "").into_owned();
    }
    let title = rf_formatting::text::wp_html_excerpt(&blogname, 40, Some("&hellip;"));
    let mut title_out = title.clone();
    let mut meta = json!({"menu_title": title});
    let (net, uadm) = {
        let e = ctx.env();
        (e.is_network_admin, e.is_user_admin)
    };
    if !net && !uadm {
        let show = apply_filters(ctx, "wp_admin_bar_show_site_icons", Value::Bool(true), &[]);
        if show == Value::Bool(true) && has_site_icon(ctx) {
            let u1 = get_site_icon_url(ctx, 32);
            let u2 = get_site_icon_url(ctx, 64);
            let srcset = if !u2.is_empty() && u1 != u2 { format!(" srcset=\"{} 2x\"", esc_url(ctx, &u2)) } else { String::new() };
            title_out = format!("<img class=\"site-icon\" src=\"{}\"{srcset} alt=\"\" width=\"20\" height=\"20\" />{title_out}", esc_url(ctx, &u1));
            meta["class"] = json!("has-site-icon");
        }
    }
    let href = if ctx.is_admin() || !can(ctx, "read") { home_url(ctx, "/") } else { admin_url(ctx, "") };
    add_node(ctx, json!({"id": "site-name", "title": title_out, "href": href, "meta": meta}));
    if ctx.is_admin() {
        add_node(ctx, json!({"parent": "site-name", "id": "view-site", "title": __(ctx, "Visit Site"), "href": home_url(ctx, "/")}));
    } else if can(ctx, "read") {
        add_node(ctx, json!({"parent": "site-name", "id": "dashboard", "title": __(ctx, "Dashboard"), "href": admin_url(ctx, "")}));
        wp_admin_bar_appearance_menu(ctx);
        if can(ctx, "activate_plugins") {
            add_node(ctx, json!({"parent": "site-name", "id": "plugins", "title": __(ctx, "Plugins"), "href": admin_url(ctx, "plugins.php")}));
        }
    }
}

/// `has_site_icon()`.
pub fn has_site_icon(ctx: &Ctx) -> bool {
    !get_site_icon_url(ctx, 512).is_empty()
}

/// `get_site_icon_url( $size )` (rf-models' shared implementation: the attachment at the
/// requested size, https on SSL requests, `get_site_icon_url` filter).
pub fn get_site_icon_url(ctx: &Ctx, size: i64) -> String {
    rf_models::attachments::get_site_icon_url(ctx, size, "")
}

/// `wp_admin_bar_edit_site_menu()`.
pub fn wp_admin_bar_edit_site_menu(ctx: &Ctx) {
    if !rf_themejson::theme_env::wp_is_block_theme(ctx) {
        return;
    }
    if !can(ctx, "edit_theme_options") || ctx.is_admin() {
        return;
    }
    let tid = crate::slots::slots(ctx).current_template_id.map(|f| f(ctx)).unwrap_or_default();
    let tid_opt = if tid.is_empty() { None } else { Some(tid.as_str()) };
    let href = rf_core::util::add_query_arg(&[("postType", Some("wp_template")), ("postId", tid_opt), ("canvas", Some("edit"))], &admin_url(ctx, "site-editor.php"));
    add_node(ctx, json!({"id": "site-editor", "title": __(ctx, "Edit Site"), "href": href}));
}

/// `wp_customize_url()` (slot or `admin_url('customize.php')`).
pub fn wp_customize_url(ctx: &Ctx) -> String {
    if let Some(f) = crate::slots::slots(ctx).customize_url {
        return f(ctx);
    }
    admin_url(ctx, "customize.php")
}

/// `wp_admin_bar_customize_menu()`.
pub fn wp_admin_bar_customize_menu(ctx: &Ctx) {
    let has_cr = match crate::slots::slots(ctx).has_customize_register {
        Some(f) => f(ctx),
        None => rf_core::hooks::has_filter(ctx, "customize_register"),
    };
    if rf_themejson::theme_env::wp_is_block_theme(ctx) && !has_cr {
        return;
    }
    if !can(ctx, "customize") || ctx.is_admin() {
        return;
    }
    let scheme = if rf_core::links::is_ssl(ctx) { "https://" } else { "http://" };
    let current = format!("{scheme}{}{}", ctx.req.header("host").unwrap_or(""), ctx.request_uri());
    let href = rf_core::util::add_query_arg(&[("url", Some(&rf_core::util::urlencode(&current)))], &wp_customize_url(ctx));
    add_node(ctx, json!({"id": "customize", "title": __(ctx, "Customize"), "href": href, "meta": {"class": "hide-if-no-customize"}}));
    add_action(ctx, "wp_before_admin_bar_render", "wp_customize_support_script", 10, |ctx, _| {
        crate::header::wp_customize_support_script(ctx)
    });
}

/// `wp_admin_bar_my_sites_menu()` (multisite only: no-op on single site).
pub fn wp_admin_bar_my_sites_menu(ctx: &Ctx) {
    let _ = ctx;
}

/// `wp_admin_bar_shortlink_menu()` (not hooked by core; slot-backed).
pub fn wp_admin_bar_shortlink_menu(ctx: &Ctx) {
    let short = crate::slots::slots(ctx).shortlink.map(|f| f(ctx)).unwrap_or_default();
    if short.is_empty() {
        return;
    }
    let html = format!(
        "<input class=\"shortlink-input\" type=\"text\" readonly=\"readonly\" value=\"{}\" aria-label=\"{}\" />",
        esc_attr(ctx, &short),
        __(ctx, "Shortlink")
    );
    add_node(ctx, json!({"id": "get-shortlink", "title": __(ctx, "Shortlink"), "href": short, "meta": {"html": html}}));
}

/// Per-request globals `wp_admin_bar_edit_menu()` reads: `$tag`, `$user_id`, `$post_id`
/// and the current post (`get_post()`), set by the screens.
#[derive(Default, Clone)]
pub struct EditMenuGlobals {
    pub post_id: u64,
    pub current_post: u64,
    pub tag: Option<(u64, String)>,
    pub user_id: Option<u64>,
}

/// `wp_admin_bar_edit_menu()`.
pub fn wp_admin_bar_edit_menu(ctx: &Ctx) {
    let g = ctx.st::<EditMenuGlobals>().borrow().clone();
    if ctx.is_admin() {
        let Some(screen) = crate::screen::get_current_screen(ctx) else { return };
        let (base, action, sp_type) = {
            let s = screen.borrow();
            (s.base.clone(), s.action.clone(), s.post_type.clone())
        };
        let mut post = if g.current_post != 0 { rf_models::posts::get_post(ctx, g.current_post).ok().flatten() } else { None };
        let mut pto = None;
        if base == "post" {
            pto = post.as_ref().and_then(|p| rf_models::post_types::get_post_type_object(ctx, &p.post_type).cloned());
        } else if base == "edit" {
            pto = rf_models::post_types::get_post_type_object(ctx, &sp_type).cloned();
        } else if base == "edit-comments" && g.post_id != 0 {
            post = rf_models::posts::get_post(ctx, g.post_id).ok().flatten();
            if let Some(p) = &post {
                pto = rf_models::post_types::get_post_type_object(ctx, &p.post_type).cloned();
            }
        }
        if (base == "post" || base == "edit-comments")
            && action != "add"
            && let (Some(pt), Some(p)) = (&pto, &post)
            && can_id(ctx, "read_post", p.id)
            && pt.public
            && pt.show_in_admin_bar
        {
            if p.post_status == "draft" {
                let link = match crate::slots::slots(ctx).preview_post_link {
                    Some(f) => f(ctx, p.id),
                    None => rf_core::util::add_query_arg(&[("preview", Some("true"))], &get_permalink(ctx, p.id)),
                };
                add_node(
                    ctx,
                    json!({"id": "preview", "title": pt.labels.get("view_item").cloned().unwrap_or_default(), "href": esc_url(ctx, &link), "meta": {"target": format!("wp-preview-{}", p.id)}}),
                );
            } else {
                add_node(ctx, json!({"id": "view", "title": pt.labels.get("view_item").cloned().unwrap_or_default(), "href": get_permalink(ctx, p.id)}));
            }
        } else if base == "edit"
            && let Some(pt) = &pto
            && pt.public
            && pt.show_in_admin_bar
            && !get_post_type_archive_link(ctx, &pt.name).is_empty()
            && !(pt.name == "post" && opt(ctx, "show_on_front") == "posts")
        {
            add_node(ctx, json!({"id": "archive", "title": pt.labels.get("view_items").cloned().unwrap_or_default(), "href": get_post_type_archive_link(ctx, &sp_type)}));
        } else if base == "term"
            && let Some((tid, tax)) = &g.tag
        {
            if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, tax)
                && rf_models::terms::is_term_publicly_viewable(ctx, *tid).unwrap_or(false)
            {
                add_node(ctx, json!({"id": "view", "title": t.labels.get("view_item").cloned().unwrap_or_default(), "href": get_term_link(ctx, *tid, tax)}));
            }
        } else if base == "user-edit"
            && let Some(uid) = g.user_id
            && let Ok(Some(u)) = rf_models::users::get_userdata(ctx, uid)
        {
            let view = get_author_posts_url(ctx, u.id);
            if !view.is_empty() {
                add_node(ctx, json!({"id": "view", "title": __(ctx, "View User"), "href": view}));
            }
        }
    } else {
        let Some(f) = crate::slots::slots(ctx).queried_object else { return };
        let obj = f(ctx);
        let kind = obj.get("kind").map(to_php_string).unwrap_or_default();
        let id = obj.get("id").map(rf_core::php::value_intval).unwrap_or(0) as u64;
        match kind.as_str() {
            "post" => {
                let Ok(Some(p)) = rf_models::posts::get_post(ctx, id) else { return };
                let pt = rf_models::post_types::get_post_type_object(ctx, &p.post_type).cloned();
                if let (Some(pt), Some(link)) = (pt, get_edit_post_link(ctx, p.id, "display"))
                    && !link.is_empty()
                    && can_id(ctx, "edit_post", p.id)
                    && pt.show_in_admin_bar
                {
                    add_node(ctx, json!({"id": "edit", "title": pt.labels.get("edit_item").cloned().unwrap_or_default(), "href": link}));
                }
            }
            "term" => {
                let tax = obj.get("taxonomy").map(to_php_string).unwrap_or_default();
                if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &tax)
                    && let Some(link) = get_edit_term_link(ctx, id, &tax, "")
                    && !link.is_empty()
                    && can_id(ctx, "edit_term", id)
                {
                    add_node(ctx, json!({"id": "edit", "title": t.labels.get("edit_item").cloned().unwrap_or_default(), "href": link}));
                }
            }
            "user"
                if can_id(ctx, "edit_user", id) => {
                    let link = get_edit_user_link(ctx, id);
                    if !link.is_empty() {
                        add_node(ctx, json!({"id": "edit", "title": __(ctx, "Edit User"), "href": link}));
                    }
                }
            _ => {}
        }
    }
}

/// `wp_admin_bar_command_palette_menu()`.
pub fn wp_admin_bar_command_palette_menu(ctx: &Ctx) {
    if !ctx.is_admin() || !rf_assets::scripts::wp_script_is(ctx, "wp-core-commands", "enqueued") {
        return;
    }
    let apple = _x(ctx, "⌘K", "keyboard shortcut to open the command palette");
    let def = _x(ctx, "Ctrl+K", "keyboard shortcut to open the command palette");
    let pattern = "Macintosh|Mac OS X|Mac_PowerPC";
    let ua = ctx.req.header("user-agent").unwrap_or("");
    let is_apple = regex::Regex::new(&format!("(?i){pattern}")).expect("regex").is_match(ua);
    let label = if is_apple { &apple } else { &def };
    let title = format!(
        "<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"ab-label\"><kbd>{label}</kbd><span class=\"screen-reader-text\"> {}</span></span>",
        __(ctx, "Open command palette")
    );
    let function = "\t( applePattern, appleOSLabel ) => {\n\t\tif ( ! ( new RegExp( applePattern, 'i' ) ).test( navigator.userAgent ) ) {\n\t\t\treturn;\n\t\t}\n\t\tconst kbd = document.querySelector( '#wp-admin-bar-command-palette .ab-label kbd' );\n\t\tif ( kbd ) {\n\t\t\tkbd.textContent = appleOSLabel;\n\t\t}\n\t}";
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    let mut script = format!(
        "( {function} )( {}, {} );",
        rf_core::util::php_json_encode(&json!(pattern), flags),
        rf_core::util::php_json_encode(&json!(apple), flags)
    );
    script.push_str("\n//# sourceURL=wp_admin_bar_command_palette_menu");
    let html = rf_assets::tags::wp_get_inline_script_tag(ctx, &script, Map::new());
    add_node(
        ctx,
        json!({"id": "command-palette", "title": title, "href": "#", "meta": {"class": "hide-if-no-js", "onclick": "wp.data.dispatch( \"core/commands\" ).open(); return false;", "html": html}}),
    );
}

/// `wp_admin_bar_new_content_menu()`.
pub fn wp_admin_bar_new_content_menu(ctx: &Ctx) {
    let mut actions: IndexMap<String, (String, String)> = IndexMap::new();
    let names = rf_models::post_types::get_post_types(ctx, &json!({"show_in_admin_bar": true}), "and");
    let cpts: IndexMap<String, rf_models::types::PostType> =
        names.iter().filter_map(|n| rf_models::post_types::get_post_type_object(ctx, n).map(|p| (n.clone(), p.clone()))).collect();
    let nab = |p: &rf_models::types::PostType| p.labels.get("name_admin_bar").cloned().unwrap_or_default();
    let create = |p: &rf_models::types::PostType| p.cap.get("create_posts").cloned().unwrap_or_default();
    if let Some(p) = cpts.get("post")
        && can(ctx, &create(p))
    {
        actions.insert("post-new.php".into(), (nab(p), "new-post".into()));
    }
    if let Some(p) = cpts.get("attachment")
        && can(ctx, "upload_files")
    {
        actions.insert("media-new.php".into(), (nab(p), "new-media".into()));
    }
    if can(ctx, "manage_links") {
        actions.insert("link-add.php".into(), (_x(ctx, "Link", "add new from admin bar"), "new-link".into()));
    }
    if let Some(p) = cpts.get("page")
        && can(ctx, &create(p))
    {
        actions.insert("post-new.php?post_type=page".into(), (nab(p), "new-page".into()));
    }
    for (name, p) in &cpts {
        if name == "post" || name == "page" || name == "attachment" {
            continue;
        }
        if !can(ctx, &create(p)) {
            continue;
        }
        actions.insert(format!("post-new.php?post_type={name}"), (nab(p), format!("new-{name}")));
    }
    if let Some(a) = actions.get_mut("post-new.php?post_type=content") {
        a.1 = "add-new-content".into();
    }
    if can(ctx, "create_users") {
        actions.insert("user-new.php".into(), (_x(ctx, "User", "add new from admin bar"), "new-user".into()));
    }
    if actions.is_empty() {
        return;
    }
    let label = _x(ctx, "New", "admin bar menu group label");
    let title = format!("<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"ab-label\">{label}</span>");
    let first = actions.keys().next().cloned().unwrap_or_default();
    add_node(ctx, json!({"id": "new-content", "title": title, "href": admin_url(ctx, &first), "meta": {"menu_title": label}}));
    for (link, (title, id)) in &actions {
        add_node(ctx, json!({"parent": "new-content", "id": id, "title": title, "href": admin_url(ctx, link)}));
    }
}

/// `wp_admin_bar_comments_menu()`.
pub fn wp_admin_bar_comments_menu(ctx: &Ctx) {
    if !can(ctx, "edit_posts") {
        return;
    }
    let counts = rf_models::comments::wp_count_comments(ctx, 0).unwrap_or(Value::Null);
    let n = counts.get("moderated").map(rf_core::php::value_intval).unwrap_or(0);
    let text = sprintf(&_n(ctx, "%s Comment in moderation", "%s Comments in moderation", n), &[&number_format_i18n(ctx, n)]);
    let icon = "<span class=\"ab-icon\" aria-hidden=\"true\"></span>";
    let title = format!(
        "<span class=\"ab-label awaiting-mod pending-count count-{n}\" aria-hidden=\"true\">{}</span><span class=\"screen-reader-text comments-in-moderation-text\">{text}</span>",
        number_format_i18n(ctx, n)
    );
    add_node(ctx, json!({"id": "comments", "title": format!("{icon}{title}"), "href": admin_url(ctx, "edit-comments.php")}));
}

/// `wp_admin_bar_appearance_menu()`.
pub fn wp_admin_bar_appearance_menu(ctx: &Ctx) {
    add_group(ctx, json!({"parent": "site-name", "id": "appearance"}));
    if can(ctx, "switch_themes") {
        add_node(ctx, json!({"parent": "appearance", "id": "themes", "title": __(ctx, "Themes"), "href": admin_url(ctx, "themes.php")}));
    }
    if !can(ctx, "edit_theme_options") {
        return;
    }
    let sup = |f: &str| rf_themejson::theme_env::current_theme_supports(ctx, f);
    if sup("widgets") {
        add_node(ctx, json!({"parent": "appearance", "id": "widgets", "title": __(ctx, "Widgets"), "href": admin_url(ctx, "widgets.php")}));
    }
    if sup("menus") || sup("widgets") {
        add_node(ctx, json!({"parent": "appearance", "id": "menus", "title": __(ctx, "Menus"), "href": admin_url(ctx, "nav-menus.php")}));
    }
    if sup("custom-background") {
        add_node(
            ctx,
            json!({"parent": "appearance", "id": "background", "title": _x(ctx, "Background", "custom background"), "href": admin_url(ctx, "themes.php?page=custom-background"), "meta": {"class": "hide-if-customize"}}),
        );
    }
    if sup("custom-header") {
        add_node(
            ctx,
            json!({"parent": "appearance", "id": "header", "title": _x(ctx, "Header", "custom image header"), "href": admin_url(ctx, "themes.php?page=custom-header"), "meta": {"class": "hide-if-customize"}}),
        );
    }
}

/// `wp_admin_bar_updates_menu()`.
pub fn wp_admin_bar_updates_menu(ctx: &Ctx) {
    let data = crate::menu::wp_get_update_data(ctx);
    let total = data["counts"]["total"].as_i64().unwrap_or(0);
    if total == 0 {
        return;
    }
    let text = sprintf(&_n(ctx, "%s update available", "%s updates available", total), &[&number_format_i18n(ctx, total)]);
    let title = format!(
        "<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"ab-label\" aria-hidden=\"true\">{}</span><span class=\"screen-reader-text updates-available-text\">{text}</span>",
        number_format_i18n(ctx, total)
    );
    add_node(ctx, json!({"id": "updates", "title": title, "href": admin_url(ctx, "update-core.php")}));
}

/// `wp_admin_bar_search_menu()`.
pub fn wp_admin_bar_search_menu(ctx: &Ctx) {
    if ctx.is_admin() {
        return;
    }
    let form = format!(
        "<form action=\"{}\" method=\"get\" id=\"adminbarsearch\"><input class=\"adminbar-input\" name=\"s\" id=\"adminbar-search\" type=\"text\" value=\"\" maxlength=\"150\" /><label for=\"adminbar-search\" class=\"screen-reader-text\">{}</label><input type=\"submit\" class=\"adminbar-button\" value=\"{}\" /></form>",
        esc_url(ctx, &home_url(ctx, "/")),
        __(ctx, "Search"),
        __(ctx, "Search")
    );
    add_node(ctx, json!({"parent": "top-secondary", "id": "search", "title": form, "meta": {"class": "admin-bar-search", "tabindex": -1}}));
}

/// `wp_admin_bar_recovery_mode_menu()` (recovery mode needs PHP fatal-error handling: never
/// active in RustFolio).
pub fn wp_admin_bar_recovery_mode_menu(_ctx: &Ctx) {}

/// `wp_admin_bar_add_secondary_groups()`.
pub fn wp_admin_bar_add_secondary_groups(ctx: &Ctx) {
    add_group(ctx, json!({"id": "top-secondary", "meta": {"class": "ab-top-secondary"}}));
    add_group(ctx, json!({"parent": "wp-logo", "id": "wp-logo-external", "meta": {"class": "ab-sub-secondary"}}));
}

/// `wp_enqueue_admin_bar_header_styles()`.
pub fn wp_enqueue_admin_bar_header_styles(ctx: &Ctx) {
    let action = if ctx.is_admin() { "admin_head" } else { "wp_head" };
    if has_filter_id(ctx, action, "wp_admin_bar_header").is_none() {
        return;
    }
    remove_filter(ctx, action, "wp_admin_bar_header", None);
    rf_assets::styles::wp_add_inline_style(ctx, "admin-bar", "@media print { #wpadminbar { display:none; } }");
}

/// `wp_enqueue_admin_bar_bump_styles()`.
pub fn wp_enqueue_admin_bar_bump_styles(ctx: &Ctx) {
    let mut cb = String::new();
    if rf_themejson::theme_env::current_theme_supports(ctx, "admin-bar") {
        let a = rf_themejson::theme_env::get_theme_support(ctx, "admin-bar");
        cb = a.get(0).and_then(|x| x.get("callback")).map(to_php_string).unwrap_or_default();
    }
    if cb.is_empty() {
        cb = "_admin_bar_bump_cb".into();
    }
    if cb != "_admin_bar_bump_cb" {
        return;
    }
    if has_filter_id(ctx, "wp_head", &cb).is_none() {
        return;
    }
    remove_filter(ctx, "wp_head", &cb, None);
    let css = "\n\t\t@media screen { html { margin-top: 32px !important; } }\n\t\t@media screen and ( max-width: 782px ) { html { margin-top: 46px !important; } }\n\t";
    rf_assets::styles::wp_add_inline_style(ctx, "admin-bar", css);
}

/// Install the `default-filters.php` Toolbar hooks.
pub fn register_hooks(h: &mut Hooks) {
    h.add_action("template_redirect", "_wp_admin_bar_init", 0, |ctx, _| {
        _wp_admin_bar_init(ctx);
    });
    h.add_action("admin_init", "_wp_admin_bar_init", 10, |ctx, _| {
        _wp_admin_bar_init(ctx);
    });
    h.add_action("wp_enqueue_scripts", "wp_enqueue_admin_bar_bump_styles", 10, |ctx, _| wp_enqueue_admin_bar_bump_styles(ctx));
    h.add_action("wp_enqueue_scripts", "wp_enqueue_admin_bar_header_styles", 10, |ctx, _| wp_enqueue_admin_bar_header_styles(ctx));
    h.add_action("admin_enqueue_scripts", "wp_enqueue_admin_bar_header_styles", 10, |ctx, _| wp_enqueue_admin_bar_header_styles(ctx));
    h.add_action("before_signup_header", "_wp_admin_bar_init", 10, |ctx, _| {
        _wp_admin_bar_init(ctx);
    });
    h.add_action("activate_header", "_wp_admin_bar_init", 10, |ctx, _| {
        _wp_admin_bar_init(ctx);
    });
    h.add_action("wp_body_open", "wp_admin_bar_render", 0, |ctx, _| wp_admin_bar_render(ctx));
    h.add_action("wp_footer", "wp_admin_bar_render", 1000, |ctx, _| wp_admin_bar_render(ctx));
    h.add_action("in_admin_header", "wp_admin_bar_render", 0, |ctx, _| wp_admin_bar_render(ctx));
}
