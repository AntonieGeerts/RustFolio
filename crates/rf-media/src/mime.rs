//! Mime / extension helpers from wp-includes/functions.php that media code needs.
//! The tables themselves live in `rf_models::posts::counts` and are re-exported.

pub use rf_models::posts::counts::{get_allowed_mime_types, wp_check_filetype, wp_ext2type, wp_get_ext_types, wp_get_mime_types};
pub use crate::imagesize::{wp_get_image_mime, wp_is_heic_image_mime_type};
use rf_core::Ctx;

/// `wp_get_default_extension_for_mime_type( $mime_type )` — `None` for `false`.
pub fn wp_get_default_extension_for_mime_type(ctx: &Ctx, mime_type: &str) -> Option<String> {
    let mimes = wp_get_mime_types(ctx);
    let key = mimes.iter().find(|(_, m)| m.as_str() == mime_type).map(|(k, _)| k.clone()).unwrap_or_default();
    let first = key.split('|').next().unwrap_or("").to_string();
    if first.is_empty() || first == "0" { None } else { Some(first) }
}
