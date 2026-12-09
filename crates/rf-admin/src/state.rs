//! Per-request admin globals: `$menu`, `$submenu`, `$admin_page_hooks`,
//! `$_registered_pages`, `$_parent_pages`, `$_wp_real_parent_file`, `$_wp_menu_nopriv`,
//! `$_wp_submenu_nopriv`, `$parent_file`, `$submenu_file`, `$plugin_page`, `$title`,
//! `$page_hook`, `$self` … (WordPress keeps them in PHP globals).

use indexmap::{IndexMap, IndexSet};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use std::cell::RefCell;
use std::rc::Rc;

/// One `$menu` / `$submenu` entry: `[0] title, [1] capability, [2] slug, [3] page title,
/// [4] classes, [5] hookname/id, [6] icon` (submenus use 0–4). Entries may be shorter, as
/// in PHP (`isset( $item[3] )`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem(pub Vec<String>);

impl MenuItem {
    /// Build from string parts.
    pub fn new<S: AsRef<str>>(parts: &[S]) -> MenuItem {
        MenuItem(parts.iter().map(|s| s.as_ref().to_string()).collect())
    }
    /// `$item[ $i ]` (empty when unset).
    pub fn get(&self, i: usize) -> &str {
        self.0.get(i).map(String::as_str).unwrap_or("")
    }
    /// `isset( $item[ $i ] )`.
    pub fn isset(&self, i: usize) -> bool {
        i < self.0.len()
    }
    /// `$item[ $i ] = $v` (pads with empty strings).
    pub fn set(&mut self, i: usize, v: impl Into<String>) {
        while self.0.len() <= i {
            self.0.push(String::new());
        }
        self.0[i] = v.into();
    }
    /// `array_slice( $item, 0, $n )`.
    pub fn slice(&self, n: usize) -> MenuItem {
        MenuItem(self.0.iter().take(n).cloned().collect())
    }
    pub fn to_value(&self) -> Value {
        Value::Array(self.0.iter().map(|s| Value::String(s.clone())).collect())
    }
    pub fn from_value(v: &Value) -> MenuItem {
        match v {
            Value::Array(a) => MenuItem(a.iter().map(to_php_string).collect()),
            Value::Object(m) => MenuItem(m.values().map(to_php_string).collect()),
            _ => MenuItem::default(),
        }
    }
}

/// Normalize a PHP array key: canonical decimal integers become int keys.
pub fn php_key(k: &str) -> String {
    k.to_string()
}

fn int_key(k: &str) -> Option<i64> {
    let b = k.as_bytes();
    if b.is_empty() {
        return None;
    }
    let digits = if b[0] == b'-' { &b[1..] } else { b };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if digits.len() > 1 && digits[0] == b'0' {
        return None;
    }
    if b[0] == b'-' && digits == b"0" {
        return None;
    }
    k.parse().ok()
}

/// An ordered PHP array of menu items with int or string keys (`$menu`).
#[derive(Clone, Debug, Default)]
pub struct Menu {
    pub items: Vec<(String, MenuItem)>,
    next_index: i64,
}

impl Menu {
    /// `$menu[ $key ] = $item`.
    pub fn set(&mut self, key: &str, item: MenuItem) {
        if let Some(i) = int_key(key)
            && i >= self.next_index
        {
            self.next_index = i + 1;
        }
        if let Some(e) = self.items.iter_mut().find(|(k, _)| k == key) {
            e.1 = item;
        } else {
            self.items.push((key.to_string(), item));
        }
    }
    /// `$menu[ $i ] = $item`.
    pub fn set_int(&mut self, key: i64, item: MenuItem) {
        self.set(&key.to_string(), item);
    }
    /// `$menu[] = $item`; returns the key.
    pub fn push(&mut self, item: MenuItem) -> String {
        let k = self.next_index.to_string();
        self.set(&k, item);
        k
    }
    /// `isset( $menu[ $key ] )`.
    pub fn contains_key(&self, key: &str) -> bool {
        self.items.iter().any(|(k, _)| k == key)
    }
    pub fn get(&self, key: &str) -> Option<&MenuItem> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut MenuItem> {
        self.items.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    /// `unset( $menu[ $key ] )`.
    pub fn remove(&mut self, key: &str) -> Option<MenuItem> {
        let pos = self.items.iter().position(|(k, _)| k == key)?;
        Some(self.items.remove(pos).1)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &(String, MenuItem)> {
        self.items.iter()
    }
    pub fn values(&self) -> impl Iterator<Item = &MenuItem> {
        self.items.iter().map(|(_, v)| v)
    }
    /// PHP array value (key → item).
    pub fn to_value(&self) -> Value {
        let mut m = rf_core::Map::new();
        for (k, v) in &self.items {
            m.insert(k.clone(), v.to_value());
        }
        Value::Object(m)
    }
    /// Rebuild from a filtered PHP array.
    pub fn from_value(v: &Value) -> Menu {
        let mut menu = Menu::default();
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    menu.set(k, MenuItem::from_value(v));
                }
            }
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    menu.set_int(i as i64, MenuItem::from_value(v));
                }
            }
            _ => {}
        }
        menu
    }
    /// Re-index (`array_values()` / `usort()` result).
    pub fn reindex(items: Vec<MenuItem>) -> Menu {
        let mut m = Menu::default();
        for it in items {
            m.push(it);
        }
        m
    }
}

/// `$submenu[ $parent ]`: an int-keyed PHP array (kept sorted by key after `ksort()`).
#[derive(Clone, Debug, Default)]
pub struct SubList {
    pub items: Vec<(i64, MenuItem)>,
    next_index: i64,
}

impl SubList {
    /// `$submenu[ $parent ][ $i ] = $item`.
    pub fn set(&mut self, i: i64, item: MenuItem) {
        if i >= self.next_index {
            self.next_index = i + 1;
        }
        if let Some(e) = self.items.iter_mut().find(|(k, _)| *k == i) {
            e.1 = item;
        } else {
            self.items.push((i, item));
        }
    }
    /// `$submenu[ $parent ][] = $item`.
    pub fn push(&mut self, item: MenuItem) -> i64 {
        let k = self.next_index;
        self.set(k, item);
        k
    }
    /// `ksort()`.
    pub fn ksort(&mut self) {
        self.items.sort_by_key(|(k, _)| *k);
    }
    pub fn remove(&mut self, i: i64) -> Option<MenuItem> {
        let pos = self.items.iter().position(|(k, _)| *k == i)?;
        Some(self.items.remove(pos).1)
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn values(&self) -> impl Iterator<Item = &MenuItem> {
        self.items.iter().map(|(_, v)| v)
    }
    /// Replace the contents with a re-indexed list (`array_unshift` / `array_merge`).
    pub fn replace_reindexed(&mut self, items: Vec<MenuItem>) {
        self.items.clear();
        self.next_index = 0;
        for it in items {
            self.push(it);
        }
    }
    pub fn to_value(&self) -> Value {
        let mut m = rf_core::Map::new();
        for (k, v) in &self.items {
            m.insert(k.to_string(), v.to_value());
        }
        Value::Object(m)
    }
}

/// The admin globals of one request. Access with [`admin_state`].
#[derive(Default)]
pub struct AdminState {
    /// `$menu`.
    pub menu: Menu,
    /// `$submenu`.
    pub submenu: IndexMap<String, SubList>,
    /// `$admin_page_hooks`.
    pub admin_page_hooks: IndexMap<String, String>,
    /// `$_registered_pages`.
    pub registered_pages: IndexSet<String>,
    /// `$_parent_pages` (`None` = `false`, top level).
    pub parent_pages: IndexMap<String, Option<String>>,
    /// `$_wp_real_parent_file`.
    pub real_parent_file: IndexMap<String, String>,
    /// `$_wp_menu_nopriv`.
    pub menu_nopriv: IndexSet<String>,
    /// `$_wp_submenu_nopriv`.
    pub submenu_nopriv: IndexMap<String, IndexSet<String>>,
    /// `$compat`.
    pub compat: IndexMap<String, String>,
    /// `$parent_file`.
    pub parent_file: Option<String>,
    /// `$submenu_file`.
    pub submenu_file: Option<String>,
    /// `$plugin_page` (set from `$_GET['page']`).
    pub plugin_page: Option<String>,
    /// `$title`.
    pub title: Option<String>,
    /// `$page_hook`.
    pub page_hook: Option<String>,
    /// `$self` (computed by menu-header.php).
    pub self_: String,
    /// `$_wp_last_object_menu`.
    pub wp_last_object_menu: i64,
    /// `$_wp_last_utility_menu`.
    pub wp_last_utility_menu: i64,
    /// Whether `wp-admin/menu.php` has run for this request.
    pub menu_built: bool,
    /// Whether admin-header.php has been output.
    pub header_done: bool,
    /// `$wp_importers`.
    pub importers: IndexMap<String, Importer>,
    /// The `$action` value used by some screens.
    pub action: String,
    /// `$_SERVER['REQUEST_URI']` after a screen rewrote it (e.g. edit-tags.php strips
    /// `message`/`error` once the notice is shown); `None` = the real request URI.
    pub request_uri: Option<String>,
}

/// An entry of `$wp_importers` (`register_importer()`).
#[derive(Clone)]
pub struct Importer {
    pub name: String,
    pub description: String,
    pub callback: crate::ActionCallback,
}

/// The per-request [`AdminState`].
pub fn admin_state(ctx: &Ctx) -> Rc<RefCell<AdminState>> {
    ctx.st::<AdminState>()
}

/// Run `f` with mutable access to the admin state.
pub fn with_state<R>(ctx: &Ctx, f: impl FnOnce(&mut AdminState) -> R) -> R {
    let st = admin_state(ctx);
    let mut s = st.borrow_mut();
    f(&mut s)
}

/// Read a value from the admin state.
pub fn read_state<R>(ctx: &Ctx, f: impl FnOnce(&AdminState) -> R) -> R {
    let st = admin_state(ctx);
    let s = st.borrow();
    f(&s)
}

/// `$pagenow`.
pub fn pagenow(ctx: &Ctx) -> String {
    ctx.env().pagenow.clone()
}
/// `$typenow`.
pub fn typenow(ctx: &Ctx) -> String {
    ctx.env().typenow.clone()
}
/// `$taxnow`.
pub fn taxnow(ctx: &Ctx) -> String {
    ctx.env().taxnow.clone()
}
/// `$hook_suffix`.
pub fn hook_suffix(ctx: &Ctx) -> String {
    ctx.env().hook_suffix.clone()
}
/// `$plugin_page`.
pub fn plugin_page(ctx: &Ctx) -> Option<String> {
    read_state(ctx, |s| s.plugin_page.clone())
}
/// `$parent_file = $v`.
pub fn set_parent_file(ctx: &Ctx, v: &str) {
    with_state(ctx, |s| s.parent_file = Some(v.to_string()));
}
/// `$submenu_file = $v`.
pub fn set_submenu_file(ctx: &Ctx, v: &str) {
    with_state(ctx, |s| s.submenu_file = Some(v.to_string()));
}
/// `$title = $v`.
pub fn set_title(ctx: &Ctx, v: &str) {
    with_state(ctx, |s| s.title = Some(v.to_string()));
}

/// `$_SERVER['REQUEST_URI']` as seen by admin code (honours [`set_request_uri`]).
pub fn request_uri(ctx: &Ctx) -> String {
    read_state(ctx, |s| s.request_uri.clone()).unwrap_or_else(|| ctx.request_uri())
}
/// `$_SERVER['REQUEST_URI'] = $v`.
pub fn set_request_uri(ctx: &Ctx, v: &str) {
    // Shared `$_SERVER['REQUEST_URI']` (seen by every crate through `Ctx::request_uri`).
    ctx.set_request_uri(v);
    with_state(ctx, |s| s.request_uri = Some(v.to_string()));
}
