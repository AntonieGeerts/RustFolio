//! `core/navigation-overlay-close` (wp-includes/blocks/navigation-overlay-close.php).

use crate::util::*;
use rf_blocks::Block;
use rf_core::{Ctx, Value};

/// `render_block_core_navigation_overlay_close( $attributes )`.
pub fn render_block_core_navigation_overlay_close(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let text = if empty(&attributes, "text") { t(ctx, "Close") } else { s(&attributes, "text") };
    let display_mode = if empty(&attributes, "displayMode") { "icon".to_string() } else { s(&attributes, "displayMode") };
    let show_icon = display_mode == "both" || display_mode == "icon";
    let show_text = display_mode == "both" || display_mode == "text";
    let mut button_text = String::new();
    if show_icon {
        button_text.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M13 11.8l6.1-6.3-1.1-1-6.1 6.2-6.1-6.2-1.1 1 6.1 6.3-6.5 6.7 1.1 1 6.5-6.6 6.5 6.6 1.1-1z\" /></svg>");
    }
    if show_text {
        button_text.push_str(&format!("<span class=\"wp-block-navigation-overlay-close__text\">{}</span>", kses_post(ctx, &text)));
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    let label = if !show_text { format!("aria-label=\"{}\"", t(ctx, "Close")) } else { String::new() };
    format!("<button {wrapper_attributes} type=\"button\" {label} >{button_text}</button>")
}
