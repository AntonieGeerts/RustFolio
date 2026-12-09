//! The pluggable [`ThemeBridge`] slot: the theme / media / admin-bar / avatar functions the
//! template tags need but that live in crates of the same wave (rf-theme, rf-media ...).
//! Every method has a working fallback (theme data from rf-themejson's `ThemeEnv`, theme
//! mods from the `theme_mods_{stylesheet}` option, empty media markup).

use crate::util::vs;
use rf_core::hooks::apply_filters;
use rf_core::options::get_option;
use rf_core::php::truthy;
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

/// Theme / media integration points used by the template tags.
pub trait ThemeBridge: Send + Sync {
    /// `current_theme_supports( $feature )` (with its `current_theme_supports-{$feature}`
    /// filter).
    fn current_theme_supports(&self, ctx: &Ctx, feature: &str) -> bool {
        if feature == "custom-header-uploads" {
            return truthy(&support_arg(
                &self.get_theme_support(ctx, "custom-header"),
                "uploads",
            ));
        }
        if !rf_themejson::theme_env::current_theme_supports(ctx, feature) {
            return false;
        }
        truthy(&apply_filters(
            ctx,
            &format!("current_theme_supports-{feature}"),
            json!(true),
            &[json!([]), self.get_theme_support(ctx, feature)],
        ))
    }
    /// `get_theme_support( $feature )`.
    fn get_theme_support(&self, ctx: &Ctx, feature: &str) -> Value {
        rf_themejson::theme_env::get_theme_support(ctx, feature)
    }
    /// `get_template()`.
    fn get_template(&self, ctx: &Ctx) -> String {
        rf_themejson::theme_env::get_template(ctx)
    }
    /// `get_stylesheet()`.
    fn get_stylesheet(&self, ctx: &Ctx) -> String {
        rf_themejson::theme_env::get_stylesheet(ctx)
    }
    /// `is_child_theme()`.
    fn is_child_theme(&self, ctx: &Ctx) -> bool {
        self.get_template(ctx) != self.get_stylesheet(ctx)
    }
    /// `wp_is_block_theme()`.
    fn wp_is_block_theme(&self, ctx: &Ctx) -> bool {
        rf_themejson::theme_env::wp_is_block_theme(ctx)
    }
    /// `get_theme_mod( $name, $default )` (with the `theme_mod_{$name}` filter).
    fn get_theme_mod(&self, ctx: &Ctx, name: &str, default: Value) -> Value {
        let mods = get_option(ctx, &format!("theme_mods_{}", self.get_stylesheet(ctx)));
        let v = match mods.get(name) {
            Some(v) => v.clone(),
            None => default,
        };
        apply_filters(ctx, &format!("theme_mod_{name}"), v, &[])
    }
    /// `is_admin_bar_showing()`: WordPress' logic (AJAX / JSON / embed requests never,
    /// the admin always, otherwise logged-in users with the `show_admin_bar_front` user
    /// option not set to `false`), filtered by `show_admin_bar`.
    fn is_admin_bar_showing(&self, ctx: &Ctx) -> bool {
        if rf_auth::request::wp_doing_ajax(ctx) || rf_auth::request::wp_is_json_request(ctx) {
            return false;
        }
        if crate::conditionals::is_embed(ctx) {
            return false;
        }
        if ctx.is_admin() {
            return true;
        }
        let show = if !ctx.is_user_logged_in() || ctx.req.path.ends_with("wp-login.php") {
            false
        } else {
            match rf_models::users::get_user_option(ctx, "show_admin_bar_front", 0) {
                Value::Bool(false) => true,
                v => crate::util::vs(&v) == "true",
            }
        };
        rf_core::hooks::apply_filters_bool(ctx, "show_admin_bar", show, &[])
    }
    /// `has_custom_logo()`.
    fn has_custom_logo(&self, ctx: &Ctx) -> bool {
        truthy(&self.get_theme_mod(ctx, "custom_logo", json!(false)))
    }
    /// `get_background_image()`.
    fn get_background_image(&self, ctx: &Ctx) -> String {
        let d = self.get_theme_support(ctx, "custom-background");
        let def = support_arg(&d, "default-image");
        vs(&self.get_theme_mod(ctx, "background_image", def))
    }
    /// `get_background_color()`.
    fn get_background_color(&self, ctx: &Ctx) -> String {
        let d = self.get_theme_support(ctx, "custom-background");
        let def = support_arg(&d, "default-color");
        vs(&self.get_theme_mod(ctx, "background_color", def))
    }
    /// `wp_get_attachment_image( $id, $size, $icon, $attr )` (fallback: empty).
    fn wp_get_attachment_image(
        &self,
        _ctx: &Ctx,
        _id: u64,
        _size: &str,
        _icon: bool,
        _attr: &Value,
    ) -> String {
        String::new()
    }
    /// `wp_video_shortcode( $atts )` (fallback: empty).
    fn wp_video_shortcode(&self, _ctx: &Ctx, _atts: &Value) -> String {
        String::new()
    }
    /// `wp_audio_shortcode( $atts )` (fallback: empty).
    fn wp_audio_shortcode(&self, _ctx: &Ctx, _atts: &Value) -> String {
        String::new()
    }
    /// `get_avatar( $id_or_email, $size )` (fallback: empty).
    fn get_avatar(&self, _ctx: &Ctx, _user_id: u64, _size: i64) -> String {
        String::new()
    }
    /// `get_edit_post_link( $post_id, 'display' )` (`None` = PHP `null`: no post, no post
    /// type or no `edit_post` capability; `Some("")` when the type has no edit link).
    fn get_edit_post_link(&self, ctx: &Ctx, post_id: u64) -> Option<String> {
        let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
        let action = if post.post_type == "revision" {
            ""
        } else {
            "&amp;action=edit"
        };
        let pt = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?;
        if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post.id)]) {
            return None;
        }
        let link = if post.post_type == "wp_template" || post.post_type == "wp_template_part" {
            let slug = rf_core::util::urlencode(&format!(
                "{}//{}",
                self.get_stylesheet(ctx),
                post.post_name
            ));
            rf_core::links::admin_url(
                ctx,
                &crate::util::sprintf(&pt.edit_link, &[&post.post_type, &slug]),
            )
        } else if post.post_type == "wp_navigation" {
            rf_core::links::admin_url(
                ctx,
                &crate::util::sprintf(&pt.edit_link, &[&post.id.to_string()]),
            )
        } else if !pt.edit_link.is_empty() {
            rf_core::links::admin_url(
                ctx,
                &crate::util::sprintf(
                    &format!("{}{action}", pt.edit_link),
                    &[&post.id.to_string()],
                ),
            )
        } else {
            String::new()
        };
        Some(vs(&apply_filters(
            ctx,
            "get_edit_post_link",
            json!(link),
            &[json!(post.id), json!("display")],
        )))
    }
    /// `wp_style_is( $handle, 'registered' ) && wp_enqueue_style( $handle )` (fallback: no-op).
    fn enqueue_registered_style(&self, _ctx: &Ctx, _handle: &str) {}
}

fn support_arg(support: &Value, key: &str) -> Value {
    match support {
        Value::Array(a) => a
            .first()
            .and_then(|m| m.get(key))
            .cloned()
            .unwrap_or(Value::Null),
        Value::Object(m) => m
            .get("0")
            .and_then(|m| m.get(key))
            .or_else(|| m.get(key))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// The fallback bridge.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultThemeBridge;
impl ThemeBridge for DefaultThemeBridge {}

/// Boot registry holding the active bridge.
#[derive(Clone)]
pub struct ThemeBridgeRegistry {
    pub bridge: Arc<dyn ThemeBridge>,
}

impl Default for ThemeBridgeRegistry {
    fn default() -> Self {
        ThemeBridgeRegistry {
            bridge: Arc::new(DefaultThemeBridge),
        }
    }
}

/// Install a theme bridge (boot time).
pub fn set_theme_bridge(b: &mut AppBuilder, bridge: Arc<dyn ThemeBridge>) {
    b.registry::<ThemeBridgeRegistry>().bridge = bridge;
}

/// The active bridge.
pub fn theme(ctx: &Ctx) -> Arc<dyn ThemeBridge> {
    ctx.reg::<ThemeBridgeRegistry>()
        .map(|r| r.bridge.clone())
        .unwrap_or_else(|| Arc::new(DefaultThemeBridge))
}

/// `get_theme_support( 'custom-background', 'default-color' )`-style lookup.
pub fn theme_support_arg(ctx: &Ctx, feature: &str, key: &str) -> Value {
    support_arg(&theme(ctx).get_theme_support(ctx, feature), key)
}

/// `current_theme_supports( $feature, $type )` for the features whose registration lists
/// sub-types (`html5`, `post-formats`, `post-thumbnails`): whether `type_` is in the
/// registered list (`post-thumbnails` registered without a list supports every type).
pub fn current_theme_supports_type(ctx: &Ctx, feature: &str, type_: &str) -> bool {
    let b = theme(ctx);
    if !b.current_theme_supports(ctx, feature) {
        return false;
    }
    let support = b.get_theme_support(ctx, feature);
    if feature == "post-thumbnails" && support == Value::Bool(true) {
        return true;
    }
    let list = match &support {
        Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
        Value::Object(m) => m.get("0").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    crate::util::arr(&list)
        .iter()
        .any(|v| v.as_str() == Some(type_))
}
