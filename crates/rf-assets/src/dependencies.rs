//! `_WP_Dependency` and `WP_Dependencies` — the registry/queue/ordering core shared by
//! [`crate::scripts::WpScripts`] and [`crate::styles::WpStyles`].

use indexmap::{IndexMap, IndexSet};
use rf_core::{Ctx, Value};
use std::sync::Arc;

/// `_WP_Dependency`.
///
/// `src` and `ver` keep PHP's loose types: `src` is a string, `false` (alias) or `true`
/// (the `colors` style); `ver` is a string, `false` (use the default version), `null`
/// (no version) or `true`. `args` is `null`, `1` (scripts: footer group) or a media string
/// (styles).
#[derive(Debug, Clone)]
pub struct Dependency {
    pub handle: String,
    pub src: Value,
    pub deps: Vec<String>,
    pub ver: Value,
    pub args: Value,
    pub extra: IndexMap<String, Value>,
    pub textdomain: Option<String>,
    pub translations_path: Option<String>,
}

impl Dependency {
    /// `new _WP_Dependency( $handle, $src, $deps, $ver, $args )`.
    pub fn new(handle: &str, src: Value, deps: Vec<String>, ver: Value, args: Value) -> Self {
        Dependency {
            handle: handle.to_string(),
            src,
            deps,
            ver,
            args,
            extra: IndexMap::new(),
            textdomain: None,
            translations_path: None,
        }
    }

    /// `_WP_Dependency::add_data()`.
    pub fn add_data(&mut self, name: &str, data: Value) -> bool {
        self.extra.insert(name.to_string(), data);
        true
    }

    /// `_WP_Dependency::set_translations()`.
    pub fn set_translations(&mut self, domain: &str, path: &str) -> bool {
        self.textdomain = Some(domain.to_string());
        self.translations_path = Some(path.to_string());
        true
    }

    /// The `src` as a string (`""` for `false`, `"1"` for `true`).
    pub fn src_str(&self) -> String {
        rf_core::php::to_php_string(&self.src)
    }

    /// `(bool) $src`.
    pub fn has_src(&self) -> bool {
        rf_core::php::truthy(&self.src)
    }
}

/// Which subclass the dependency set belongs to (affects `set_group()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DepKind {
    #[default]
    Scripts,
    Styles,
}

/// `WP_Dependencies`.
#[derive(Debug, Clone, Default)]
pub struct Dependencies {
    pub kind: DepKind,
    /// `$registered` — handle → item. Items are shared copy-on-write with the boot template.
    pub registered: IndexMap<String, Arc<Dependency>>,
    pub queue: Vec<String>,
    pub to_do: Vec<String>,
    pub done: Vec<String>,
    /// `$args` — query args appended via `handle?args`.
    pub args: IndexMap<String, String>,
    pub groups: IndexMap<String, i64>,
    pub group: i64,
    all_queued_deps: Option<IndexSet<String>>,
    queued_before_register: IndexMap<String, Option<String>>,
    dependencies_with_missing_dependencies: Vec<String>,
}

impl Dependencies {
    pub fn new(kind: DepKind) -> Self {
        Dependencies {
            kind,
            ..Default::default()
        }
    }

    /// Whether `handle` is registered.
    pub fn is_registered(&self, handle: &str) -> bool {
        self.registered.contains_key(handle)
    }

    /// Mutable access to a registered item (copy-on-write).
    pub fn get_mut(&mut self, handle: &str) -> Option<&mut Dependency> {
        self.registered.get_mut(handle).map(Arc::make_mut)
    }

    /// `WP_Dependencies::add()`.
    pub fn add(
        &mut self,
        handle: &str,
        src: Value,
        deps: Vec<String>,
        ver: Value,
        args: Value,
    ) -> bool {
        if self.registered.contains_key(handle) {
            return false;
        }
        self.registered.insert(
            handle.to_string(),
            Arc::new(Dependency::new(handle, src, deps, ver, args)),
        );
        if let Some(q) = self.queued_before_register.shift_remove(handle) {
            match q {
                Some(a) => self.enqueue(&[format!("{handle}?{a}")]),
                None => self.enqueue(&[handle.to_string()]),
            }
        }
        true
    }

    /// `WP_Dependencies::add()` with a prebuilt (shared, copy-on-write) item: the same as
    /// [`Dependencies::add`] (false when `handle` is already registered), without building
    /// the item. `dep.handle` must equal `handle`.
    pub fn add_shared(&mut self, handle: &str, dep: Arc<Dependency>) -> bool {
        if self.registered.contains_key(handle) {
            return false;
        }
        self.registered.insert(handle.to_string(), dep);
        if let Some(q) = self.queued_before_register.shift_remove(handle) {
            match q {
                Some(a) => self.enqueue(&[format!("{handle}?{a}")]),
                None => self.enqueue(&[handle.to_string()]),
            }
        }
        true
    }

    /// `WP_Dependencies::add_data()` (no subclass validation).
    pub fn add_data_raw(&mut self, handle: &str, key: &str, value: Value) -> bool {
        match self.get_mut(handle) {
            Some(d) => d.add_data(key, value),
            None => false,
        }
    }

    /// `WP_Dependencies::get_data()` — `None` stands for PHP `false`.
    pub fn get_data(&self, handle: &str, key: &str) -> Option<&Value> {
        self.registered.get(handle)?.extra.get(key)
    }

    /// `WP_Dependencies::remove()`.
    pub fn remove(&mut self, handles: &[&str]) {
        for h in handles {
            self.registered.shift_remove(*h);
        }
    }

    /// `WP_Dependencies::enqueue()` (accepts `handle?query` strings).
    pub fn enqueue(&mut self, handles: &[String]) {
        for h in handles {
            let (name, arg) = split_handle(h);
            if !self.queue.iter().any(|q| q == name) && self.registered.contains_key(name) {
                self.queue.push(name.to_string());
                self.all_queued_deps = None;
                if let Some(a) = arg {
                    self.args.insert(name.to_string(), a.to_string());
                }
            } else if !self.registered.contains_key(name) {
                self.queued_before_register
                    .insert(name.to_string(), arg.map(str::to_string));
            }
        }
    }

    /// `WP_Dependencies::dequeue()`.
    pub fn dequeue(&mut self, handles: &[String]) {
        for h in handles {
            let (name, _) = split_handle(h);
            if let Some(pos) = self.queue.iter().position(|q| q == name) {
                self.all_queued_deps = None;
                self.queue.remove(pos);
                self.args.shift_remove(name);
            } else {
                self.queued_before_register.shift_remove(name);
            }
        }
    }

    /// `WP_Dependencies::recurse_deps()`.
    fn recurse_deps(&mut self, handle: &str) -> bool {
        if let Some(all) = &self.all_queued_deps {
            return all.contains(handle);
        }
        let mut all: IndexSet<String> = self.queue.iter().cloned().collect();
        let mut queues: Vec<Vec<String>> = Vec::new();
        let mut done: IndexSet<String> = IndexSet::new();
        let mut queue = self.queue.clone();
        loop {
            for queued in &queue {
                if !done.contains(queued)
                    && let Some(d) = self.registered.get(queued)
                {
                    if !d.deps.is_empty() {
                        for dep in &d.deps {
                            all.insert(dep.clone());
                        }
                        queues.push(d.deps.clone());
                    }
                    done.insert(queued.clone());
                }
            }
            match queues.pop() {
                Some(q) => queue = q,
                None => break,
            }
        }
        let r = all.contains(handle);
        self.all_queued_deps = Some(all);
        r
    }

    /// `WP_Dependencies::query( $handle, 'enqueued' )` (includes dependencies of queued items).
    pub fn is_enqueued(&mut self, handle: &str) -> bool {
        if self.queue.iter().any(|q| q == handle) {
            return true;
        }
        self.recurse_deps(handle)
    }

    /// `WP_Dependencies::query()` for boolean statuses (`registered`, `enqueued`/`queue`,
    /// `to_do`/`to_print`, `done`/`printed`).
    pub fn query(&mut self, handle: &str, status: &str) -> bool {
        match status {
            "registered" | "scripts" => self.registered.contains_key(handle),
            "enqueued" | "queue" => self.is_enqueued(handle),
            "to_do" | "to_print" => self.to_do.iter().any(|h| h == handle),
            "done" | "printed" => self.done.iter().any(|h| h == handle),
            _ => false,
        }
    }

    /// `set_group()` (with `WP_Scripts::set_group()` semantics for scripts).
    pub fn set_group(&mut self, handle: &str, group: Option<i64>) -> bool {
        let group = match self.kind {
            DepKind::Scripts => {
                let mut calculated = match self.registered.get(handle) {
                    Some(d) if d.args == 1 => 1,
                    _ => self
                        .get_data(handle, "group")
                        .map(rf_core::php::value_intval)
                        .unwrap_or(0),
                };
                if let Some(g) = group
                    && calculated > g
                {
                    calculated = g;
                }
                calculated
            }
            DepKind::Styles => group.unwrap_or(0),
        };
        if let Some(g) = self.groups.get(handle)
            && *g <= group
        {
            return false;
        }
        self.groups.insert(handle.to_string(), group);
        true
    }

    /// `WP_Dependencies::all_deps()` (without the `print_*_array` filter, which the
    /// subclasses apply).
    pub fn all_deps(&mut self, handles: &[String], recursion: bool, group: Option<i64>) -> bool {
        if handles.is_empty() {
            return false;
        }
        for raw in handles {
            let (handle, arg) = split_handle(raw);
            let queued = self.to_do.iter().any(|h| h == handle);
            if self.done.iter().any(|h| h == handle) {
                continue;
            }
            let moved = self.set_group(handle, group);
            let new_group = self.groups.get(handle).copied().unwrap_or(0);
            if queued && !moved {
                continue;
            }
            let mut keep_going = true;
            match self.registered.get(handle) {
                None => keep_going = false,
                Some(d) => {
                    let missing: Vec<String> = d
                        .deps
                        .iter()
                        .filter(|dep| !self.registered.contains_key(dep.as_str()))
                        .cloned()
                        .collect();
                    if !missing.is_empty() {
                        if !self
                            .dependencies_with_missing_dependencies
                            .iter()
                            .any(|h| h == handle)
                        {
                            tracing::debug!(
                                "_doing_it_wrong: The handle \"{handle}\" was enqueued with dependencies that are not registered: {}.",
                                missing.join(", ")
                            );
                            self.dependencies_with_missing_dependencies
                                .push(handle.to_string());
                        }
                        keep_going = false;
                    } else if !d.deps.is_empty() {
                        let deps = d.deps.clone();
                        if !self.all_deps(&deps, true, Some(new_group)) {
                            keep_going = false;
                        }
                    }
                }
            }
            if !keep_going {
                if recursion {
                    return false;
                }
                continue;
            }
            if queued {
                continue;
            }
            if let Some(a) = arg {
                self.args.insert(handle.to_string(), a.to_string());
            }
            self.to_do.push(handle.to_string());
        }
        true
    }

    /// `WP_Dependencies::get_etag( $load )`.
    pub fn get_etag(&self, load: &[String]) -> String {
        let mut etag = format!("WP:{};", rf_core::WP_VERSION);
        for h in load {
            if let Some(d) = self.registered.get(h) {
                let ver = if d.ver.is_null() {
                    rf_core::WP_VERSION.to_string()
                } else {
                    rf_core::php::to_php_string(&d.ver)
                };
                etag.push_str(&format!("{h}:{ver};"));
            }
        }
        format!("W/\"{}\"", rf_core::util::md5_hex(etag.as_bytes()))
    }

    /// Apply a `print_scripts_array` / `print_styles_array` style filter to `to_do`.
    pub(crate) fn filter_to_do(&mut self, ctx: &Ctx, hook: &str) {
        if !rf_core::hooks::has_filter(ctx, hook) {
            return;
        }
        let v = Value::Array(
            self.to_do
                .iter()
                .map(|s| Value::String(s.clone()))
                .collect(),
        );
        let out = rf_core::hooks::apply_filters(ctx, hook, v, &[]);
        self.to_do = match out {
            Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
            Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
            _ => Vec::new(),
        };
    }
}

/// Split `handle?query` into its parts (PHP `explode( '?', $handle )`).
pub fn split_handle(h: &str) -> (&str, Option<&str>) {
    let mut parts = h.split('?');
    let name = parts.next().unwrap_or("");
    (name, parts.next())
}

/// `WP_Dependencies` `$ver` → the string used in concat version keys (`$obj->ver ? $obj->ver : default`).
pub(crate) fn concat_ver(dep: &Dependency, default_version: &str, args: Option<&String>) -> String {
    let mut ver = if dep.ver.is_null() {
        String::new()
    } else if rf_core::php::truthy(&dep.ver) {
        rf_core::php::to_php_string(&dep.ver)
    } else {
        default_version.to_string()
    };
    if let Some(a) = args {
        ver = if ver.is_empty() {
            a.clone()
        } else {
            format!("{ver}&amp;{a}")
        };
    }
    ver
}

/// The version-appending logic shared by `WP_Scripts::do_item()` and `WP_Styles::_css_href()`.
pub(crate) fn append_version(
    src: &str,
    ver: &Value,
    default_version: &str,
    added_args: &str,
) -> String {
    let ver_to_add = if php_empty(ver) && !ver.is_null() {
        default_version.to_string()
    } else if matches!(ver, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
        rf_core::php::to_php_string(ver)
    } else {
        String::new()
    };
    if ver_to_add.is_empty() && added_args.is_empty() {
        return src.to_string();
    }
    let (mut s, fragment) = match src.find('#') {
        Some(i) => (src[..i].to_string(), Some(&src[i..])),
        None => (src.to_string(), None),
    };
    if !ver_to_add.is_empty() {
        let sep = if s.contains('?') { '&' } else { '?' };
        s.push(sep);
        s.push_str("ver=");
        s.push_str(&rf_core::util::rawurlencode(&ver_to_add));
    }
    if !added_args.is_empty() {
        let sep = if s.contains('?') { '&' } else { '?' };
        s.push(sep);
        s.push_str(added_args);
    }
    if let Some(f) = fragment {
        s.push_str(f);
    }
    s
}

/// PHP `empty()`.
pub(crate) fn php_empty(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// `preg_match( '|^(https?:)?//|', $src )`.
pub(crate) fn is_absolute_src(src: &str) -> bool {
    src.starts_with("//") || src.starts_with("http://") || src.starts_with("https://")
}

/// Prefix relative sources with the base URL (shared by scripts and styles).
pub(crate) fn absolutize(src: &str, base_url: &str, content_url: &str) -> String {
    if !is_absolute_src(src) && !(!content_url.is_empty() && src.starts_with(content_url)) {
        format!("{base_url}{src}")
    } else {
        src.to_string()
    }
}
