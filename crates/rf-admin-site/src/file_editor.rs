//! `wp-admin/plugin-editor.php`, `wp-admin/theme-editor.php`, the `edit-theme-plugin-file`
//! Ajax action and their helpers (wp-admin/includes/file.php, misc.php, plugin.php).
//!
//! `DISALLOW_FILE_EDIT` (and `DISALLOW_FILE_MODS`) map `edit_plugins` / `edit_themes` to
//! `do_not_allow`, so the admin bootstrap's menu check answers 403 "Sorry, you are not allowed
//! to access this page." exactly like PHP.
//!
//! Saving a file is ported (`wp_edit_theme_plugin_file()`); the PHP fatal-error scrape that
//! WordPress performs after editing an *active* PHP file cannot run (RustFolio never executes
//! PHP, so the loopback never carries a scrape result): such edits are reverted with
//! WordPress' `loopback_request_failed` error, which is what PHP itself answers when the
//! loopback response carries no scrape markers.

use crate::code_editor::{json_hex_tag_unescaped_slashes, wp_enqueue_code_editor};
use crate::plugin_api::{ds, get_plugin_data, get_plugins, plugin_basename, plugin_dir};
use crate::php_tokens::{Tok, token_get_all};
use crate::util::*;
use indexmap::IndexMap;
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, submit_button, wp_admin_notice};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Response, RfResult, Value, WpError};
use serde_json::json;
use std::rc::Rc;

const DEFAULT_EDITABLE: &[&str] = &[
    "bash", "conf", "css", "diff", "htm", "html", "http", "inc", "include", "js", "mjs", "json", "jsx", "less", "md", "patch", "php", "php3", "php4", "php5", "php7", "phps",
    "phtml", "sass", "scss", "sh", "sql", "svg", "text", "txt", "xml", "yaml", "yml",
];

fn strs(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(vs).collect(),
        Value::Object(o) => o.values().map(vs).collect(),
        Value::Null => Vec::new(),
        other => vec![vs(other)],
    }
}

/// `wp_get_plugin_file_editable_extensions( $plugin )`.
pub fn wp_get_plugin_file_editable_extensions(ctx: &Ctx, plugin: &str) -> Vec<String> {
    strs(&apply_filters(ctx, "editable_extensions", json!(DEFAULT_EDITABLE), &[json!(plugin)]))
}

/// `wp_get_theme_file_editable_extensions( $theme )`.
pub fn wp_get_theme_file_editable_extensions(ctx: &Ctx, stylesheet: &str) -> Vec<String> {
    let mut types = strs(&apply_filters(ctx, "wp_theme_editor_filetypes", json!(DEFAULT_EDITABLE), &[json!(stylesheet)]));
    types.extend(DEFAULT_EDITABLE.iter().map(|s| s.to_string()));
    let mut seen = std::collections::HashSet::new();
    types.retain(|t| seen.insert(t.clone()));
    types
}

/// `validate_file_to_edit( $file, $allowed_files )`: the file, `None` for code 2.
fn validate_file_to_edit(ctx: &Ctx, file: &str, allowed: &[String]) -> RfResult<Option<String>> {
    match validate_file(file, allowed) {
        0 => Ok(Some(file.to_string())),
        1 | 3 => Err(die(ctx, &__(ctx, "Sorry, that file cannot be edited."))),
        _ => Ok(None),
    }
}

/// `list_files( $folder, $levels, $exclusions )` (directory read order, like PHP's `readdir()`).
pub fn list_files(folder: &str, levels: i64, exclusions: &[String]) -> Option<Vec<String>> {
    if folder.is_empty() || levels == 0 {
        return None;
    }
    let folder = format!("{}/", folder.trim_end_matches(['/', '\\']));
    let mut files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&folder) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || exclusions.contains(&name) {
                continue;
            }
            let path = format!("{folder}{name}");
            if std::path::Path::new(&path).is_dir() {
                match list_files(&path, levels - 1, &[]) {
                    Some(f) if !f.is_empty() => files.extend(f),
                    _ => files.push(format!("{path}/")),
                }
            } else {
                files.push(path);
            }
        }
    }
    Some(files)
}

/// `get_plugin_files( $plugin )`.
pub fn get_plugin_files(ctx: &Ctx, plugin: &str) -> Vec<String> {
    let pdir = plugin_dir(ctx);
    let plugin_file = format!("{pdir}/{plugin}");
    let dir = crate::plugin_api::dirname(&plugin_file);
    let mut files = vec![plugin_basename(ctx, &plugin_file)];
    if std::path::Path::new(&dir).is_dir() && dir != pdir {
        let exclusions = strs(&apply_filters(ctx, "plugin_files_exclusions", json!(["CVS", "node_modules", "vendor", "bower_components"]), &[]));
        for f in list_files(&dir, 100, &exclusions).unwrap_or_default() {
            let b = plugin_basename(ctx, &f);
            if !files.contains(&b) {
                files.push(b);
            }
        }
    }
    files
}

/// `preg_match( '/\.([^.]+)$/', $path )`.
fn dot_extension(path: &str) -> Option<&str> {
    let i = path.rfind('.')?;
    let ext = &path[i + 1..];
    (!ext.is_empty()).then_some(ext)
}

fn is_file(p: &str) -> bool {
    std::path::Path::new(p).is_file()
}

/// PHP `is_writable()` for an existing file.
fn is_writable(p: &str) -> bool {
    std::fs::OpenOptions::new().write(true).open(p).is_ok()
}

/// `update_recently_edited( $file )`.
pub fn update_recently_edited(ctx: &Ctx, file: &str) -> RfResult<()> {
    let old = rf_core::options::get_option(ctx, "recently_edited");
    let oldfiles: Vec<Value> = match old {
        Value::Array(a) => a,
        Value::Object(o) => o.into_iter().map(|(_, v)| v).collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let new = if oldfiles.is_empty() {
        json!([file])
    } else {
        let mut list: Vec<Value> = oldfiles.into_iter().rev().collect();
        list.push(json!(file));
        list.reverse();
        let mut seen = std::collections::HashSet::new();
        let mut entries: Vec<(usize, Value)> = list.into_iter().enumerate().filter(|(_, v)| seen.insert(vs(v))).collect();
        if entries.len() > 5 {
            entries.pop();
        }
        if entries.iter().enumerate().all(|(i, (k, _))| i == *k) {
            Value::Array(entries.into_iter().map(|(_, v)| v).collect())
        } else {
            Value::Object(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
        }
    };
    rf_core::options::update_option(ctx, "recently_edited", new, None)?;
    Ok(())
}

/// `wp_doc_link_parse( $content )`.
pub fn wp_doc_link_parse(ctx: &Ctx, content: &str) -> Vec<String> {
    if content.is_empty() {
        return Vec::new();
    }
    let tokens = token_get_all(content);
    let count = tokens.len();
    let mut functions: Vec<String> = Vec::new();
    let mut ignore: Vec<String> = Vec::new();
    let mut t = 0usize;
    while t + 2 < count {
        if let Tok::Str(name) = &tokens[t]
            && (tokens[t + 1] == Tok::Char('(') || tokens[t + 2] == Tok::Char('('))
        {
            let decl = t >= 2 && tokens[t - 2].text().is_some_and(|s| s == "function" || s == "class");
            let method = t >= 2 && tokens[t - 1] == Tok::ObjectOp;
            if decl || method {
                ignore.push(name.clone());
            }
            functions.push(name.clone());
        }
        t += 1;
    }
    functions.sort();
    functions.dedup();
    let ignore = strs(&apply_filters(ctx, "documentation_ignore_functions", json!(ignore), &[]));
    functions.into_iter().filter(|f| !ignore.contains(f)).collect()
}

/// `wp_print_file_editor_templates()`.
pub fn wp_print_file_editor_templates(ctx: &Ctx) {
    e(ctx, "\t<script type=\"text/html\" id=\"tmpl-wp-file-editor-notice\">\n\t\t<div class=\"notice inline notice-{{ data.type || 'info' }} {{ data.alt ? 'notice-alt' : '' }} {{ data.dismissible ? 'is-dismissible' : '' }} {{ data.classes || '' }}\">\n\t\t\t<# if ( 'php_error' === data.code ) { #>\n\t\t\t\t<p>\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "Your PHP code changes were not applied due to an error on line %1$s of file %2$s. Please fix and try saving again."), &["{{ data.line }}", "{{ data.file }}"]);
    e(ctx, "\t\t\t\t</p>\n\t\t\t\t<pre>{{ data.message }}</pre>\n\t\t\t<# } else if ( 'file_not_writable' === data.code ) { #>\n\t\t\t\t<p>\n\t\t\t\t\t");
    print_file_permissions_hint(ctx);
    e(ctx, "\t\t\t\t</p>\n\t\t\t<# } else { #>\n\t\t\t\t<p>{{ data.message || data.code }}</p>\n\n\t\t\t\t<# if ( 'lint_errors' === data.code ) { #>\n\t\t\t\t\t<p>\n\t\t\t\t\t\t<# var elementId = 'el-' + String( Math.random() ); #>\n\t\t\t\t\t\t<input id=\"{{ elementId }}\"  type=\"checkbox\">\n\t\t\t\t\t\t<label for=\"{{ elementId }}\">");
    e(ctx, &__(ctx, "Update anyway, even though it might break your site?"));
    e(ctx, "</label>\n\t\t\t\t\t</p>\n\t\t\t\t<# } #>\n\t\t\t<# } #>\n\t\t\t<# if ( data.dismissible ) { #>\n\t\t\t\t<button type=\"button\" class=\"notice-dismiss\"><span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Dismiss"));
    e(ctx, "\t\t\t\t</span></button>\n\t\t\t<# } #>\n\t\t</div>\n\t</script>\n\t");
}

fn print_file_permissions_hint(ctx: &Ctx) {
    printf(
        ctx,
        &__(ctx, "You need to make this file writable before you can save your changes. See <a href=\"%s\">Changing File Permissions</a> for more information."),
        &[&__(ctx, "https://developer.wordpress.org/advanced-administration/server/file-permissions/")],
    );
}

/// A file tree: name → file path or sub-tree (insertion ordered, like PHP arrays).
#[derive(Debug, Clone)]
pub enum TreeNode {
    File(String),
    Dir(IndexMap<String, TreeNode>),
}

fn tree_insert(tree: &mut IndexMap<String, TreeNode>, parts: &[&str], value: &str) {
    let Some((first, rest)) = parts.split_first() else { return };
    if rest.is_empty() {
        tree.insert(first.to_string(), TreeNode::File(value.to_string()));
        return;
    }
    let entry = tree.entry(first.to_string()).or_insert_with(|| TreeNode::Dir(IndexMap::new()));
    if let TreeNode::File(_) = entry {
        *entry = TreeNode::Dir(IndexMap::new());
    }
    if let TreeNode::Dir(d) = entry {
        tree_insert(d, rest, value);
    }
}

/// `wp_make_theme_file_tree( $allowed_files )`.
pub fn wp_make_theme_file_tree<'a>(names: impl Iterator<Item = &'a String>) -> IndexMap<String, TreeNode> {
    let mut tree = IndexMap::new();
    for name in names {
        let parts: Vec<&str> = name.split('/').collect();
        tree_insert(&mut tree, &parts, name);
    }
    tree
}

/// `wp_make_plugin_file_tree( $plugin_editable_files )`.
pub fn wp_make_plugin_file_tree(files: &[String]) -> IndexMap<String, TreeNode> {
    let mut tree = IndexMap::new();
    for f in files {
        let stripped = match f.find('/') {
            Some(i) if i > 0 => &f[i + 1..],
            _ => f.as_str(),
        };
        let parts: Vec<&str> = stripped.split('/').collect();
        tree_insert(&mut tree, &parts, f);
    }
    tree
}

fn print_folder(ctx: &Ctx, label: &str, level: usize, size: usize, index: usize, children: impl FnOnce()) {
    e(ctx, "\t\t\t<li role=\"treeitem\" aria-expanded=\"true\" tabindex=\"-1\"\n\t\t\t\taria-level=\"");
    e(ctx, &format!("{level}\"\n\t\t\t\taria-setsize=\"{size}\"\n\t\t\t\taria-posinset=\"{index}\">\n\t\t\t\t<span class=\"folder-label\">"));
    e(ctx, &esc_html(ctx, label));
    e(ctx, " <span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "folder"));
    e(ctx, "\t\t\t\t</span><span aria-hidden=\"true\" class=\"icon\"></span></span>\n\t\t\t\t<ul role=\"group\" class=\"tree-folder\">");
    children();
    e(ctx, "</ul>\n\t\t\t</li>\n\t\t\t");
}

fn print_file_item(ctx: &Ctx, current: bool, url: &str, level: usize, size: usize, index: usize, inner: &str) {
    e(ctx, "\t\t<li role=\"none\" class=\"");
    e(ctx, if current { "current-file" } else { "" });
    e(ctx, "\">\n\t\t\t<a role=\"treeitem\" tabindex=\"");
    e(ctx, if current { "0" } else { "-1" });
    e(ctx, "\"\n\t\t\t\thref=\"");
    e(ctx, &esc_url(ctx, url));
    e(ctx, &format!("\"\n\t\t\t\taria-level=\"{level}\"\n\t\t\t\taria-setsize=\"{size}\"\n\t\t\t\taria-posinset=\"{index}\">\n\t\t\t\t"));
    if current {
        e(ctx, &format!("<span class=\"notice notice-info\">{inner}</span>"));
    } else {
        e(ctx, inner);
    }
    e(ctx, "\t\t\t</a>\n\t\t</li>\n\t\t");
}

/// The theme editor's state used by the tree printer and `get_file_description()`.
struct ThemeTreeCtx<'a> {
    relative_file: &'a str,
    stylesheet: &'a str,
    allowed_files: &'a IndexMap<String, Option<String>>,
}

/// `wp_print_theme_file_tree()` (the swapped size/index arguments of the file branch included).
fn wp_print_theme_file_tree(ctx: &Ctx, tc: &ThemeTreeCtx, tree: &IndexMap<String, TreeNode>, level: usize) {
    let size = tree.len();
    for (i, (label, node)) in tree.iter().enumerate() {
        let index = i + 1;
        match node {
            TreeNode::File(filename) => {
                let url = rf_core::util::add_query_arg(
                    &[("file", Some(&rawurlencode(filename))), ("theme", Some(&rawurlencode(tc.stylesheet)))],
                    &self_admin_url(ctx, "theme-editor.php"),
                );
                let mut desc = esc_html(ctx, &get_file_description(ctx, filename, tc.allowed_files));
                let base = filename.rsplit('/').next().unwrap_or(filename);
                if desc != *filename && base != desc {
                    desc.push_str(&format!("<br /><span class=\"nonessential\">({})</span>", esc_html(ctx, filename)));
                }
                print_file_item(ctx, tc.relative_file == filename, &url, level, index, size, &desc);
            }
            TreeNode::Dir(d) => print_folder(ctx, label, level, size, index, || wp_print_theme_file_tree(ctx, tc, d, level + 1)),
        }
    }
}

/// `wp_print_plugin_file_tree()`.
fn wp_print_plugin_file_tree(ctx: &Ctx, file: &str, plugin: &str, tree: &IndexMap<String, TreeNode>, level: usize) {
    let size = tree.len();
    for (i, (label, node)) in tree.iter().enumerate() {
        let index = i + 1;
        match node {
            TreeNode::File(path) => {
                let url = rf_core::util::add_query_arg(
                    &[("file", Some(&rawurlencode(path))), ("plugin", Some(&rawurlencode(plugin)))],
                    &self_admin_url(ctx, "plugin-editor.php"),
                );
                print_file_item(ctx, file == path, &url, level, index, size, &esc_html(ctx, label));
            }
            TreeNode::Dir(d) => print_folder(ctx, label, level, size, index, || wp_print_plugin_file_tree(ctx, file, plugin, d, level + 1)),
        }
    }
}

/// PHP `rawurlencode()`.
fn rawurlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `$wp_file_descriptions`.
fn file_descriptions(ctx: &Ctx, base: &str) -> Option<String> {
    let s = match base {
        "functions.php" => "Theme Functions",
        "header.php" => "Theme Header",
        "footer.php" => "Theme Footer",
        "sidebar.php" => "Sidebar",
        "comments.php" => "Comments",
        "searchform.php" => "Search Form",
        "404.php" => "404 Template",
        "link.php" => "Links Template",
        "theme.json" => "Theme Styles & Block Settings",
        "index.php" => "Main Index Template",
        "archive.php" => "Archives",
        "author.php" => "Author Template",
        "taxonomy.php" => "Taxonomy Template",
        "category.php" => "Category Template",
        "tag.php" => "Tag Template",
        "home.php" => "Posts Page",
        "search.php" => "Search Results",
        "date.php" => "Date Template",
        "singular.php" => "Singular Template",
        "single.php" => "Single Post",
        "page.php" => "Single Page",
        "front-page.php" => "Homepage",
        "privacy-policy.php" => "Privacy Policy Page",
        "attachment.php" => "Attachment Template",
        "image.php" => "Image Attachment Template",
        "video.php" => "Video Attachment Template",
        "audio.php" => "Audio Attachment Template",
        "application.php" => "Application Attachment Template",
        "embed.php" => "Embed Template",
        "embed-404.php" => "Embed 404 Template",
        "embed-content.php" => "Embed Content Template",
        "header-embed.php" => "Embed Header Template",
        "footer-embed.php" => "Embed Footer Template",
        "style.css" => "Stylesheet",
        "editor-style.css" => "Visual Editor Stylesheet",
        "editor-style-rtl.css" => "Visual Editor RTL Stylesheet",
        "rtl.css" => "RTL Stylesheet",
        "my-hacks.php" => "my-hacks.php (legacy hacks support)",
        ".htaccess" => ".htaccess (for rewrite rules )",
        "wp-layout.css" => "Stylesheet",
        "wp-comments.php" => "Comments Template",
        "wp-comments-popup.php" => "Popup Comments Template",
        "comments-popup.php" => "Popup Comments",
        _ => return None,
    };
    Some(__(ctx, s))
}

/// `get_file_description( $file )` (with the theme editor's `$allowed_files`).
fn get_file_description(ctx: &Ctx, file: &str, allowed: &IndexMap<String, Option<String>>) -> String {
    let base = file.rsplit('/').next().unwrap_or(file);
    let dirname = crate::plugin_api::dirname(file);
    let path = allowed.get(file).cloned().flatten().unwrap_or_default();
    if dirname == "."
        && let Some(d) = file_descriptions(ctx, base)
    {
        return d;
    }
    if !path.is_empty() && is_file(&path) {
        let data = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).into_owned();
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?mi)Template Name:(.*)$").unwrap());
        if let Some(c) = RE.captures(&data) {
            let name = c[1].trim_end_matches('\r');
            static CLEAN: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?s)\s*(?:\*/|\?>).*").unwrap());
            let cleaned = CLEAN.replace(name, "").trim().to_string();
            return sprintf(&__(ctx, "%s Page Template"), &[&cleaned]);
        }
    }
    base.trim().to_string()
}

/// The request args of `wp_edit_theme_plugin_file( wp_unslash( $_POST ) )`.
fn post_args(ctx: &Ctx) -> Value {
    let mut m = serde_json::Map::new();
    for k in ["file", "newcontent", "nonce", "plugin", "theme"] {
        if let Some(v) = post(ctx, k) {
            m.insert(k.into(), json!(v));
        }
    }
    Value::Object(m)
}

fn arg(args: &Value, k: &str) -> String {
    args.get(k).map(vs).unwrap_or_default()
}

fn php_empty(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// The theme editor's `$allowed_files` for a theme: relative path → absolute path
/// (`style.css` may be `None` when the theme has none). `union` selects the screen's `+=`
/// (first key wins) over `wp_edit_theme_plugin_file()`'s `array_merge()` (last value wins).
fn theme_allowed_files(ctx: &Ctx, theme: &rf_theme::theme::WpTheme, types: &[String], union: bool) -> IndexMap<String, Option<String>> {
    let mut allowed: IndexMap<String, Option<String>> = IndexMap::new();
    let add = |allowed: &mut IndexMap<String, Option<String>>, files: IndexMap<String, String>| {
        for (k, v) in files {
            if union {
                allowed.entry(k).or_insert(Some(v));
            } else {
                allowed.insert(k, Some(v));
            }
        }
    };
    for ty in types {
        if ty == "css" {
            let style_files = theme.get_files(ctx, &["css"], -1, false);
            allowed.insert("style.css".into(), style_files.get("style.css").cloned());
            add(&mut allowed, style_files);
        } else {
            let files = theme.get_files(ctx, &[ty.as_str()], -1, false);
            add(&mut allowed, files);
        }
    }
    allowed
}

/// `wp_edit_theme_plugin_file( $args )`.
pub fn wp_edit_theme_plugin_file(ctx: &Ctx, args: &Value) -> RfResult<Result<(), WpError>> {
    let file = arg(args, "file");
    if php_empty(&file) {
        return Ok(Err(WpError::new("missing_file", "")));
    }
    if validate_file(&file, &[]) != 0 {
        return Ok(Err(WpError::new("bad_file", "")));
    }
    if args.get("newcontent").is_none() {
        return Ok(Err(WpError::new("missing_content", "")));
    }
    if args.get("nonce").is_none() {
        return Ok(Err(WpError::new("missing_nonce", "")));
    }
    let content = arg(args, "newcontent");
    let nonce = arg(args, "nonce");
    let plugin = arg(args, "plugin");
    let stylesheet = arg(args, "theme");
    let real_file;
    let editable;
    let is_active;
    let mut theme: Option<Rc<rf_theme::theme::WpTheme>> = None;
    if !php_empty(&plugin) {
        if !can(ctx, "edit_plugins") {
            return Ok(Err(WpError::new("unauthorized", __(ctx, "Sorry, you are not allowed to edit plugins for this site."))));
        }
        if rf_auth::nonces::wp_verify_nonce(ctx, &nonce, &format!("edit-plugin_{file}")).is_none() {
            return Ok(Err(WpError::new("nonce_failure", "")));
        }
        if !get_plugins(ctx, "").contains_key(&plugin) {
            return Ok(Err(WpError::new("invalid_plugin", "")));
        }
        if validate_file(&file, &get_plugin_files(ctx, &plugin)) != 0 {
            return Ok(Err(WpError::new("bad_plugin_file_path", __(ctx, "Sorry, that file cannot be edited."))));
        }
        editable = wp_get_plugin_file_editable_extensions(ctx, &plugin);
        real_file = format!("{}/{file}", plugin_dir(ctx));
        is_active = crate::plugin_api::active_plugins(ctx).contains(&plugin);
    } else if !php_empty(&stylesheet) {
        if validate_file(&stylesheet, &[]) != 0 {
            return Ok(Err(WpError::new("bad_theme_path", "")));
        }
        if !can(ctx, "edit_themes") {
            return Ok(Err(WpError::new("unauthorized", __(ctx, "Sorry, you are not allowed to edit templates for this site."))));
        }
        let th = rf_theme::themes::wp_get_theme(ctx, &stylesheet, "");
        if !th.exists() {
            return Ok(Err(WpError::new("non_existent_theme", __(ctx, "The requested theme does not exist."))));
        }
        if rf_auth::nonces::wp_verify_nonce(ctx, &nonce, &format!("edit-theme_{stylesheet}_{file}")).is_none() {
            return Ok(Err(WpError::new("nonce_failure", "")));
        }
        if let Some(err) = th.errors()
            && err.get_error_code() == "theme_no_stylesheet"
        {
            return Ok(Err(WpError::new("theme_no_stylesheet", format!("{} {}", __(ctx, "The requested theme does not exist."), err.get_error_message()))));
        }
        editable = wp_get_theme_file_editable_extensions(ctx, &stylesheet);
        let allowed = theme_allowed_files(ctx, &th, &editable, false);
        let keys: Vec<String> = allowed.keys().cloned().collect();
        if validate_file(&file, &keys) != 0 {
            return Ok(Err(WpError::new("disallowed_theme_file", __(ctx, "Sorry, that file cannot be edited."))));
        }
        real_file = format!("{}/{file}", th.get_stylesheet_directory());
        is_active = rf_theme::dirs::get_stylesheet(ctx) == stylesheet || rf_theme::dirs::get_template(ctx) == stylesheet;
        theme = Some(th);
    } else {
        return Ok(Err(WpError::new("missing_theme_or_plugin", "")));
    }
    if !is_file(&real_file) {
        return Ok(Err(WpError::new("file_does_not_exist", __(ctx, "File does not exist! Please double check the name and try again."))));
    }
    let mut extension = None;
    if let Some(ext) = dot_extension(&real_file) {
        let ext = ext.to_lowercase();
        if !editable.contains(&ext) {
            return Ok(Err(WpError::new("illegal_file_type", __(ctx, "Files of this type are not editable."))));
        }
        extension = Some(ext);
    }
    let previous = std::fs::read(&real_file).unwrap_or_default();
    if !is_writable(&real_file) {
        return Ok(Err(WpError::new("file_not_writable", "")));
    }
    if std::fs::write(&real_file, content.as_bytes()).is_err() {
        return Ok(Err(WpError::new("unable_to_write", __(ctx, "Unable to write to file."))));
    }
    if is_active && extension.as_deref() == Some("php") {
        // The loopback scrape cannot report a result (no PHP runs): revert.
        let _ = std::fs::write(&real_file, &previous);
        let message = __(
            ctx,
            "Unable to communicate back with site to check for fatal errors, so the PHP change was reverted. You will need to upload your PHP file change by some other means, such as by using SFTP.",
        );
        return Ok(Err(WpError::with_data("php_error", &message, json!({"code": "loopback_request_failed"}))));
    }
    if let Some(th) = theme {
        th.cache_delete(ctx);
    }
    Ok(Ok(()))
}

/// `wp_ajax_edit_theme_plugin_file()`.
pub fn wp_ajax_edit_theme_plugin_file(ctx: &Ctx) -> RfResult<()> {
    let args = post_args(ctx);
    match wp_edit_theme_plugin_file(ctx, &args)? {
        Err(err) => {
            let mut m = serde_json::Map::new();
            m.insert("code".into(), json!(err.get_error_code()));
            m.insert("message".into(), json!(err.get_error_message()));
            if let Some(Value::Object(d)) = err.get_error_data(None) {
                for (k, v) in d {
                    m.insert(k.clone(), v.clone());
                }
            }
            Err(rf_admin::ajax::wp_send_json_error(ctx, Some(Value::Object(m)), None))
        }
        Ok(()) => Err(rf_admin::ajax::wp_send_json_success(ctx, Some(json!({"message": __(ctx, "File edited successfully.")})), None)),
    }
}

fn keyboard_help(ctx: &Ctx) -> String {
    format!(
        "<p id=\"editor-keyboard-trap-help-1\">{}</p><ul><li id=\"editor-keyboard-trap-help-2\">{}</li><li id=\"editor-keyboard-trap-help-3\">{}</li><li id=\"editor-keyboard-trap-help-4\">{}</li></ul>",
        __(ctx, "When using a keyboard to navigate:"),
        __(ctx, "In the editing area, the Tab key enters a tab character."),
        __(ctx, "To move away from this area, press the Esc key followed by the Tab key."),
        __(ctx, "Screen reader users: when in forms mode, you may need to press the Esc key twice.")
    )
}

fn enqueue_editor(ctx: &Ctx, file: &str, which: &str) {
    let settings = json!({"codeEditor": wp_enqueue_code_editor(ctx, &json!({"file": file}))});
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-theme-plugin-editor");
    rf_assets::scripts::wp_add_inline_script(
        ctx,
        "wp-theme-plugin-editor",
        &format!("jQuery( function( $ ) {{ wp.themePluginEditor.init( $( \"#template\" ), {} ); }} )", json_hex_tag_unescaped_slashes(&settings)),
        "after",
    );
    rf_assets::scripts::wp_add_inline_script(ctx, "wp-theme-plugin-editor", &format!("wp.themePluginEditor.themeOrPlugin = \"{which}\";"), "after");
}

fn docs_select(ctx: &Ctx, functions: &[String]) -> String {
    let mut s = String::from("<select name=\"docs-list\" id=\"docs-list\">");
    s.push_str(&format!("<option value=\"\">{}</option>", esc_html__(ctx, "Function Name&hellip;")));
    for f in functions {
        s.push_str(&format!("<option value=\"{}\">{}()</option>", esc_attr(ctx, f), esc_html(ctx, f)));
    }
    s.push_str("</select>");
    s
}

fn docs_lookup(ctx: &Ctx, indent: &str, select: &str) {
    e(ctx, &format!("{indent}<div id=\"documentation\" class=\"hide-if-no-js\">\n{indent}\t<label for=\"docs-list\">"));
    e(ctx, &__(ctx, "Documentation:"));
    e(ctx, &format!("</label>\n{indent}\t"));
    e(ctx, select);
    e(ctx, &format!("{indent}\t<input disabled id=\"docs-lookup\" type=\"button\" class=\"button\" value=\""));
    e(ctx, &esc_attr__(ctx, "Look Up"));
    e(ctx, "\" onclick=\"if ( '' !== jQuery('#docs-list').val() ) { window.open( 'https://api.wordpress.org/core/handbook/1.0/?function=' + escape( jQuery( '#docs-list' ).val() ) + '&amp;locale=");
    e(ctx, &rf_core::util::urlencode(&rf_l10n::get_user_locale(ctx, 0)));
    e(ctx, "&amp;version=");
    e(ctx, &rf_core::util::urlencode(wp_version()));
    e(ctx, &format!("&amp;redirect=true'); }}\" />\n{indent}</div>\n"));
}

/// The "Heads up!" dialog's back URL.
fn return_url(ctx: &Ctx, own: &str) -> String {
    let mut url = admin_url(ctx, "/");
    if let Some(r) = rf_auth::nonces::wp_get_referer(ctx).filter(|r| !r.is_empty()) {
        let path = r.split(['?', '#']).next().unwrap_or("");
        let path = match path.find("://") {
            Some(i) => path[i + 3..].find('/').map(|j| &path[i + 3 + j..]).unwrap_or(""),
            None => path,
        };
        let base = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if base != own && base != "wp-login.php" {
            url = r;
        }
    }
    url
}

fn pointer_dismissed(ctx: &Ctx, pointer: &str) -> bool {
    let v = vs(&rf_models::users::get_user_meta(ctx, current_user_id(ctx), "dismissed_wp_pointers", true));
    v.split(',').any(|p| p == pointer)
}

fn read_content(path: &str) -> (String, bool) {
    let bytes = std::fs::read(path).unwrap_or_default();
    match String::from_utf8(bytes) {
        Ok(s) => (s, true),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), false),
    }
}

/// `esc_textarea()` of file content (invalid UTF-8 escapes to the empty string, like
/// `htmlspecialchars()`).
fn esc_content(ctx: &Ctx, content: &str, valid: bool) -> String {
    if valid { esc_textarea(ctx, content) } else { String::new() }
}

/// `wp-admin/plugin-editor.php`.
pub fn plugin_editor_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "edit_plugins") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit plugins for this site.")));
    }
    let title = __(ctx, "Edit Plugins");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "plugins.php");
    let plugins = get_plugins(ctx, "");
    if plugins.is_empty() {
        admin_header(ctx)?;
        e(ctx, "\t<div class=\"wrap\">\n\t\t<h1>");
        e(ctx, &esc_html(ctx, &title));
        e(ctx, "</h1>\n\t\t");
        wp_admin_notice(ctx, &__(ctx, "No plugins are currently available."), &NoticeArgs { id: "message".into(), additional_classes: vec!["error".into()], ..Default::default() });
        e(ctx, "\t</div>\n\t");
        admin_footer(ctx);
        return Ok(finish(ctx));
    }
    let mut file = req(ctx, "file").unwrap_or_default();
    let mut plugin = req(ctx, "plugin").unwrap_or_default();
    if php_empty(&plugin) {
        if !php_empty(&file) {
            let file_dirname = crate::plugin_api::dirname(&file);
            plugin = plugins
                .keys()
                .find(|c| **c == file || (file_dirname != "." && crate::plugin_api::dirname(c) == file_dirname))
                .cloned()
                .unwrap_or_default();
            if php_empty(&plugin) {
                plugin = file.clone();
            }
        } else {
            plugin = plugins.keys().next().cloned().unwrap_or_default();
        }
    }
    let plugin_files = get_plugin_files(ctx, &plugin);
    if php_empty(&file) {
        file = plugin_files[0].clone();
    }
    let file = validate_file_to_edit(ctx, &file, &plugin_files)?.unwrap_or_default();
    let pdir = plugin_dir(ctx);
    let real_file = format!("{pdir}/{file}");
    let plugin_data = get_plugin_data(ctx, &format!("{pdir}/{}", plugin_files[0]), true, true);
    let plugin_name = ds(&plugin_data, "Name");

    let mut edit_error: Option<WpError> = None;
    let mut posted_content: Option<String> = None;
    if ctx.req.method.eq_ignore_ascii_case("POST") {
        match wp_edit_theme_plugin_file(ctx, &post_args(ctx))? {
            Err(err) => {
                edit_error = Some(err);
                if rf_auth::nonces::check_ajax_referer(ctx, &format!("edit-plugin_{file}"), Some("nonce"), false)?.is_some()
                    && let Some(c) = post(ctx, "newcontent")
                {
                    posted_content = Some(c);
                }
            }
            Ok(()) => {
                let url = rf_core::util::add_query_arg(&[("a", Some("1")), ("plugin", Some(&plugin)), ("file", Some(&file))], &admin_url(ctx, "plugin-editor.php"));
                return Err(redirect_exit(ctx, &url));
            }
        }
    }

    let editable = wp_get_plugin_file_editable_extensions(ctx, &plugin);
    if !is_file(&real_file) {
        return Err(die(ctx, &format!("<p>{}</p>", __(ctx, "File does not exist! Please double check the name and try again."))));
    }
    if let Some(ext) = dot_extension(&real_file)
        && !editable.contains(&ext.to_lowercase())
    {
        return Err(die(ctx, &format!("<p>{}</p>", __(ctx, "Files of this type are not editable."))));
    }

    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        let content = format!(
            "<p>{}</p><p>{}</p><p>{}</p>{}<p>{}</p>",
            __(ctx, "You can use the plugin file editor to make changes to any of your plugins&#8217; individual PHP files. Be aware that if you make changes, plugins updates will overwrite your customizations."),
            __(ctx, "Choose a plugin to edit from the dropdown menu and click the Select button. Click once on any file name to load it in the editor, and make your changes. Do not forget to save your changes (Update File) when you are finished."),
            __(ctx, "The documentation menu below the editor lists the PHP functions recognized in the plugin file. Clicking Look Up takes you to a web page about that particular function."),
            keyboard_help(ctx),
            __(ctx, "If you want to make changes but do not want them to be overwritten when the plugin is updated, you may be ready to think about writing your own plugin. For information on how to edit plugins, write your own from scratch, or just better understand their anatomy, check out the links below.")
        );
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &content));
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://developer.wordpress.org/advanced-administration/plugins/editor-screen/\">Documentation on Editing Plugins</a>"),
            __(ctx, "<a href=\"https://developer.wordpress.org/plugins/\">Documentation on Writing Plugins</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    enqueue_editor(ctx, &real_file, "plugin");
    admin_header(ctx)?;
    update_recently_edited(ctx, &format!("{pdir}/{file}"))?;

    let (content, valid) = match posted_content.filter(|c| !php_empty(c)) {
        Some(c) => (c, true),
        None => read_content(&real_file),
    };
    let mut select = None;
    if real_file.ends_with(".php") {
        let functions = wp_doc_link_parse(ctx, &content);
        if !functions.is_empty() {
            select = Some(docs_select(ctx, &functions));
        }
    }
    let content = esc_content(ctx, &content, valid);
    let writable = is_writable(&real_file);

    e(ctx, "<div class=\"wrap\">\n<h1>");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n\n");
    if get_isset(ctx, "a") {
        wp_admin_notice(ctx, &__(ctx, "File edited successfully."), &NoticeArgs { additional_classes: vec!["updated".into(), "is-dismissible".into()], id: "message".into(), ..Default::default() });
    } else if let Some(err) = &edit_error {
        let msg = err.get_error_message();
        let error = esc_html(ctx, if msg.is_empty() { err.get_error_code() } else { msg });
        let message = format!("<p>{}</p>\n\t<pre>{error}</pre>", __(ctx, "There was an error while trying to update the file. You may need to fix something and try updating again."));
        wp_admin_notice(ctx, &message, &NoticeArgs { kind: "error".into(), id: "message".into(), paragraph_wrap: false, ..Default::default() });
    }
    e(ctx, "\n<div class=\"fileedit-sub\">\n<div class=\"alignleft\">\n<h2>\n\t");
    let strong = format!("<strong>{}</strong>", esc_html(ctx, &plugin_name));
    let fmt = match (crate::plugin_api::is_plugin_active(ctx, &plugin), writable) {
        (true, true) => "Editing %s (active)",
        (true, false) => "Browsing %s (active)",
        (false, true) => "Editing %s (inactive)",
        (false, false) => "Browsing %s (inactive)",
    };
    printf(ctx, &__(ctx, fmt), &[&strong]);
    e(ctx, "</h2>\n");
    printf(ctx, &format!(" <span><strong>{}</strong></span>", __(ctx, "File: %s")), &[&esc_html(ctx, &file)]);
    e(ctx, "</div>\n<div class=\"alignright\">\n\t<form action=\"plugin-editor.php\" method=\"get\">\n\t\t<label for=\"plugin\" id=\"theme-plugin-editor-selector\">");
    e(ctx, &__(ctx, "Select plugin to edit:"));
    e(ctx, " </label>\n\t\t<select name=\"plugin\" id=\"plugin\">\n\t\t");
    for (key, p) in &plugins {
        let selected = if *key == plugin { " selected='selected'" } else { "" };
        e(ctx, &format!("\n\t<option value=\"{}\" {selected}>{}</option>", esc_attr(ctx, key), esc_attr(ctx, &ds(p, "Name"))));
    }
    e(ctx, "\t\t</select>\n\t\t");
    submit_button(ctx, &__(ctx, "Select"), "", "Submit", false, None);
    e(ctx, "\t</form>\n</div>\n<br class=\"clear\" />\n</div>\n\n<div id=\"templateside\">\n\t<h2 id=\"plugin-files-label\">");
    e(ctx, &__(ctx, "Plugin Files"));
    e(ctx, "</h2>\n\n\t");
    let editable_files: Vec<String> = plugin_files.iter().filter(|f| dot_extension(f).is_some_and(|x| editable.iter().any(|t| t == x))).cloned().collect();
    e(ctx, "\t<ul role=\"tree\" aria-labelledby=\"plugin-files-label\">\n\t<li role=\"treeitem\" tabindex=\"-1\" aria-expanded=\"true\" aria-level=\"1\" aria-posinset=\"1\" aria-setsize=\"1\">\n\t\t<ul role=\"group\">\n\t\t\t");
    wp_print_plugin_file_tree(ctx, &file, &plugin, &wp_make_plugin_file_tree(&editable_files), 2);
    e(ctx, "\t\t</ul>\n\t</li>\n\t</ul>\n</div>\n\n<form name=\"template\" id=\"template\" action=\"plugin-editor.php\" method=\"post\">\n\t");
    e(ctx, &wp_nonce_field(ctx, &format!("edit-plugin_{file}"), "nonce", true));
    e(ctx, "\t<div>\n\t\t<label for=\"newcontent\" id=\"theme-plugin-editor-label\">");
    e(ctx, &__(ctx, "Selected file content:"));
    e(ctx, "</label>\n\t\t<textarea cols=\"70\" rows=\"25\" name=\"newcontent\" id=\"newcontent\" aria-describedby=\"editor-keyboard-trap-help-1 editor-keyboard-trap-help-2 editor-keyboard-trap-help-3 editor-keyboard-trap-help-4\">");
    e(ctx, &content);
    e(ctx, "</textarea>\n\t\t<input type=\"hidden\" name=\"action\" value=\"update\" />\n\t\t<input type=\"hidden\" name=\"file\" value=\"");
    e(ctx, &esc_attr(ctx, &file));
    e(ctx, "\" />\n\t\t<input type=\"hidden\" name=\"plugin\" value=\"");
    e(ctx, &esc_attr(ctx, &plugin));
    e(ctx, "\" />\n\t</div>\n\n\t");
    if let Some(s) = &select {
        docs_lookup(ctx, "\t\t", s);
        e(ctx, "\t");
    }
    e(ctx, "\n\t");
    if writable {
        e(ctx, "\t\t<div class=\"editor-notices\">\n\t\t");
        if crate::plugin_api::active_plugins(ctx).contains(&plugin) {
            wp_admin_notice(
                ctx,
                &__(ctx, "<strong>Warning:</strong> Making changes to active plugins is not recommended."),
                &NoticeArgs { kind: "warning".into(), additional_classes: vec!["inline".into(), "active-plugin-edit-warning".into()], ..Default::default() },
            );
        }
        e(ctx, "\t\t</div>\n\t\t<p class=\"submit\">\n\t\t\t");
        submit_button(ctx, &__(ctx, "Update File"), "primary", "submit", false, None);
        e(ctx, "\t\t\t<span class=\"spinner\"></span>\n\t\t</p>\n\t");
    } else {
        e(ctx, "\t\t<p>\n\t\t\t");
        print_file_permissions_hint(ctx);
        e(ctx, "\t\t</p>\n\t");
    }
    e(ctx, "\n\t");
    wp_print_file_editor_templates(ctx);
    e(ctx, "</form>\n<br class=\"clear\" />\n</div>\n");
    if !pointer_dismissed(ctx, "plugin_editor_notice") {
        let url = return_url(ctx, "plugin-editor.php");
        warning_dialog_open(ctx);
        e(ctx, "</h1>\n\t\t\t\t\t<p>");
        e(ctx, &__(ctx, "You appear to be making direct edits to your plugin in the WordPress dashboard. Editing plugins directly is not recommended as it may introduce incompatibilities that break your site and your changes may be lost in future updates."));
        e(ctx, "</p>\n\t\t\t\t\t<p>");
        e(ctx, &__(ctx, "If you absolutely have to make direct edits to this plugin, use a file manager to create a copy with a new name and hang on to the original. That way, you can re-enable a functional version if something goes wrong."));
        e(ctx, "</p>\n");
        warning_dialog_close(ctx, &url);
    }
    admin_footer(ctx);
    Ok(finish(ctx))
}

fn warning_dialog_open(ctx: &Ctx) {
    e(ctx, "\t<div id=\"file-editor-warning\" class=\"notification-dialog-wrap file-editor-warning hide-if-no-js hidden\">\n\t\t<div class=\"notification-dialog-background\"></div>\n\t\t<div class=\"notification-dialog\">\n\t\t\t<div class=\"file-editor-warning-content\">\n\t\t\t\t<div class=\"file-editor-warning-message\">\n\t\t\t\t\t<h1>");
    e(ctx, &__(ctx, "Heads up!"));
}

fn warning_dialog_close(ctx: &Ctx, url: &str) {
    e(ctx, "\t\t\t\t</div>\n\t\t\t\t<p>\n\t\t\t\t\t<a class=\"button file-editor-warning-go-back\" href=\"");
    e(ctx, &esc_url(ctx, url));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Go back"));
    e(ctx, "</a>\n\t\t\t\t\t<button type=\"button\" class=\"file-editor-warning-dismiss button button-primary\">");
    e(ctx, &__(ctx, "I understand"));
    e(ctx, "</button>\n\t\t\t\t</p>\n\t\t\t</div>\n\t\t</div>\n\t</div>\n\t");
}

/// `wp-admin/theme-editor.php`.
pub fn theme_editor_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "edit_themes") {
        return Err(die(ctx, &format!("<p>{}</p>", __(ctx, "Sorry, you are not allowed to edit templates for this site."))));
    }
    let title = __(ctx, "Edit Themes");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "themes.php");
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        let content = format!(
            "<p>{}</p><p>{}</p><p>{}</p>{}<p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "You can use the theme file editor to edit the individual CSS and PHP files which make up your theme."),
            __(ctx, "Begin by choosing a theme to edit from the dropdown menu and clicking the Select button. A list then appears of the theme&#8217;s template files. Clicking once on any file name causes the file to appear in the large Editor box."),
            __(ctx, "For PHP files, you can use the documentation dropdown to select from functions recognized in that file. Look Up takes you to a web page with reference material about that particular function."),
            keyboard_help(ctx),
            __(ctx, "After typing in your edits, click Update File."),
            __(ctx, "<strong>Advice:</strong> Think very carefully about your site crashing if you are live-editing the theme currently in use."),
            sprintf(
                &__(ctx, "Upgrading to a newer version of the same theme will override changes made here. To avoid this, consider creating a <a href=\"%s\">child theme</a> instead."),
                &[&__(ctx, "https://developer.wordpress.org/themes/advanced-topics/child-themes/")]
            )
        );
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &content));
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://developer.wordpress.org/themes/\">Documentation on Theme Development</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/appearance-theme-file-editor-screen/\">Documentation on Editing Themes</a>"),
            __(ctx, "<a href=\"https://developer.wordpress.org/advanced-administration/wordpress/edit-files/\">Documentation on Editing Files</a>"),
            __(ctx, "<a href=\"https://developer.wordpress.org/themes/basics/template-tags/\">Documentation on Template Tags</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    let rq = |k: &str| req(ctx, k).filter(|v| !php_empty(v)).map(|v| sanitize_text_field(ctx, &v)).unwrap_or_default();
    let theme_arg = rq("theme");
    let file_arg = rq("file");
    let mut error = req(ctx, "error").is_some_and(|v| !php_empty(&v));
    let stylesheet = if !theme_arg.is_empty() { theme_arg } else { rf_theme::dirs::get_stylesheet(ctx) };
    let theme = rf_theme::themes::wp_get_theme(ctx, &stylesheet, "");
    if !theme.exists() {
        return Err(die(ctx, &__(ctx, "The requested theme does not exist.")));
    }
    if let Some(err) = theme.errors()
        && err.get_error_code() == "theme_no_stylesheet"
    {
        return Err(die(ctx, &format!("{} {}", __(ctx, "The requested theme does not exist."), err.get_error_message())));
    }
    let types = wp_get_theme_file_editable_extensions(ctx, &stylesheet);
    let mut allowed = theme_allowed_files(ctx, &theme, &types, true);
    for top in ["functions.php", "style.css"] {
        if let Some(v) = allowed.get(top).cloned().flatten() {
            allowed.shift_remove(top);
            allowed.shift_insert(0, top.to_string(), Some(v));
        }
    }
    let (relative_file, file) = if file_arg.is_empty() {
        ("style.css".to_string(), allowed.get("style.css").cloned().flatten().unwrap_or_default())
    } else {
        (file_arg.clone(), format!("{}/{}", theme.get_stylesheet_directory(), file_arg))
    };
    let allowed_values: Vec<String> = allowed.values().map(|v| v.clone().unwrap_or_default()).collect();
    validate_file_to_edit(ctx, &file, &allowed_values)?;

    let mut edit_error: Option<WpError> = None;
    let mut posted_content: Option<String> = None;
    if ctx.req.method.eq_ignore_ascii_case("POST") {
        match wp_edit_theme_plugin_file(ctx, &post_args(ctx))? {
            Err(err) => {
                edit_error = Some(err);
                if rf_auth::nonces::check_ajax_referer(ctx, &format!("edit-theme_{stylesheet}_{relative_file}"), Some("nonce"), false)?.is_some()
                    && let Some(c) = post(ctx, "newcontent")
                {
                    posted_content = Some(c);
                }
            }
            Ok(()) => {
                let url = rf_core::util::add_query_arg(&[("a", Some("1")), ("theme", Some(&stylesheet)), ("file", Some(&relative_file))], &admin_url(ctx, "theme-editor.php"));
                return Err(redirect_exit(ctx, &url));
            }
        }
    }
    enqueue_editor(ctx, &file, "theme");
    admin_header(ctx)?;
    update_recently_edited(ctx, &file)?;
    if !is_file(&file) {
        error = true;
    }
    let mut content = String::new();
    let mut select = None;
    if let Some(c) = posted_content.filter(|c| !php_empty(c)) {
        content = c;
    } else if !error && std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0) > 0 {
        let (c, valid) = read_content(&file);
        if file.ends_with(".php") {
            let functions = wp_doc_link_parse(ctx, &c);
            if !functions.is_empty() {
                select = Some(docs_select(ctx, &functions));
            }
        }
        content = esc_content(ctx, &c, valid);
    }
    let file_show = allowed.iter().find(|(_, v)| v.as_deref().is_some_and(|v| !v.is_empty() && v == file)).map(|(k, _)| k.clone()).unwrap_or_default();
    let is_block_theme = rf_theme::wp_is_block_theme(ctx);

    e(ctx, "<div class=\"wrap\">\n<h1>");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n\n");
    if get_isset(ctx, "a") {
        wp_admin_notice(ctx, &__(ctx, "File edited successfully."), &NoticeArgs { id: "message".into(), dismissible: true, additional_classes: vec!["updated".into()], ..Default::default() });
    } else if let Some(err) = &edit_error {
        let msg = err.get_error_message();
        let code = esc_html(ctx, if msg.is_empty() { err.get_error_code() } else { msg });
        let message = format!("<p>{}</p>\n\t<pre>{code}</pre>", __(ctx, "There was an error while trying to update the file. You may need to fix something and try updating again."));
        wp_admin_notice(ctx, &message, &NoticeArgs { kind: "error".into(), id: "message".into(), ..Default::default() });
    }
    if file.ends_with(".css") {
        let did_you_know = |url: &str| {
            format!(
                "<p><strong>{}</strong></p><p>{}</p>",
                __(ctx, "Did you know?"),
                sprintf(&__(ctx, "There is no need to change your CSS here &mdash; you can edit and live preview CSS changes in the <a href=\"%s\">built-in CSS editor</a>."), &[&esc_url(ctx, url)])
            )
        };
        if !is_block_theme && can(ctx, "customize") {
            let url = rf_core::util::add_query_arg(&[("autofocus[section]", Some("custom_css"))], &admin_url(ctx, "customize.php"));
            wp_admin_notice(ctx, &did_you_know(&url), &NoticeArgs { kind: "info".into(), id: "message".into(), ..Default::default() });
        } else if is_block_theme && can(ctx, "edit_theme_options") {
            let url = admin_url(ctx, &rf_core::util::add_query_arg(&[("p", Some("%2Fstyles")), ("section", Some("%2Fcss"))], "site-editor.php"));
            wp_admin_notice(ctx, &did_you_know(&url), &NoticeArgs { kind: "info".into(), id: "message".into(), ..Default::default() });
        }
        let min = format!("{}.min.css", &file[..file.len() - 4]);
        if std::path::Path::new(&min).exists() {
            let message = format!(
                "<p><strong>{}</strong></p><p>{}</p>",
                __(ctx, "There is a minified version of this stylesheet."),
                __(ctx, "It is likely that this unminified stylesheet will not be served to visitors.")
            );
            wp_admin_notice(ctx, &message, &NoticeArgs { kind: "warning".into(), id: "wp-css-min-warning".into(), ..Default::default() });
        }
    }
    e(ctx, "\n<div class=\"fileedit-sub\">\n<div class=\"alignleft\">\n<h2>\n\t");
    let name = vs(&theme.display(ctx, "Name", true, true));
    let active_name = rf_theme::themes::wp_get_theme(ctx, "", "").get_str(ctx, "Name");
    let fmt = if active_name == name { "Editing %s (active)" } else { "Editing %s (inactive)" };
    printf(ctx, &__(ctx, fmt), &[&format!("<strong>{name}</strong>")]);
    e(ctx, "</h2>\n");
    printf(ctx, &format!(" <span><strong>{}</strong></span>", __(ctx, "File: %s")), &[&esc_html(ctx, &file_show)]);
    e(ctx, "</div>\n<div class=\"alignright\">\n\t<form action=\"theme-editor.php\" method=\"get\">\n\t\t<label for=\"theme\" id=\"theme-plugin-editor-selector\">");
    e(ctx, &__(ctx, "Select theme to edit:"));
    e(ctx, " </label>\n\t\t<select name=\"theme\" id=\"theme\">\n\t\t");
    for (a_stylesheet, a_theme) in rf_theme::themes::wp_get_themes(ctx, &rf_theme::themes::GetThemesArgs { errors: None }) {
        if a_theme.errors().is_some_and(|e| e.get_error_code() == "theme_no_stylesheet") {
            continue;
        }
        let selected = if a_stylesheet == stylesheet { " selected=\"selected\"" } else { "" };
        e(ctx, &format!("\n\t<option value=\"{}\"{selected}>{}</option>", esc_attr(ctx, &a_stylesheet), vs(&a_theme.display(ctx, "Name", true, true))));
    }
    e(ctx, "\t\t</select>\n\t\t");
    submit_button(ctx, &__(ctx, "Select"), "", "Submit", false, None);
    e(ctx, "\t</form>\n</div>\n<br class=\"clear\" />\n</div>\n\n");
    if let Some(err) = theme.errors() {
        wp_admin_notice(
            ctx,
            &format!("<strong>{}</strong> {}", __(ctx, "This theme is broken."), err.get_error_message()),
            &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() },
        );
    }
    e(ctx, "\n<div id=\"templateside\">\n\t<h2 id=\"theme-files-label\">");
    e(ctx, &__(ctx, "Theme Files"));
    e(ctx, "</h2>\n\t<ul role=\"tree\" aria-labelledby=\"theme-files-label\">\n\t\t");
    if let Some(parent) = theme.parent() {
        e(ctx, "\t\t\t<li class=\"howto\">\n\t\t\t\t");
        let link = format!(
            "<a href=\"{}\">{}</a>",
            self_admin_url(ctx, &format!("theme-editor.php?theme={}", rf_core::util::urlencode(theme.get_template()))),
            vs(&parent.display(ctx, "Name", true, true))
        );
        printf(ctx, &__(ctx, "This child theme inherits templates from a parent theme, %s."), &[&link]);
        e(ctx, "\t\t\t</li>\n\t\t");
    }
    e(ctx, "\t\t<li role=\"treeitem\" tabindex=\"-1\" aria-expanded=\"true\" aria-level=\"1\" aria-posinset=\"1\" aria-setsize=\"1\">\n\t\t\t<ul role=\"group\">\n\t\t\t\t");
    let tc = ThemeTreeCtx { relative_file: &relative_file, stylesheet: &stylesheet, allowed_files: &allowed };
    wp_print_theme_file_tree(ctx, &tc, &wp_make_theme_file_tree(allowed.keys()), 2);
    e(ctx, "\t\t\t</ul>\n\t\t</li>\n\t</ul>\n</div>\n\n");
    if error {
        wp_admin_notice(ctx, &__(ctx, "File does not exist! Please double check the name and try again."), &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
    } else {
        e(ctx, "\t<form name=\"template\" id=\"template\" action=\"theme-editor.php\" method=\"post\">\n\t\t");
        e(ctx, &wp_nonce_field(ctx, &format!("edit-theme_{stylesheet}_{relative_file}"), "nonce", true));
        e(ctx, "\t\t<div>\n\t\t\t<label for=\"newcontent\" id=\"theme-plugin-editor-label\">");
        e(ctx, &__(ctx, "Selected file content:"));
        e(ctx, "</label>\n\t\t\t<textarea cols=\"70\" rows=\"30\" name=\"newcontent\" id=\"newcontent\" aria-describedby=\"editor-keyboard-trap-help-1 editor-keyboard-trap-help-2 editor-keyboard-trap-help-3 editor-keyboard-trap-help-4\">");
        e(ctx, &content);
        e(ctx, "</textarea>\n\t\t\t<input type=\"hidden\" name=\"action\" value=\"update\" />\n\t\t\t<input type=\"hidden\" name=\"file\" value=\"");
        e(ctx, &esc_attr(ctx, &relative_file));
        e(ctx, "\" />\n\t\t\t<input type=\"hidden\" name=\"theme\" value=\"");
        e(ctx, &esc_attr(ctx, theme.get_stylesheet()));
        e(ctx, "\" />\n\t\t</div>\n\n\t\t");
        if let Some(s) = &select {
            docs_lookup(ctx, "\t\t\t", s);
            e(ctx, "\t\t");
        }
        e(ctx, "\n\t\t<div>\n\t\t\t<div class=\"editor-notices\">\n\t\t\t\t");
        let writable = is_writable(&file);
        if rf_theme::dirs::is_child_theme(ctx) && theme.get_stylesheet() == rf_theme::dirs::get_template(ctx) {
            let mut message = if writable { format!("<strong>{}</strong> ", __(ctx, "Caution:")) } else { String::new() };
            message.push_str(&__(ctx, "This is a file in your current parent theme."));
            wp_admin_notice(ctx, &message, &NoticeArgs { kind: "warning".into(), additional_classes: vec!["inline".into()], ..Default::default() });
        }
        e(ctx, "\t\t\t</div>\n\t\t\t");
        if writable {
            e(ctx, "\t\t\t\t<p class=\"submit\">\n\t\t\t\t\t");
            submit_button(ctx, &__(ctx, "Update File"), "primary", "submit", false, None);
            e(ctx, "\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t</p>\n\t\t\t\t");
        } else {
            e(ctx, "\t\t\t\t<p>\n\t\t\t\t\t");
            print_file_permissions_hint(ctx);
            e(ctx, "\t\t\t\t</p>\n\t\t\t\t");
        }
        e(ctx, "\t\t</div>\n\n\t\t");
        wp_print_file_editor_templates(ctx);
        e(ctx, "\t</form>\n\t");
    }
    e(ctx, "<br class=\"clear\" />\n</div>\n");
    if !pointer_dismissed(ctx, "theme_editor_notice") {
        let url = return_url(ctx, "theme-editor.php");
        warning_dialog_open(ctx);
        e(ctx, "</h1>\n\t\t\t\t\t<p>\n\t\t\t\t\t\t");
        e(ctx, &__(ctx, "You appear to be making direct edits to your theme in the WordPress dashboard. It is not recommended! Editing your theme directly could break your site and your changes may be lost in future updates."));
        e(ctx, "\t\t\t\t\t</p>\n\t\t\t\t\t\t");
        if theme.parent().is_none() {
            e(ctx, "<p>");
            printf(
                ctx,
                &__(ctx, "If you need to tweak more than your theme&#8217;s CSS, you might want to try <a href=\"%s\">making a child theme</a>."),
                &[&esc_url(ctx, &__(ctx, "https://developer.wordpress.org/themes/advanced-topics/child-themes/"))],
            );
            e(ctx, "</p>");
        }
        e(ctx, "\t\t\t\t\t<p>");
        e(ctx, &__(ctx, "If you decide to go ahead with direct edits anyway, use a file manager to create a copy with a new name and hang on to the original. That way, you can re-enable a functional version if something goes wrong."));
        e(ctx, "</p>\n");
        warning_dialog_close(ctx, &url);
    }
    admin_footer(ctx);
    Ok(finish(ctx))
}
