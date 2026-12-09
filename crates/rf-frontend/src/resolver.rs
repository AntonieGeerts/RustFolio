//! rf-query's [`TemplateResolver`] for the active theme: `locate_template()` (stylesheet
//! directory, template directory for child themes, `wp-includes/theme-compat`),
//! `_wp_is_template_path_allowed()` and `locate_block_template()` (rf-theme).

use rf_core::{Ctx, Response, Value};
use rf_query::template::TemplateResolver;
use rf_theme::template_loader::LocatedTemplate;
use std::path::{Path, PathBuf};

/// The template resolver installed by [`crate::register`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ThemeTemplateResolver;

impl TemplateResolver for ThemeTemplateResolver {
    fn locate_template(&self, ctx: &Ctx, template_names: &[String]) -> String {
        locate_template(ctx, template_names)
    }

    fn locate_block_template(
        &self,
        ctx: &Ctx,
        template: &str,
        type_: &str,
        templates: &[String],
    ) -> String {
        locate_block_template(ctx, template, type_, templates)
    }

    fn render_template(&self, ctx: &Ctx, path: &str, _args: &Value) {
        match crate::slots(ctx).render_classic_template {
            Some(f) => f(ctx, path),
            None => tracing::warn!(
                "template {path} cannot be rendered (PHP templates are not supported)"
            ),
        }
    }
}

/// `ABSPATH . WPINC` as a path string (no trailing slash).
pub fn wpinc_dir(ctx: &Ctx) -> String {
    ctx.cfg()
        .web_root
        .join("wp-includes")
        .to_string_lossy()
        .into_owned()
}

/// `ABSPATH . WPINC . '/template-canvas.php'`.
pub fn template_canvas_path(ctx: &Ctx) -> String {
    format!("{}/template-canvas.php", wpinc_dir(ctx))
}

/// `locate_template( $template_names )` (without `$load`): the first existing file in the
/// stylesheet directory, the template directory (child themes) or `wp-includes/theme-compat`,
/// that `_wp_is_template_path_allowed()`.
pub fn locate_template(ctx: &Ctx, template_names: &[String]) -> String {
    let stylesheet_path = rf_theme::dirs::get_stylesheet_directory(ctx);
    let template_path = rf_theme::dirs::get_template_directory(ctx);
    let is_child_theme = rf_theme::dirs::is_child_theme(ctx);
    let compat = format!("{}/theme-compat", wpinc_dir(ctx));
    for name in template_names {
        if name.is_empty() {
            continue;
        }
        let candidate = if Path::new(&format!("{stylesheet_path}/{name}")).exists() {
            format!("{stylesheet_path}/{name}")
        } else if is_child_theme && Path::new(&format!("{template_path}/{name}")).exists() {
            format!("{template_path}/{name}")
        } else if Path::new(&format!("{compat}/{name}")).exists() {
            format!("{compat}/{name}")
        } else {
            continue;
        };
        if _wp_is_template_path_allowed(ctx, &candidate) {
            return candidate;
        }
    }
    String::new()
}

/// `wp_normalize_path()`.
fn wp_normalize_path(path: &str) -> String {
    let mut p = path.replace('\\', "/");
    // Collapse repeated slashes (keeping a leading `//` for network shares).
    let lead = if p.starts_with("//") { "/" } else { "" };
    while p.contains("//") {
        p = p.replace("//", "/");
    }
    let mut p = format!("{lead}{p}");
    // Windows drive letter: uppercase.
    if p.as_bytes().get(1) == Some(&b':') {
        let first = p[..1].to_ascii_uppercase();
        p.replace_range(..1, &first);
    }
    p
}

fn trailingslashit(s: &str) -> String {
    format!("{}/", s.trim_end_matches(['/', '\\']))
}

/// `_wp_is_template_path_allowed( $path )`.
pub fn _wp_is_template_path_allowed(ctx: &Ctx, path: &str) -> bool {
    static DOTDOT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?:^|/)\.\.[. ]*(?:/|$)").expect("regex")
    });
    // A file path that exists and does not contain `..` is allowed.
    if !DOTDOT.is_match(&wp_normalize_path(path)) {
        return true;
    }
    let Ok(real_path) = std::fs::canonicalize(path) else {
        return false;
    };
    let real_path = trailingslashit(&wp_normalize_path(&real_path.to_string_lossy()));
    let stylesheet_path = rf_theme::dirs::get_stylesheet_directory(ctx);
    let template_path = rf_theme::dirs::get_template_directory(ctx);
    let mut directories: Vec<PathBuf> = vec![
        PathBuf::from(&stylesheet_path),
        PathBuf::from(&template_path),
        PathBuf::from(format!("{}/theme-compat", wpinc_dir(ctx))),
    ];
    // If a theme is in a subdirectory, accept templates from its direct parent directory.
    if rf_theme::dirs::get_stylesheet(ctx).contains('/')
        && let Some(p) = Path::new(&stylesheet_path).parent()
    {
        directories.push(p.to_path_buf());
    }
    if rf_theme::dirs::get_template(ctx).contains('/')
        && let Some(p) = Path::new(&template_path).parent()
    {
        directories.push(p.to_path_buf());
    }
    directories.iter().any(|d| match std::fs::canonicalize(d) {
        Ok(real_dir) => real_path.starts_with(&trailingslashit(&wp_normalize_path(
            &real_dir.to_string_lossy(),
        ))),
        Err(_) => false,
    })
}

/// `locate_block_template( $template, $type, $templates )` (rf-theme), returning the path PHP
/// returns: the template itself, `''`, or `ABSPATH . WPINC . '/template-canvas.php'`.
/// `_wp-find-template` requests end with `wp_send_json()` (an exit).
pub fn locate_block_template(
    ctx: &Ctx,
    template: &str,
    type_: &str,
    templates: &[String],
) -> String {
    match rf_theme::template_loader::locate_block_template(ctx, template, type_, templates) {
        LocatedTemplate::Php(p) => p,
        LocatedTemplate::Canvas => template_canvas_path(ctx),
        LocatedTemplate::FindTemplateJson(v) => {
            match rf_core::http_api::wp_send_json(ctx, &v, None) {
                rf_core::RfError::Halt(r) => ctx.exit(Some(*r)),
                _ => ctx.exit(Some(Response::json(&v))),
            }
            String::new()
        }
    }
}
