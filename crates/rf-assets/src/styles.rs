//! `WP_Styles` (class-wp-styles.php) and the `functions.wp-styles.php` API.

use crate::dependencies::{
    DepKind, Dependencies, Dependency, absolutize, append_version, concat_ver, split_handle,
};
use crate::esc;
use crate::output::echo;
use crate::tags;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// `WP_Styles`.
#[derive(Debug, Clone, Default)]
pub struct WpStyles {
    pub deps: Dependencies,
    pub base_url: String,
    pub content_url: String,
    pub default_version: String,
    /// `ltr` or `rtl`.
    pub text_direction: String,
    pub concat: String,
    pub concat_version: String,
    pub do_concat: bool,
    pub print_html: String,
    pub print_code: String,
    pub default_dirs: Vec<String>,
}

impl WpStyles {
    /// An empty instance.
    pub fn new() -> Self {
        WpStyles {
            deps: Dependencies::new(DepKind::Styles),
            text_direction: "ltr".into(),
            ..Default::default()
        }
    }

    /// `WP_Dependencies::add()` — `src`: string/`false`/`true`; `ver`: string/`false`/`null`;
    /// `media`: the `$args` (media string, `null` → `all`).
    pub fn add(
        &mut self,
        handle: &str,
        src: Value,
        deps: &[&str],
        ver: Value,
        media: Value,
    ) -> bool {
        self.deps.add(
            handle,
            src,
            deps.iter().map(|s| s.to_string()).collect(),
            ver,
            media,
        )
    }

    /// `$styles->add( $handle, $src, $deps, $ver )` with `null` args (printed as `all` media);
    /// `src` `""` = `false`, `ver` `None` = `false`.
    pub fn add_simple(
        &mut self,
        handle: &str,
        src: &str,
        deps: &[&str],
        ver: Option<&str>,
    ) -> bool {
        let src = if src.is_empty() {
            Value::Bool(false)
        } else {
            Value::String(src.into())
        };
        let ver = ver
            .map(|v| Value::String(v.into()))
            .unwrap_or(Value::Bool(false));
        self.add(handle, src, deps, ver, Value::Null)
    }

    /// Registered item.
    pub fn registered(&self, handle: &str) -> Option<&Dependency> {
        self.deps.registered.get(handle).map(|a| a.as_ref())
    }

    /// `WP_Dependencies::get_data()`.
    pub fn get_data(&self, handle: &str, key: &str) -> Option<&Value> {
        self.deps.get_data(handle, key)
    }

    /// `WP_Styles::add_data()`.
    pub fn add_data(&mut self, handle: &str, key: &str, value: Value) -> bool {
        if !self.deps.is_registered(handle) {
            return false;
        }
        if key == "conditional"
            && let Some(d) = self.deps.get_mut(handle)
        {
            d.deps.clear();
        }
        self.deps.add_data_raw(handle, key, value)
    }

    /// `WP_Styles::add_inline_style()`.
    pub fn add_inline_style(&mut self, handle: &str, code: &str) -> bool {
        if code.is_empty() {
            return false;
        }
        let mut after: Vec<Value> = match self.get_data(handle, "after") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        after.push(json!(code));
        self.add_data(handle, "after", Value::Array(after))
    }

    /// `WP_Dependencies::remove()`.
    pub fn remove(&mut self, handles: &[&str]) {
        self.deps.remove(handles);
    }

    /// `WP_Dependencies::enqueue()`.
    pub fn enqueue(&mut self, handle: &str) {
        self.deps.enqueue(&[handle.to_string()]);
    }

    /// `WP_Dependencies::dequeue()`.
    pub fn dequeue(&mut self, handle: &str) {
        self.deps.dequeue(&[handle.to_string()]);
    }

    /// `WP_Dependencies::query()`.
    pub fn query(&mut self, handle: &str, status: &str) -> bool {
        self.deps.query(handle, status)
    }

    /// `WP_Styles::all_deps()` (applies `print_styles_array`).
    pub fn all_deps(
        &mut self,
        ctx: &Ctx,
        handles: &[String],
        recursion: bool,
        group: Option<i64>,
    ) -> bool {
        let r = self.deps.all_deps(handles, recursion, group);
        if !recursion {
            self.deps.filter_to_do(ctx, "print_styles_array");
        }
        r
    }

    /// `WP_Dependencies::do_items()`.
    pub fn do_items(
        &mut self,
        ctx: &Ctx,
        handles: Option<Vec<String>>,
        group: Option<i64>,
    ) -> Vec<String> {
        let handles = handles.unwrap_or_else(|| self.deps.queue.clone());
        self.all_deps(ctx, &handles, false, None);
        let snapshot = self.deps.to_do.clone();
        for handle in snapshot {
            if !self.deps.done.contains(&handle) && self.deps.registered.contains_key(&handle) {
                if self.do_item(ctx, &handle, group) {
                    self.deps.done.push(handle.clone());
                }
                if let Some(pos) = self.deps.to_do.iter().position(|h| *h == handle) {
                    self.deps.to_do.remove(pos);
                }
            }
        }
        self.deps.done.clone()
    }

    /// `WP_Styles::do_footer_items()`.
    pub fn do_footer_items(&mut self, ctx: &Ctx) -> Vec<String> {
        self.do_items(ctx, None, Some(1));
        self.deps.done.clone()
    }

    /// `WP_Styles::in_default_dir()`.
    pub fn in_default_dir(&self, src: &str) -> bool {
        self.default_dirs.is_empty()
            || self
                .default_dirs
                .iter()
                .any(|d| src.starts_with(d.as_str()))
    }

    /// `WP_Styles::reset()`.
    pub fn reset(&mut self) {
        self.do_concat = false;
        self.concat.clear();
        self.concat_version.clear();
        self.print_html.clear();
    }

    /// `WP_Styles::_css_href()` (applies `style_loader_src`, then `esc_url`).
    pub fn css_href(&self, ctx: &Ctx, src: &Value, ver: &Value, handle: &str) -> String {
        let src_s = match src {
            Value::Bool(_) => rf_core::php::to_php_string(src),
            other => absolutize(
                &rf_core::php::to_php_string(other),
                &self.base_url,
                &self.content_url,
            ),
        };
        let added_args = self.deps.args.get(handle).cloned().unwrap_or_default();
        let src_s = append_version(&src_s, ver, &self.default_version, &added_args);
        let filtered = if has_filter(ctx, "style_loader_src") {
            apply_filters(ctx, "style_loader_src", json!(src_s), &[json!(handle)])
        } else {
            json!(src_s)
        };
        match filtered {
            Value::String(s) => esc::esc_url(ctx, &s),
            Value::Bool(false) | Value::Null => String::new(),
            other => esc::esc_url(ctx, &rf_core::php::to_php_string(&other)),
        }
    }

    /// `WP_Styles::print_inline_style( $handle, $display )` — `None` = PHP `false`.
    pub fn print_inline_style(&self, ctx: &Ctx, handle: &str, display: bool) -> Option<String> {
        let mut output: Vec<String> = match self.get_data(handle, "after") {
            Some(Value::Array(a)) if !a.is_empty() => {
                a.iter().map(rf_core::php::to_php_string).collect()
            }
            _ => return None,
        };
        if !self.do_concat {
            let inlined_src = self
                .get_data(handle, "inlined_src")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let source_url = if output.len() == 1 && !inlined_src.is_empty() {
                esc::esc_url_raw(ctx, inlined_src)
            } else {
                esc::rawurlencode(&format!("{handle}-inline-css"))
            };
            output.push(format!("/*# sourceURL={source_url} */"));
        }
        let output = output.join("\n");
        if !display {
            return Some(output);
        }
        echo(
            ctx,
            &format!(
                "{}\n",
                tags::style_tag(
                    Some(&format!("{handle}-inline-css")),
                    &format!("\n{output}\n")
                )
            ),
        );
        Some(output)
    }

    /// `WP_Styles::do_item()`.
    pub fn do_item(&mut self, ctx: &Ctx, handle: &str, _group: Option<i64>) -> bool {
        let Some(obj) = self.deps.registered.get(handle).cloned() else {
            return false;
        };
        if obj
            .extra
            .get("conditional")
            .is_some_and(rf_core::php::truthy)
        {
            return false;
        }
        let ver = concat_ver(&obj, &self.default_version, self.deps.args.get(handle));
        let inline_style = self.print_inline_style(ctx, handle, false);
        let inline_style_tag = match &inline_style {
            Some(s) if rf_core::php::truthy(&json!(s)) => {
                format!(
                    "{}\n",
                    tags::style_tag(Some(&format!("{handle}-inline-css")), &format!("\n{s}\n"))
                )
            }
            _ => String::new(),
        };
        if self.do_concat
            && let Value::String(src) = &obj.src
            && self.in_default_dir(src)
            && !obj.extra.contains_key("alt")
        {
            self.concat.push_str(&format!("{handle},"));
            self.concat_version.push_str(&format!("{handle}{ver}"));
            if let Some(s) = &inline_style {
                self.print_code.push_str(s);
            }
            return true;
        }
        let media = if obj.args.is_null() {
            "all".to_string()
        } else {
            rf_core::php::to_php_string(&obj.args)
        };
        if !obj.has_src() {
            if !inline_style_tag.is_empty() {
                if self.do_concat {
                    self.print_html.push_str(&inline_style_tag);
                } else {
                    echo(ctx, &inline_style_tag);
                }
            }
            return true;
        }
        let href = self.css_href(ctx, &obj.src, &obj.ver, handle);
        if href.is_empty() {
            return true;
        }
        let rel = if obj.extra.get("alt").is_some_and(rf_core::php::truthy) {
            "alternate stylesheet"
        } else {
            "stylesheet"
        };
        let title = obj
            .extra
            .get("title")
            .map(rf_core::php::to_php_string)
            .unwrap_or_default();
        let title_attr = if rf_core::php::truthy(&json!(title)) {
            format!(" title='{}'", esc::esc_attr(&title))
        } else {
            String::new()
        };
        let mut tag = format!(
            "<link rel='{rel}' id='{}-css'{title_attr} href='{href}' media='{}' />\n",
            esc::esc_attr(handle),
            esc::esc_attr(&media)
        );
        if has_filter(ctx, "style_loader_tag") {
            tag = rf_core::php::to_php_string(&apply_filters(
                ctx,
                "style_loader_tag",
                json!(tag),
                &[json!(handle), json!(href), json!(media)],
            ));
        }
        let rtl = obj.extra.get("rtl").cloned().unwrap_or(Value::Bool(false));
        if self.text_direction == "rtl" && rf_core::php::truthy(&rtl) {
            let ver_v = json!(ver);
            let rtl_href = if rtl.is_boolean() || rtl.as_str() == Some("replace") {
                let suffix = obj
                    .extra
                    .get("suffix")
                    .map(rf_core::php::to_php_string)
                    .unwrap_or_default();
                self.css_href(ctx, &obj.src, &ver_v, &format!("{handle}-rtl"))
                    .replace(&format!("{suffix}.css"), &format!("-rtl{suffix}.css"))
            } else {
                self.css_href(ctx, &rtl, &ver_v, &format!("{handle}-rtl"))
            };
            let mut rtl_tag = format!(
                "<link rel='{rel}' id='{}-rtl-css'{title_attr} href='{rtl_href}' media='{}' />\n",
                esc::esc_attr(handle),
                esc::esc_attr(&media)
            );
            if has_filter(ctx, "style_loader_tag") {
                rtl_tag = rf_core::php::to_php_string(&apply_filters(
                    ctx,
                    "style_loader_tag",
                    json!(rtl_tag),
                    &[json!(handle), json!(rtl_href), json!(media)],
                ));
            }
            if rtl.as_str() == Some("replace") {
                tag = rtl_tag;
            } else {
                tag.push_str(&rtl_tag);
            }
        }
        if self.do_concat {
            self.print_html.push_str(&tag);
            self.print_html.push_str(&inline_style_tag);
        } else {
            echo(ctx, &tag);
            self.print_inline_style(ctx, handle, true);
        }
        true
    }

    /// `_print_styles()` — the `load-styles.php` link, concatenated inline CSS, pending HTML.
    pub fn print_concatenated(&mut self, ctx: &Ctx) {
        let settings = crate::loader::script_concat_settings(ctx);
        let zip = if settings.compress_css {
            if ctx.cfg().constant_bool("ENFORCE_GZIP", false) {
                "gzip"
            } else {
                "1"
            }
        } else {
            "0"
        };
        let concat = self.concat.trim_matches([',', ' ']).to_string();
        if !concat.is_empty() {
            let dir = &self.text_direction;
            let ver = &self.default_version;
            let concat_source_url = format!("css-inline-concat-{concat}");
            let mut concatenated = String::new();
            for (key, chunk) in crate::scripts::str_split(&concat, 128).iter().enumerate() {
                concatenated.push_str(&format!("&load%5Bchunk_{key}%5D={chunk}"));
            }
            let href = format!(
                "{}/wp-admin/load-styles.php?c={zip}&dir={dir}{concatenated}&ver={ver}",
                self.base_url
            );
            echo(
                ctx,
                &format!(
                    "<link rel='stylesheet' href='{}' media='all' />\n",
                    esc::esc_attr(&href)
                ),
            );
            if !self.print_code.is_empty() {
                let contents = format!(
                    "\n{}\n/*# sourceURL={} */\n",
                    self.print_code,
                    esc::rawurlencode(&concat_source_url)
                );
                echo(ctx, &format!("{}\n", tags::style_tag(None, &contents)));
            }
        }
        if !self.print_html.is_empty() {
            echo(ctx, &self.print_html);
        }
    }
}

// =========================================================================================

/// Holder for the per-request `$wp_styles` global.
#[derive(Default)]
pub struct StylesGlobal(Option<Rc<RefCell<WpStyles>>>);

/// Whether `$wp_styles` has been instantiated this request.
pub fn wp_styles_instantiated(ctx: &Ctx) -> bool {
    ctx.st::<StylesGlobal>().borrow().0.is_some()
}

/// `wp_styles()` — the per-request instance (`wp_default_styles` applied).
pub fn wp_styles(ctx: &Ctx) -> Rc<RefCell<WpStyles>> {
    if let Some(s) = ctx.st::<StylesGlobal>().borrow().0.clone() {
        return s;
    }
    let template = crate::registry::styles_template(ctx);
    let rc = Rc::new(RefCell::new(template));
    ctx.st::<StylesGlobal>().borrow_mut().0 = Some(rc.clone());
    {
        let mut s = rc.borrow_mut();
        crate::registry::run_styles_initializers(ctx, &mut s);
    }
    rc
}

/// Run `f` with mutable access to `$wp_styles` (re-entrant calls get `default`).
pub fn with_styles<R>(ctx: &Ctx, default: R, f: impl FnOnce(&mut WpStyles) -> R) -> R {
    let rc = wp_styles(ctx);

    match rc.try_borrow_mut() {
        Ok(mut s) => f(&mut s),
        Err(_) => {
            tracing::warn!("rf-assets: re-entrant access to $wp_styles ignored");
            default
        }
    }
}

/// `wp_register_style( $handle, $src, $deps, $ver, $media )`. `src` `""` = `false`.
pub fn wp_register_style(
    ctx: &Ctx,
    handle: &str,
    src: &str,
    deps: &[&str],
    ver: Value,
    media: &str,
) -> bool {
    let src = if src.is_empty() {
        Value::Bool(false)
    } else {
        json!(src)
    };
    with_styles(ctx, false, |s| s.add(handle, src, deps, ver, json!(media)))
}

/// `wp_enqueue_style( $handle, $src, $deps, $ver, $media )`.
pub fn wp_enqueue_style(
    ctx: &Ctx,
    handle: &str,
    src: &str,
    deps: &[&str],
    ver: Value,
    media: &str,
) {
    with_styles(ctx, (), |s| {
        if !src.is_empty() {
            let (h, _) = split_handle(handle);
            s.add(h, json!(src), deps, ver, json!(media));
        }
        s.enqueue(handle);
    })
}

/// `wp_enqueue_style( $handle )` for a registered handle.
pub fn wp_enqueue_style_handle(ctx: &Ctx, handle: &str) {
    with_styles(ctx, (), |s| s.enqueue(handle))
}

/// `wp_dequeue_style()`.
pub fn wp_dequeue_style(ctx: &Ctx, handle: &str) {
    with_styles(ctx, (), |s| s.dequeue(handle))
}

/// `wp_deregister_style()`.
pub fn wp_deregister_style(ctx: &Ctx, handle: &str) {
    with_styles(ctx, (), |s| s.remove(&[handle]))
}

/// `wp_style_is( $handle, $status )`.
pub fn wp_style_is(ctx: &Ctx, handle: &str, status: &str) -> bool {
    with_styles(ctx, false, |s| s.query(handle, status))
}

/// `wp_style_add_data()`.
pub fn wp_style_add_data(ctx: &Ctx, handle: &str, key: &str, value: Value) -> bool {
    with_styles(ctx, false, |s| s.add_data(handle, key, value))
}

/// `wp_add_inline_style( $handle, $data )`.
pub fn wp_add_inline_style(ctx: &Ctx, handle: &str, data: &str) -> bool {
    let data = if data.to_ascii_lowercase().contains("</style>") {
        tracing::debug!("_doing_it_wrong: Do not pass <style> tags to wp_add_inline_style().");
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
            regex::Regex::new(r"(?is)<style[^>]*>(.*)</style>").unwrap()
        });
        RE.replace(data, "$1").trim().to_string()
    } else {
        data.to_string()
    };
    with_styles(ctx, false, |s| s.add_inline_style(handle, &data))
}

/// `wp_print_styles( $handles )`.
pub fn wp_print_styles(ctx: &Ctx, handles: Option<Vec<String>>) -> Vec<String> {
    let handles = handles.filter(|h| !h.is_empty());
    if handles.is_none() {
        rf_core::hooks::do_action(ctx, "wp_print_styles", &[]);
    }
    if !wp_styles_instantiated(ctx) && handles.is_none() {
        return Vec::new();
    }
    with_styles(ctx, Vec::new(), |s| s.do_items(ctx, handles, None))
}
