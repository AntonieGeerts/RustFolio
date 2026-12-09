//! Per-request globals of the content screens (`$mode`, `$avail_post_stati`, `$per_page`,
//! `$post_type`, the `$_GET` overrides PHP writes back into the superglobal).

use rf_core::{Ctx, Map, Value};

/// The list-table globals.
#[derive(Default, Clone)]
pub struct ContentState {
    /// `$mode` (`list` / `excerpt` / `grid`).
    pub mode: String,
    /// `$avail_post_stati`.
    pub avail_post_stati: Vec<String>,
    /// `$per_page`.
    pub per_page: i64,
    /// `$_GET[...] = ...` assignments made by the screens.
    pub get_overlay: Map<String, Value>,
}

/// Read the state.
pub fn state(ctx: &Ctx) -> ContentState {
    ctx.st::<ContentState>().borrow().clone()
}

/// Mutate the state.
pub fn with_state<R>(ctx: &Ctx, f: impl FnOnce(&mut ContentState) -> R) -> R {
    f(&mut ctx.st::<ContentState>().borrow_mut())
}

/// `$_GET` overrides.
pub fn get_overlay(ctx: &Ctx) -> Map<String, Value> {
    ctx.st::<ContentState>().borrow().get_overlay.clone()
}

/// `$_GET[ $name ]` with the overrides applied.
pub fn get_var(ctx: &Ctx, name: &str) -> Option<Value> {
    if let Some(v) = ctx.st::<ContentState>().borrow().get_overlay.get(name) {
        return Some(v.clone());
    }
    ctx.req.get.get(name).cloned()
}

/// `$_GET` with the overrides applied.
pub fn get_all(ctx: &Ctx) -> Map<String, Value> {
    let mut m = ctx.req.get.as_object().cloned().unwrap_or_default();
    for (k, v) in get_overlay(ctx) {
        m.insert(k, v);
    }
    m
}

/// `$mode`.
pub fn mode(ctx: &Ctx) -> String {
    ctx.st::<ContentState>().borrow().mode.clone()
}
