//! PHP output for code that `echo`es (`wp_print_scripts()`, `wp_head` callbacks ...).
//!
//! The script loader echoes into the request's output (`ctx.echo`) and honours the request's
//! output buffers (`ctx.ob_start()` / `ctx.ob_get_clean()` / `ctx.capture()`), so whatever a
//! print hook prints lands in the page at the right place without any bridging.
//!
//! The functions below are the former private buffer API, kept for compatibility: they now
//! act on `ctx`'s buffers. Nothing is held back any more, so callers that moved "rf-assets
//! output" into `ctx` (`ctx.echo(&take_output(ctx))`) can drop that step; [`take_output`]
//! keeps working for them (see its docs).

use rf_core::Ctx;

/// PHP `echo` (= `ctx.echo`).
pub fn echo(ctx: &Ctx, s: &str) {
    if !s.is_empty() {
        ctx.echo(s);
    }
}

/// `ob_start()` (= `ctx.ob_start()`).
pub fn ob_start(ctx: &Ctx) {
    ctx.ob_start();
}

/// `ob_get_clean()` (= `ctx.ob_get_clean()`) — returns `""` when no buffer is open.
pub fn ob_get_clean(ctx: &Ctx) -> String {
    ctx.ob_get_clean().unwrap_or_default()
}

/// `ob_get_level()` (= `ctx.ob_level()`).
pub fn ob_get_level(ctx: &Ctx) -> usize {
    ctx.ob_level()
}

/// Compatibility for the former private buffer: with no output buffer open, takes the
/// request output accumulated so far (`ctx.take_output()`), so `ctx.echo(&take_output(ctx))`
/// is a no-op and tests that read "what was printed since the last call" still work. Inside
/// an output buffer it returns `""` (the output is already in that buffer, where it belongs;
/// closing the caller's buffers would break them).
pub fn take_output(ctx: &Ctx) -> String {
    if ctx.ob_level() > 0 {
        return String::new();
    }
    ctx.take_output()
}

/// Run `f` and return everything it echoed (= `ctx.capture`).
pub fn capture(ctx: &Ctx, f: impl FnOnce()) -> String {
    ctx.capture(f)
}
