//! `WP_Block_Type_Registry` (wp-includes/class-wp-block-type-registry.php) as a boot-time
//! [`AppBuilder`] registry, plus a per-request overlay for block types registered or
//! unregistered while handling a request, and `register_block_type()` /
//! `unregister_block_type()` / `get_dynamic_block_names()`.
//!
//! Boot: `b.registry::<BlockTypeRegistry>()`. Request: [`get_block_type`] /
//! [`get_all_block_types`] consult the [`RequestBlockTypes`] overlay first.

use crate::block_type::{BlockType, BlockTypeArgs, RenderCallback, VariationCallback};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{AppBuilder, Ctx};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

static NAME_MATCHER: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9-]+/[a-z0-9-]+$").unwrap());

/// `_doing_it_wrong()` — WordPress prints a notice in debug mode; RustFolio logs it.
pub(crate) fn doing_it_wrong(function: &str, message: &str, version: &str) {
    tracing::warn!(target: "doing_it_wrong", "{function} was called incorrectly. {message} (This message was added in version {version}.)");
}

/// Validate a block type name the way `WP_Block_Type_Registry::register()` does.
pub fn validate_block_type_name(name: &str) -> Result<(), String> {
    if name.bytes().any(|c| c.is_ascii_uppercase()) {
        return Err(format!("Block type names must not contain uppercase characters. \"{name}\" was given."));
    }
    if !NAME_MATCHER.is_match(name) {
        return Err(format!(
            "Block type names must contain a namespace prefix. Example: my-plugin/my-custom-block-type. \"{name}\" was given."
        ));
    }
    Ok(())
}

/// `WP_Block_Type_Registry` — registered block types in registration order.
#[derive(Default, Clone)]
pub struct BlockTypeRegistry {
    registered_block_types: IndexMap<String, Arc<BlockType>>,
    /// Render callbacks attached by name before the block type was registered.
    pending_render_callbacks: HashMap<String, RenderCallback>,
    /// Variation callbacks attached by name before the block type was registered.
    pending_variation_callbacks: HashMap<String, VariationCallback>,
}

impl BlockTypeRegistry {
    /// `WP_Block_Type_Registry::register( $name, $args )`. `ctx` enables the
    /// `register_block_type_args` filter. Returns `None` (PHP `false`) on failure.
    pub fn register(&mut self, ctx: Option<&Ctx>, name: &str, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
        if let Err(msg) = validate_block_type_name(name) {
            doing_it_wrong("WP_Block_Type_Registry::register", &msg, "5.0.0");
            return None;
        }
        if self.is_registered(name) {
            doing_it_wrong("WP_Block_Type_Registry::register", &format!("Block type \"{name}\" is already registered."), "5.0.0");
            return None;
        }
        let block_type = BlockType::new(ctx, name, args);
        self.insert(block_type)
    }

    /// `WP_Block_Type_Registry::register( WP_Block_Type $block_type )`.
    pub fn register_instance(&mut self, block_type: BlockType) -> Option<Arc<BlockType>> {
        if let Err(msg) = validate_block_type_name(&block_type.name) {
            doing_it_wrong("WP_Block_Type_Registry::register", &msg, "5.0.0");
            return None;
        }
        if self.is_registered(&block_type.name) {
            doing_it_wrong(
                "WP_Block_Type_Registry::register",
                &format!("Block type \"{}\" is already registered.", block_type.name),
                "5.0.0",
            );
            return None;
        }
        self.insert(block_type)
    }

    fn insert(&mut self, mut block_type: BlockType) -> Option<Arc<BlockType>> {
        if let Some(cb) = self.pending_render_callbacks.get(&block_type.name) {
            block_type.render_callback = Some(cb.clone());
        }
        if let Some(cb) = self.pending_variation_callbacks.get(&block_type.name) {
            block_type.variation_callback = Some(cb.clone());
        }
        let name = block_type.name.clone();
        let arc = Arc::new(block_type);
        self.registered_block_types.insert(name, arc.clone());
        Some(arc)
    }

    /// `WP_Block_Type_Registry::unregister( $name )`.
    pub fn unregister(&mut self, name: &str) -> Option<Arc<BlockType>> {
        match self.registered_block_types.shift_remove(name) {
            Some(bt) => Some(bt),
            None => {
                doing_it_wrong("WP_Block_Type_Registry::unregister", &format!("Block type \"{name}\" is not registered."), "5.0.0");
                None
            }
        }
    }

    /// `WP_Block_Type_Registry::get_registered( $name )`.
    pub fn get_registered(&self, name: &str) -> Option<&Arc<BlockType>> {
        self.registered_block_types.get(name)
    }

    /// `WP_Block_Type_Registry::get_all_registered()`.
    pub fn get_all_registered(&self) -> &IndexMap<String, Arc<BlockType>> {
        &self.registered_block_types
    }

    /// `WP_Block_Type_Registry::is_registered( $name )`.
    pub fn is_registered(&self, name: &str) -> bool {
        self.registered_block_types.contains_key(name)
    }

    /// Mutable access to a registered type (boot-time modification, e.g. block supports
    /// registering attributes). Clones the type if it is shared.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut BlockType> {
        self.registered_block_types.get_mut(name).map(Arc::make_mut)
    }

    /// Apply a function to every registered block type (boot time).
    pub fn for_each_mut(&mut self, mut f: impl FnMut(&mut BlockType)) {
        for bt in self.registered_block_types.values_mut() {
            f(Arc::make_mut(bt));
        }
    }

    /// Attach a render callback to a block type by name. If the type is not registered
    /// yet, the callback is attached when it is.
    pub fn attach_render_callback(&mut self, name: &str, cb: RenderCallback) {
        self.pending_render_callbacks.insert(name.to_string(), cb.clone());
        if let Some(bt) = self.registered_block_types.get_mut(name) {
            Arc::make_mut(bt).render_callback = Some(cb);
        }
    }
}

impl BlockTypeRegistry {
    /// Attach a `variation_callback` to a block type by name (now, or when it is
    /// registered). Used for core blocks whose variations WordPress builds lazily
    /// (`core/post-terms`: `block_core_post_terms_build_variations`, `core/template-part`:
    /// `build_template_part_block_variations`).
    pub fn attach_variation_callback(&mut self, name: &str, cb: VariationCallback) {
        self.pending_variation_callbacks.insert(name.to_string(), cb.clone());
        if let Some(bt) = self.registered_block_types.get_mut(name) {
            Arc::make_mut(bt).variation_callback = Some(cb);
        }
    }
}

/// Attach a `variation_callback` to a block type at boot (before or after registration).
pub fn attach_variation_callback(b: &mut AppBuilder, name: &str, cb: VariationCallback) {
    b.registry::<BlockTypeRegistry>().attach_variation_callback(name, cb);
}

/// Attach a Rust render callback to a block type at boot (works before or after the block
/// type is registered). Later crates use this for the ~90 dynamic core blocks.
pub fn attach_render_callback(b: &mut AppBuilder, name: &str, cb: RenderCallback) {
    b.registry::<BlockTypeRegistry>().attach_render_callback(name, cb);
}

/// `register_block_type( $name, $args )` at boot time.
pub fn register_block_type(b: &mut AppBuilder, name: &str, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
    let ctx = if b.hooks.has_filter("register_block_type_args", None).is_some() { Some(boot_ctx(b)) } else { None };
    b.registry::<BlockTypeRegistry>().register(ctx.as_ref(), name, args)
}

/// `unregister_block_type( $name )` at boot time.
pub fn unregister_block_type(b: &mut AppBuilder, name: &str) -> Option<Arc<BlockType>> {
    b.registry::<BlockTypeRegistry>().unregister(name)
}

/// A temporary request context built from the builder's config, database and hooks, used
/// to run filters (e.g. `block_type_metadata`) while registering at boot. Registries are
/// not available through it.
pub fn boot_ctx(b: &AppBuilder) -> Ctx {
    let mut nb = AppBuilder::new(b.cfg.clone(), b.db.clone());
    nb.hooks = b.hooks.clone();
    Ctx::cli(nb.build())
}

/// Per-request overlay of block types registered/unregistered during the request.
#[derive(Default)]
pub struct RequestBlockTypes {
    /// Types registered during this request.
    pub added: IndexMap<String, Arc<BlockType>>,
    /// Boot types unregistered during this request.
    pub removed: HashSet<String>,
    /// Boot types whose instance was modified in place during this request (PHP code that
    /// mutates the shared `WP_Block_Type`): their `added` entry keeps the boot position.
    pub replaced: HashSet<String>,
}

/// Replaces the instance of a registered block type for the rest of the request, keeping
/// its place in the registry (the effect of PHP code mutating the shared `WP_Block_Type`
/// object, e.g. `$block_type->variations = …`).
pub fn replace_block_type_for_request(ctx: &Ctx, bt: Arc<BlockType>) {
    let boot = ctx.reg::<BlockTypeRegistry>().is_some_and(|r| r.get_registered(&bt.name).is_some());
    let st = ctx.st::<RequestBlockTypes>();
    let mut o = st.borrow_mut();
    o.removed.remove(&bt.name);
    if boot && !o.added.contains_key(&bt.name) {
        o.replaced.insert(bt.name.clone());
    }
    o.added.insert(bt.name.clone(), bt);
}

/// `WP_Block_Type_Registry::get_instance()->get_registered( $name )` for a request.
pub fn get_block_type(ctx: &Ctx, name: &str) -> Option<Arc<BlockType>> {
    if let Some(over) = ctx.state.try_get::<RequestBlockTypes>() {
        let o = over.borrow();
        if let Some(bt) = o.added.get(name) {
            return Some(bt.clone());
        }
        if o.removed.contains(name) {
            return None;
        }
    }
    ctx.reg::<BlockTypeRegistry>().and_then(|r| r.get_registered(name).cloned())
}

/// `WP_Block_Type_Registry::get_instance()->is_registered( $name )` for a request.
pub fn is_block_type_registered(ctx: &Ctx, name: &str) -> bool {
    get_block_type(ctx, name).is_some()
}

/// `WP_Block_Type_Registry::get_instance()->get_all_registered()` for a request.
pub fn get_all_block_types(ctx: &Ctx) -> Vec<Arc<BlockType>> {
    let mut out: Vec<Arc<BlockType>> = Vec::new();
    let over = ctx.state.try_get::<RequestBlockTypes>();
    let o = over.as_ref().map(|o| o.borrow());
    if let Some(reg) = ctx.reg::<BlockTypeRegistry>() {
        for (name, bt) in reg.get_all_registered() {
            if let Some(o) = &o {
                if o.replaced.contains(name) {
                    if let Some(x) = o.added.get(name) {
                        out.push(x.clone());
                    }
                    continue;
                }
                if o.removed.contains(name) || o.added.contains_key(name) {
                    continue;
                }
            }
            out.push(bt.clone());
        }
    }
    if let Some(o) = &o {
        out.extend(o.added.iter().filter(|(name, _)| !o.replaced.contains(*name)).map(|(_, bt)| bt.clone()));
    }
    out
}

/// `register_block_type( $name, $args )` while handling a request.
pub fn register_block_type_at_request(ctx: &Ctx, name: &str, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
    if let Err(msg) = validate_block_type_name(name) {
        doing_it_wrong("WP_Block_Type_Registry::register", &msg, "5.0.0");
        return None;
    }
    if is_block_type_registered(ctx, name) {
        doing_it_wrong("WP_Block_Type_Registry::register", &format!("Block type \"{name}\" is already registered."), "5.0.0");
        return None;
    }
    let bt = Arc::new(BlockType::new(Some(ctx), name, args));
    let st = ctx.st::<RequestBlockTypes>();
    let mut o = st.borrow_mut();
    o.removed.remove(name);
    o.replaced.remove(name);
    o.added.insert(name.to_string(), bt.clone());
    Some(bt)
}

/// `unregister_block_type( $name )` while handling a request.
pub fn unregister_block_type_at_request(ctx: &Ctx, name: &str) -> Option<Arc<BlockType>> {
    let existing = get_block_type(ctx, name);
    let Some(bt) = existing else {
        doing_it_wrong("WP_Block_Type_Registry::unregister", &format!("Block type \"{name}\" is not registered."), "5.0.0");
        return None;
    };
    let st = ctx.st::<RequestBlockTypes>();
    let mut o = st.borrow_mut();
    let was_replaced = o.replaced.remove(name);
    if o.added.shift_remove(name).is_none() || was_replaced {
        o.removed.insert(name.to_string());
    }
    Some(bt)
}

/// `get_dynamic_block_names()`.
pub fn get_dynamic_block_names(ctx: &Ctx) -> Vec<String> {
    get_all_block_types(ctx).into_iter().filter(|bt| bt.is_dynamic()).map(|bt| bt.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_basics() {
        let mut r = BlockTypeRegistry::default();
        assert!(r.register(None, "Bad/Name", BlockTypeArgs::default()).is_none());
        assert!(r.register(None, "nonamespace", BlockTypeArgs::default()).is_none());
        assert!(r.register(None, "my/block", BlockTypeArgs::default()).is_some());
        assert!(r.register(None, "my/block", BlockTypeArgs::default()).is_none());
        r.attach_render_callback("my/later", Arc::new(|_, _, _, _| "x".into()));
        let bt = r.register(None, "my/later", BlockTypeArgs::default()).unwrap();
        assert!(bt.is_dynamic());
        assert!(r.unregister("my/block").is_some());
        assert!(!r.is_registered("my/block"));
    }
}
