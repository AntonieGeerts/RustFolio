//! Named callables: the Rust stand-in for PHP callbacks passed as *argument values*
//! (`wp_tag_cloud()`'s `topic_count_text_callback` / `topic_count_scale_callback` ...).
//! Register a function under a name at boot with [`register_callable`]; arguments that
//! hold that name then call it. Unknown names fall back to WordPress' defaults.

use rf_core::{AppBuilder, Ctx, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// A callable taking the PHP call's arguments.
pub type CallableFn = Arc<dyn Fn(&Ctx, &[Value]) -> Value + Send + Sync>;

/// Boot registry of named callables.
#[derive(Default, Clone)]
pub struct CallableRegistry {
    pub fns: HashMap<String, CallableFn>,
}

/// Register `f` under `name` (boot time).
pub fn register_callable(b: &mut AppBuilder, name: &str, f: CallableFn) {
    b.registry::<CallableRegistry>()
        .fns
        .insert(name.to_string(), f);
}

/// The callable named by `v` (a non-empty string), if registered.
pub fn lookup(ctx: &Ctx, v: Option<&Value>) -> Option<CallableFn> {
    let name = v.and_then(|v| v.as_str()).filter(|s| !s.is_empty())?;
    ctx.reg::<CallableRegistry>()?.fns.get(name).cloned()
}
