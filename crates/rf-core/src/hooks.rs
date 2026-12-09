//! The Plugin API: actions and filters, mirroring `WP_Hook`.
//!
//! Callbacks are identified by a string id (WordPress uses the callable itself) so they
//! can be removed and looked up again. Values are [`Value`]s; typed helpers exist for the
//! common cases.
//!
//! Boot-time hooks live on [`crate::AppBuilder`] / [`crate::App`] and are frozen into a
//! shared, immutable base when the app is built. Every request gets a cheap copy in
//! [`Ctx`]: tags modified during the request are copied on first write (copy-on-write),
//! so creating a context never clones the whole registry.
//!
//! Iteration follows `WP_Hook::apply_filters()`: callbacks at the priority currently
//! running are a snapshot, but priorities added or removed while a hook runs are honoured
//! (a callback added at a later priority runs in the same pass, a removed later priority
//! does not). The `all` hook runs before every hook, as in WordPress.
//!
//! ```ignore
//! b.hooks.add_filter("the_title", "myplugin::shout", 10, |_ctx, v, _args| {
//!     Value::String(v.as_str().unwrap_or("").to_uppercase())
//! });
//! let t = rf_core::hooks::apply_filters_str(ctx, "the_title", title, &[json!(post_id)]);
//! ```

use crate::app::Ctx;
use crate::Value;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

/// A filter callback: receives the value being filtered and the extra args, returns the new value.
pub type FilterFn = Arc<dyn Fn(&Ctx, Value, &[Value]) -> Value + Send + Sync>;

#[derive(Clone)]
pub struct HookEntry {
    pub id: String,
    pub priority: i32,
    pub cb: FilterFn,
}

type List = Arc<Vec<HookEntry>>;

/// The hook registry (`$wp_filter`) plus counters (`$wp_actions`, `$wp_filters`) and the
/// current-filter stack (`$wp_current_filter`).
#[derive(Clone, Default)]
pub struct Hooks {
    /// Frozen boot-time hooks shared by every request.
    base: Arc<HashMap<String, List>>,
    /// Tags added or modified since the last freeze (override `base`).
    local: HashMap<String, List>,
    /// Per-tag modification stamp (0 = unchanged since freeze).
    versions: HashMap<String, u64>,
    stamp: u64,
    actions_done: HashMap<String, u64>,
    filters_done: HashMap<String, u64>,
    stack: Vec<String>,
}

impl Hooks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merge request/boot-local modifications into the shared base (done by `AppBuilder::build`).
    pub fn freeze(&mut self) {
        if self.local.is_empty() {
            return;
        }
        let mut base: HashMap<String, List> = (*self.base).clone();
        for (k, v) in self.local.drain() {
            if v.is_empty() {
                base.remove(&k);
            } else {
                base.insert(k, v);
            }
        }
        self.base = Arc::new(base);
        self.versions.clear();
    }

    fn list(&self, tag: &str) -> Option<&List> {
        match self.local.get(tag) {
            Some(l) => Some(l),
            None => self.base.get(tag),
        }
    }

    fn list_mut(&mut self, tag: &str) -> &mut Vec<HookEntry> {
        self.stamp += 1;
        let stamp = self.stamp;
        match self.versions.get_mut(tag) {
            Some(v) => *v = stamp,
            None => {
                self.versions.insert(tag.to_string(), stamp);
            }
        }
        if !self.local.contains_key(tag) {
            let init = self.base.get(tag).cloned().unwrap_or_default();
            self.local.insert(tag.to_string(), init);
        }
        Arc::make_mut(self.local.get_mut(tag).expect("inserted above"))
    }

    /// `add_filter()`. Same id + priority replaces the existing entry (like WP with the same callable).
    pub fn add_filter<F>(&mut self, tag: &str, id: &str, priority: i32, f: F)
    where
        F: Fn(&Ctx, Value, &[Value]) -> Value + Send + Sync + 'static,
    {
        self.add_filter_arc(tag, id, priority, Arc::new(f));
    }

    pub fn add_filter_arc(&mut self, tag: &str, id: &str, priority: i32, cb: FilterFn) {
        let list = self.list_mut(tag);
        if let Some(existing) = list.iter_mut().find(|e| e.id == id && e.priority == priority) {
            existing.cb = cb;
            return;
        }
        // keep stable order: sorted by priority, insertion order within a priority
        let pos = list.iter().position(|e| e.priority > priority).unwrap_or(list.len());
        list.insert(pos, HookEntry { id: id.to_string(), priority, cb });
    }

    /// `add_action()`.
    pub fn add_action<F>(&mut self, tag: &str, id: &str, priority: i32, f: F)
    where
        F: Fn(&Ctx, &[Value]) + Send + Sync + 'static,
    {
        self.add_filter_arc(tag, id, priority, action_fn(f));
    }

    /// `remove_filter()` / `remove_action()`. `priority: None` removes the id at every
    /// priority. Returns whether something was removed.
    pub fn remove_filter(&mut self, tag: &str, id: &str, priority: Option<i32>) -> bool {
        let present = self
            .list(tag)
            .is_some_and(|l| l.iter().any(|e| e.id == id && priority.is_none_or(|p| p == e.priority)));
        if !present {
            return false;
        }
        self.list_mut(tag).retain(|e| !(e.id == id && priority.is_none_or(|p| p == e.priority)));
        true
    }

    /// `remove_all_filters()`.
    pub fn remove_all(&mut self, tag: &str, priority: Option<i32>) {
        if self.list(tag).is_none_or(|l| l.is_empty()) {
            return;
        }
        let list = self.list_mut(tag);
        match priority {
            Some(p) => list.retain(|e| e.priority != p),
            None => list.clear(),
        }
    }

    /// `has_filter()` — returns the priority if `id` is given, else whether any callbacks exist.
    pub fn has_filter(&self, tag: &str, id: Option<&str>) -> Option<i32> {
        let list = self.list(tag)?;
        match id {
            Some(id) => list.iter().find(|e| e.id == id).map(|e| e.priority),
            None => (!list.is_empty()).then_some(0),
        }
    }

    /// All callbacks registered for a hook, in execution order.
    pub fn callbacks(&self, tag: &str) -> Vec<HookEntry> {
        self.list(tag).map(|l| l.as_ref().clone()).unwrap_or_default()
    }

    /// `(id, priority)` of every callback on a hook, in execution order.
    pub fn callback_ids(&self, tag: &str) -> Vec<(String, i32)> {
        self.list(tag).map(|l| l.iter().map(|e| (e.id.clone(), e.priority)).collect()).unwrap_or_default()
    }

    /// Look up a registered callback by id (first match), e.g. to re-add it later the way
    /// `_restore_wpautop_hook()` does. Returns `(priority, callback)`.
    pub fn get_callback(&self, tag: &str, id: &str) -> Option<(i32, FilterFn)> {
        self.list(tag)?.iter().find(|e| e.id == id).map(|e| (e.priority, e.cb.clone()))
    }

    /// Modification stamp of a hook: 0 while the hook is exactly as frozen at boot, otherwise
    /// a value that changes on every add/remove. Use it to cache results that depend on the
    /// set of callbacks.
    pub fn version(&self, tag: &str) -> u64 {
        self.versions.get(tag).copied().unwrap_or(0)
    }

    /// Number of times an action has fired (`did_action()`).
    pub fn did_action(&self, tag: &str) -> u64 {
        self.actions_done.get(tag).copied().unwrap_or(0)
    }

    /// Number of times a filter has been applied (`did_filter()`).
    pub fn did_filter(&self, tag: &str) -> u64 {
        self.filters_done.get(tag).copied().unwrap_or(0)
    }

    /// `current_filter()`.
    pub fn current_filter(&self) -> Option<&str> {
        self.stack.last().map(String::as_str)
    }

    /// `doing_filter()`.
    pub fn doing_filter(&self, tag: Option<&str>) -> bool {
        match tag {
            Some(t) => self.stack.iter().any(|s| s == t),
            None => !self.stack.is_empty(),
        }
    }

    /// Registered hook names (diagnostics).
    pub fn tags(&self) -> Vec<String> {
        let mut v: Vec<String> = self.base.keys().filter(|k| !self.local.contains_key(*k)).cloned().collect();
        v.extend(self.local.iter().filter(|(_, l)| !l.is_empty()).map(|(k, _)| k.clone()));
        v
    }
}

/// Wrap an action callback (`Fn(&Ctx, &[Value])`) as a filter callback that returns its
/// first argument unchanged.
pub fn action_fn<F>(f: F) -> FilterFn
where
    F: Fn(&Ctx, &[Value]) + Send + Sync + 'static,
{
    Arc::new(move |ctx: &Ctx, v: Value, args: &[Value]| {
        // For actions, the first argument is passed as `v`; rebuild the full arg list.
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(v.clone());
        all.extend_from_slice(args);
        f(ctx, &all);
        v
    })
}

fn bump(map: &mut HashMap<String, u64>, tag: &str) {
    match map.get_mut(tag) {
        Some(n) => *n += 1,
        None => {
            map.insert(tag.to_string(), 1);
        }
    }
}

/// `_wp_call_all_hook()`: callbacks on `all` receive the hook name as the value and the
/// hook's arguments as args.
fn call_all_hook(ctx: &Ctx, tag: &str, value: &Value, args: &[Value]) {
    if tag == "all" {
        return;
    }
    let list = match ctx.hooks.borrow().list("all") {
        Some(l) if !l.is_empty() => l.clone(),
        _ => return,
    };
    let mut all_args = Vec::with_capacity(args.len() + 1);
    all_args.push(value.clone());
    all_args.extend_from_slice(args);
    for e in list.iter() {
        (e.cb)(ctx, Value::String(tag.to_string()), &all_args);
    }
}

/// Run the callbacks of `tag` with WP_Hook iteration semantics.
fn run(ctx: &Ctx, tag: &str, value: Value, args: &[Value]) -> Value {
    let first = match ctx.hooks.borrow().list(tag) {
        Some(l) if !l.is_empty() => l.clone(),
        _ => return value,
    };
    ctx.hooks.borrow_mut().stack.push(tag.to_string());
    let mut v = value;
    let mut list = first;
    let mut i = 0;
    loop {
        let p = list[i].priority;
        let end = list[i..].iter().position(|e| e.priority != p).map_or(list.len(), |x| i + x);
        for e in &list[i..end] {
            v = (e.cb)(ctx, v, args);
            if ctx.exiting() {
                // PHP `exit` inside a callback: nothing else runs.
                ctx.hooks.borrow_mut().stack.pop();
                return v;
            }
        }
        let next = {
            let h = ctx.hooks.borrow();
            h.list(tag).and_then(|cur| cur.iter().position(|e| e.priority > p).map(|j| (cur.clone(), j)))
        };
        match next {
            Some((cur, j)) => {
                list = cur;
                i = j;
            }
            None => break,
        }
    }
    ctx.hooks.borrow_mut().stack.pop();
    v
}

/// `apply_filters()` on a request context.
pub fn apply_filters(ctx: &Ctx, tag: &str, value: Value, args: &[Value]) -> Value {
    bump(&mut ctx.hooks.borrow_mut().filters_done, tag);
    call_all_hook(ctx, tag, &value, args);
    run(ctx, tag, value, args)
}

/// `apply_filters()` for strings.
pub fn apply_filters_str(ctx: &Ctx, tag: &str, value: impl Into<String>, args: &[Value]) -> String {
    let value = value.into();
    if !has_filter(ctx, tag) && !has_filter(ctx, "all") {
        bump(&mut ctx.hooks.borrow_mut().filters_done, tag);
        return value;
    }
    match apply_filters(ctx, tag, Value::String(value), args) {
        Value::String(s) => s,
        other => crate::php::to_php_string(&other),
    }
}

/// `apply_filters()` for booleans (PHP truthiness of the result).
pub fn apply_filters_bool(ctx: &Ctx, tag: &str, value: bool, args: &[Value]) -> bool {
    crate::php::truthy(&apply_filters(ctx, tag, Value::Bool(value), args))
}

/// `apply_filters()` for integers.
pub fn apply_filters_i64(ctx: &Ctx, tag: &str, value: i64, args: &[Value]) -> i64 {
    crate::php::value_intval(&apply_filters(ctx, tag, Value::from(value), args))
}

/// `do_action()`. `args[0]` is the first action argument (if any).
pub fn do_action(ctx: &Ctx, tag: &str, args: &[Value]) {
    bump(&mut ctx.hooks.borrow_mut().actions_done, tag);
    let (first, rest) = match args.split_first() {
        Some((f, r)) => (f.clone(), r),
        None => (Value::Null, &[][..]),
    };
    call_all_hook(ctx, tag, &first, rest);
    run(ctx, tag, first, rest);
}

/// `do_action_ref_array()` for actions whose callbacks modify their first argument (PHP
/// objects passed by handle): runs like a filter on `value` but counts as an action.
pub fn do_action_ref(ctx: &Ctx, tag: &str, value: Value, args: &[Value]) -> Value {
    bump(&mut ctx.hooks.borrow_mut().actions_done, tag);
    call_all_hook(ctx, tag, &value, args);
    run(ctx, tag, value, args)
}

/// `has_filter()` / `has_action()` without a specific callback.
pub fn has_filter(ctx: &Ctx, tag: &str) -> bool {
    ctx.hooks.borrow().has_filter(tag, None).is_some()
}

/// `has_filter( $tag, $callback )`: the priority of a specific callback id.
pub fn has_filter_id(ctx: &Ctx, tag: &str, id: &str) -> Option<i32> {
    ctx.hooks.borrow().has_filter(tag, Some(id))
}

/// `has_action( $hook_name )` (alias of [`has_filter`], like PHP).
pub fn has_action(ctx: &Ctx, tag: &str) -> bool {
    has_filter(ctx, tag)
}

/// `has_action( $hook_name, $callback )`: the priority of a specific callback id (`None`
/// when that callback is not attached) — PHP's `false|int` return.
pub fn has_action_id(ctx: &Ctx, tag: &str, id: &str) -> Option<i32> {
    has_filter_id(ctx, tag, id)
}

/// `_deprecated_hook()`: fires `deprecated_hook_run`. RustFolio never prints the
/// `WP_DEBUG` notice (it is logged at debug level instead).
pub fn deprecated_hook(ctx: &Ctx, tag: &str, version: &str, replacement: &str, message: &str) {
    do_action(ctx, "deprecated_hook_run", &[json!(tag), json!(replacement), json!(version), json!(message)]);
    tracing::debug!(hook = tag, version, replacement, "deprecated hook used");
}

/// `do_action_deprecated( $hook_name, $args, $version, $replacement, $message )`: runs the
/// action only when something is attached to it (and then reports the deprecation).
pub fn do_action_deprecated(ctx: &Ctx, tag: &str, args: &[Value], version: &str, replacement: &str, message: &str) {
    if !has_filter(ctx, tag) {
        return;
    }
    deprecated_hook(ctx, tag, version, replacement, message);
    do_action(ctx, tag, args);
}

/// `apply_filters_deprecated( $hook_name, $args, $version, $replacement, $message )`:
/// `value` is `$args[0]`, `args` the rest. Returns `value` untouched when nothing is attached.
pub fn apply_filters_deprecated(
    ctx: &Ctx,
    tag: &str,
    value: Value,
    args: &[Value],
    version: &str,
    replacement: &str,
    message: &str,
) -> Value {
    if !has_filter(ctx, tag) {
        return value;
    }
    deprecated_hook(ctx, tag, version, replacement, message);
    apply_filters(ctx, tag, value, args)
}

/// `did_action()`.
pub fn did_action(ctx: &Ctx, tag: &str) -> u64 {
    ctx.hooks.borrow().did_action(tag)
}

/// `did_filter()`.
pub fn did_filter(ctx: &Ctx, tag: &str) -> u64 {
    ctx.hooks.borrow().did_filter(tag)
}

/// `add_filter()` at request time.
pub fn add_filter<F>(ctx: &Ctx, tag: &str, id: &str, priority: i32, f: F)
where
    F: Fn(&Ctx, Value, &[Value]) -> Value + Send + Sync + 'static,
{
    ctx.hooks.borrow_mut().add_filter(tag, id, priority, f);
}

/// `add_filter()` at request time with an existing callback (e.g. from [`get_callback`]).
pub fn add_filter_arc(ctx: &Ctx, tag: &str, id: &str, priority: i32, cb: FilterFn) {
    ctx.hooks.borrow_mut().add_filter_arc(tag, id, priority, cb);
}

/// `add_action()` at request time.
pub fn add_action<F>(ctx: &Ctx, tag: &str, id: &str, priority: i32, f: F)
where
    F: Fn(&Ctx, &[Value]) + Send + Sync + 'static,
{
    ctx.hooks.borrow_mut().add_action(tag, id, priority, f);
}

/// `remove_filter()` at request time.
pub fn remove_filter(ctx: &Ctx, tag: &str, id: &str, priority: Option<i32>) -> bool {
    ctx.hooks.borrow_mut().remove_filter(tag, id, priority)
}

/// `remove_all_filters()` at request time.
pub fn remove_all_filters(ctx: &Ctx, tag: &str, priority: Option<i32>) {
    ctx.hooks.borrow_mut().remove_all(tag, priority)
}

/// Look up a callback registered on `tag` by id: `(priority, callback)`.
pub fn get_callback(ctx: &Ctx, tag: &str, id: &str) -> Option<(i32, FilterFn)> {
    ctx.hooks.borrow().get_callback(tag, id)
}

/// Modification stamp of a hook (see [`Hooks::version`]).
pub fn hook_version(ctx: &Ctx, tag: &str) -> u64 {
    ctx.hooks.borrow().version(tag)
}

/// `current_filter()`.
pub fn current_filter(ctx: &Ctx) -> Option<String> {
    ctx.hooks.borrow().current_filter().map(str::to_string)
}

/// `doing_action()` / `doing_filter()`.
pub fn doing_filter(ctx: &Ctx, tag: Option<&str>) -> bool {
    ctx.hooks.borrow().doing_filter(tag)
}

/// `doing_action( $hook_name )` (alias of [`doing_filter`], like PHP).
pub fn doing_action(ctx: &Ctx, tag: Option<&str>) -> bool {
    doing_filter(ctx, tag)
}

/// `current_action()` (alias of [`current_filter`]).
pub fn current_action(ctx: &Ctx) -> Option<String> {
    current_filter(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn app_s(v: &Value, s: &str) -> Value {
        json!(format!("{}{s}", v.as_str().unwrap()))
    }

    #[test]
    fn priority_order_and_removal() {
        let app = crate::testing::offline_app();
        let ctx = Ctx::cli(app);
        add_filter(&ctx, "t", "a", 20, |_, v, _| app_s(&v, "a"));
        add_filter(&ctx, "t", "b", 5, |_, v, _| app_s(&v, "b"));
        add_filter(&ctx, "t", "c", 20, |_, v, _| app_s(&v, "c"));
        assert_eq!(apply_filters_str(&ctx, "t", "x", &[]), "xbac");
        remove_filter(&ctx, "t", "a", None);
        assert_eq!(apply_filters_str(&ctx, "t", "x", &[]), "xbc");
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hits.clone();
        add_action(&ctx, "init", "count", 10, move |_, args| {
            assert_eq!(args.len(), 2);
            h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        do_action(&ctx, "init", &[json!(1), json!(2)]);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(did_action(&ctx, "init"), 1);
        assert_eq!(did_filter(&ctx, "t"), 2);
    }

    #[test]
    fn mutation_during_iteration_matches_wp_hook() {
        let app = crate::testing::offline_app();
        let ctx = Ctx::cli(app);
        // A callback at priority 10 adds one at 20 (runs this pass), one at 10 (does not),
        // and removes the one at 30 (does not run).
        add_filter(&ctx, "m", "adder", 10, |ctx, v, _| {
            add_filter(ctx, "m", "late", 20, |_, v, _| app_s(&v, "L"));
            add_filter(ctx, "m", "same", 10, |_, v, _| app_s(&v, "S"));
            remove_filter(ctx, "m", "gone", Some(30));
            app_s(&v, "A")
        });
        add_filter(&ctx, "m", "gone", 30, |_, v, _| app_s(&v, "G"));
        assert_eq!(apply_filters_str(&ctx, "m", "", &[]), "AL");
        // Second pass: everything registered now runs.
        assert_eq!(apply_filters_str(&ctx, "m", "", &[]), "ASL");
    }

    #[test]
    fn copy_on_write_per_request() {
        let mut b = crate::testing::offline_builder();
        b.hooks.add_filter("t", "base", 10, |_, v, _| app_s(&v, "B"));
        let app = b.build();
        let c1 = Ctx::cli(app.clone());
        assert_eq!(hook_version(&c1, "t"), 0);
        add_filter(&c1, "t", "req", 10, |_, v, _| app_s(&v, "R"));
        assert_ne!(hook_version(&c1, "t"), 0);
        assert_eq!(apply_filters_str(&c1, "t", "", &[]), "BR");
        let c2 = Ctx::cli(app);
        assert_eq!(apply_filters_str(&c2, "t", "", &[]), "B");
        let (p, cb) = get_callback(&c2, "t", "base").unwrap();
        assert_eq!(p, 10);
        remove_filter(&c2, "t", "base", None);
        assert_eq!(apply_filters_str(&c2, "t", "", &[]), "");
        add_filter_arc(&c2, "t", "base", p, cb);
        assert_eq!(apply_filters_str(&c2, "t", "", &[]), "B");
    }

    #[test]
    fn all_hook() {
        let app = crate::testing::offline_app();
        let ctx = Ctx::cli(app);
        let seen = std::sync::Arc::new(parking_lot_free::Seen::default());
        let s2 = seen.clone();
        add_action(&ctx, "all", "spy", 10, move |_, args| s2.push(args[0].as_str().unwrap_or("").to_string()));
        apply_filters(&ctx, "foo", json!(1), &[]);
        do_action(&ctx, "bar", &[]);
        assert_eq!(seen.get(), vec!["foo".to_string(), "bar".to_string()]);
    }

    mod parking_lot_free {
        #[derive(Default)]
        pub struct Seen(std::sync::Mutex<Vec<String>>);
        impl Seen {
            pub fn push(&self, s: String) {
                self.0.lock().unwrap().push(s);
            }
            pub fn get(&self) -> Vec<String> {
                self.0.lock().unwrap().clone()
            }
        }
    }
}
