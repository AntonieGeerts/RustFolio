//! `WP_Scripts` (class-wp-scripts.php) and the `functions.wp-scripts.php` API.

use crate::dependencies::{
    DepKind, Dependencies, Dependency, absolutize, append_version, concat_ver, split_handle,
};
use crate::env;
use crate::esc;
use crate::output::echo;
use crate::tags::{self, attrs};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

const DELAYED_STRATEGIES: [&str; 2] = ["defer", "async"];
const PRIORITIES: [&str; 3] = ["low", "auto", "high"];

fn is_delayed_strategy(s: &str) -> bool {
    DELAYED_STRATEGIES.contains(&s)
}

fn is_valid_fetchpriority(v: &Value) -> bool {
    matches!(v, Value::String(s) if PRIORITIES.contains(&s.as_str()))
}

/// `WP_Scripts`.
#[derive(Debug, Clone, Default)]
pub struct WpScripts {
    pub deps: Dependencies,
    pub base_url: String,
    pub content_url: String,
    pub default_version: String,
    pub in_footer: Vec<String>,
    pub concat: String,
    pub concat_version: String,
    pub do_concat: bool,
    pub print_html: String,
    pub print_code: String,
    pub ext_handles: String,
    pub ext_version: String,
    pub default_dirs: Vec<String>,
    dependents_map: IndexMap<String, Vec<String>>,
}

impl WpScripts {
    /// An empty instance (no default scripts registered).
    pub fn new() -> Self {
        WpScripts {
            deps: Dependencies::new(DepKind::Scripts),
            ..Default::default()
        }
    }

    // ---- registry -------------------------------------------------------------------

    /// `WP_Dependencies::add()`. `src`: string or `false`; `ver`: string, `false`, `null`;
    /// `args`: `1` for the footer group or `null`.
    pub fn add(
        &mut self,
        handle: &str,
        src: Value,
        deps: &[&str],
        ver: Value,
        args: Value,
    ) -> bool {
        self.dependents_map.clear();
        self.deps.add(
            handle,
            src,
            deps.iter().map(|s| s.to_string()).collect(),
            ver,
            args,
        )
    }

    /// Convenience wrapper around [`WpScripts::add`] used by the default registrations:
    /// `src` `""` means `false`, `ver` `None` means `false`, `footer` sets `args = 1`.
    pub fn add_simple(
        &mut self,
        handle: &str,
        src: &str,
        deps: &[&str],
        ver: Option<&str>,
        footer: bool,
    ) -> bool {
        let src = if src.is_empty() {
            Value::Bool(false)
        } else {
            Value::String(src.into())
        };
        let ver = ver
            .map(|v| Value::String(v.into()))
            .unwrap_or(Value::Bool(false));
        self.add(
            handle,
            src,
            deps,
            ver,
            if footer { Value::from(1) } else { Value::Null },
        )
    }

    /// `WP_Dependencies::remove()`.
    pub fn remove(&mut self, handles: &[&str]) {
        self.dependents_map.clear();
        self.deps.remove(handles);
    }

    /// Registered item.
    pub fn registered(&self, handle: &str) -> Option<&Dependency> {
        self.deps.registered.get(handle).map(|a| a.as_ref())
    }

    /// `WP_Dependencies::get_data()` (`None` = `false`).
    pub fn get_data(&self, handle: &str, key: &str) -> Option<&Value> {
        self.deps.get_data(handle, key)
    }

    /// `WP_Scripts::add_data()` with validation of `strategy`, `fetchpriority`,
    /// `module_dependencies` and `conditional`.
    pub fn add_data(&mut self, handle: &str, key: &str, value: Value) -> bool {
        let Some(item) = self.deps.registered.get(handle) else {
            return false;
        };
        let has_src = item.has_src();
        let mut value = value;
        match key {
            "conditional" => {
                if let Some(d) = self.deps.get_mut(handle) {
                    d.deps.clear();
                }
                self.dependents_map.clear();
            }
            "strategy" => {
                let s = rf_core::php::to_php_string(&value);
                if rf_core::php::truthy(&value) && !is_delayed_strategy(&s) {
                    tracing::debug!(
                        "_doing_it_wrong: Invalid strategy `{s}` defined for `{handle}` during script registration."
                    );
                    return false;
                } else if !has_src && is_delayed_strategy(&s) {
                    tracing::debug!(
                        "_doing_it_wrong: Cannot supply a strategy `{s}` for script `{handle}` because it is an alias (it lacks a `src` value)."
                    );
                    return false;
                }
            }
            "fetchpriority" => {
                if !rf_core::php::truthy(&value) {
                    value = json!("auto");
                }
                if !is_valid_fetchpriority(&value) {
                    tracing::debug!(
                        "_doing_it_wrong: Invalid fetchpriority defined for `{handle}` during script registration."
                    );
                    return false;
                } else if !has_src {
                    tracing::debug!(
                        "_doing_it_wrong: Cannot supply a fetchpriority for script `{handle}` because it is an alias."
                    );
                    return false;
                }
            }
            "module_dependencies" => {
                let list = match &value {
                    Value::Array(a) => a.clone(),
                    Value::Object(m) => m.values().cloned().collect(),
                    _ => {
                        tracing::debug!(
                            "_doing_it_wrong: The value for \"module_dependencies\" must be an array for the \"{handle}\" script."
                        );
                        return false;
                    }
                };
                let sanitized: Vec<Value> = list
                    .into_iter()
                    .filter(|m| m.is_string() || m.get("id").is_some_and(|id| id.is_string()))
                    .collect();
                value = Value::Array(sanitized);
            }
            _ => {}
        }
        self.deps.add_data_raw(handle, key, value)
    }

    /// `WP_Scripts::add_inline_script()`.
    pub fn add_inline_script(&mut self, handle: &str, data: &str, position: &str) -> bool {
        if data.is_empty() {
            return false;
        }
        let position = if position == "after" {
            "after"
        } else {
            "before"
        };
        // PHP: `(array) $this->get_data( ... )` — a missing key yields `array( false )`.
        let mut script: Vec<Value> = match self.get_data(handle, position) {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::Null) => Vec::new(),
            None => vec![Value::Bool(false)],
            Some(other) => vec![other.clone()],
        };
        script.push(Value::String(data.to_string()));
        self.add_data(handle, position, Value::Array(script))
    }

    /// `WP_Scripts::localize()`.
    pub fn localize(&mut self, handle: &str, object_name: &str, l10n: Value) -> bool {
        let handle = if handle == "jquery" {
            "jquery-core"
        } else {
            handle
        };
        let mut l10n = l10n;
        let mut after: Option<String> = None;
        if let Value::Object(m) = &mut l10n
            && let Some(a) = m.shift_remove("l10n_print_after")
        {
            after = Some(rf_core::php::to_php_string(&a));
        }
        match &mut l10n {
            Value::Object(m) => {
                for v in m.values_mut() {
                    if let Some(s) = scalar_string(v) {
                        *v = Value::String(html_entity_decode(&s));
                    }
                }
            }
            Value::Array(a) => {
                for v in a.iter_mut() {
                    if let Some(s) = scalar_string(v) {
                        *v = Value::String(html_entity_decode(&s));
                    }
                }
            }
            Value::String(s) => {
                tracing::debug!(
                    "_doing_it_wrong: WP_Scripts::localize: The $l10n parameter must be an array."
                );
                *s = html_entity_decode(s);
            }
            Value::Bool(false) => {
                l10n = Value::Array(vec![Value::Bool(false)]);
            }
            _ => {}
        }
        let mut script = format!(
            "var {object_name} = {};",
            env::json_hex_tag_unescaped_slashes(&l10n)
        );
        if let Some(a) = after.filter(|a| !a.is_empty() && a != "0") {
            script.push_str(&format!("\n{a};"));
        }
        if let Some(data) = self.get_data(handle, "data")
            && rf_core::php::truthy(data)
        {
            script = format!("{}\n{script}", rf_core::php::to_php_string(data));
        }
        self.add_data(handle, "data", Value::String(script))
    }

    /// `WP_Scripts::set_translations()` (adds `wp-i18n` as a dependency).
    pub fn set_translations(&mut self, handle: &str, domain: &str, path: &str) -> bool {
        let Some(obj) = self.deps.get_mut(handle) else {
            return false;
        };
        if !obj.deps.iter().any(|d| d == "wp-i18n") {
            obj.deps.push("wp-i18n".into());
        }
        let r = obj.set_translations(domain, path);
        self.dependents_map.clear();
        r
    }

    /// `WP_Dependencies::enqueue()`.
    pub fn enqueue(&mut self, handle: &str) {
        self.deps.enqueue(&[handle.to_string()]);
    }

    /// `WP_Dependencies::dequeue()`.
    pub fn dequeue(&mut self, handle: &str) {
        self.deps.dequeue(&[handle.to_string()]);
    }

    /// `WP_Dependencies::query()` for boolean statuses.
    pub fn query(&mut self, handle: &str, status: &str) -> bool {
        self.deps.query(handle, status)
    }

    // ---- ordering ---------------------------------------------------------------------

    /// `WP_Scripts::all_deps()` (applies `print_scripts_array` on the top-level call).
    pub fn all_deps(
        &mut self,
        ctx: &Ctx,
        handles: &[String],
        recursion: bool,
        group: Option<i64>,
    ) -> bool {
        let r = self.deps.all_deps(handles, recursion, group);
        if !recursion {
            self.deps.filter_to_do(ctx, "print_scripts_array");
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

    /// `WP_Scripts::print_scripts()`.
    pub fn print_scripts(
        &mut self,
        ctx: &Ctx,
        handles: Option<Vec<String>>,
        group: Option<i64>,
    ) -> Vec<String> {
        self.do_items(ctx, handles, group)
    }

    /// `WP_Scripts::do_head_items()`.
    pub fn do_head_items(&mut self, ctx: &Ctx) -> Vec<String> {
        self.do_items(ctx, None, Some(0));
        self.deps.done.clone()
    }

    /// `WP_Scripts::do_footer_items()`.
    pub fn do_footer_items(&mut self, ctx: &Ctx) -> Vec<String> {
        self.do_items(ctx, None, Some(1));
        self.deps.done.clone()
    }

    /// `WP_Scripts::in_default_dir()`.
    pub fn in_default_dir(&self, src: &str) -> bool {
        if self.default_dirs.is_empty() {
            return true;
        }
        if src.starts_with("/wp-includes/js/l10n") {
            return false;
        }
        self.default_dirs
            .iter()
            .any(|d| src.starts_with(d.as_str()))
    }

    /// `WP_Scripts::reset()`.
    pub fn reset(&mut self) {
        self.do_concat = false;
        self.print_code.clear();
        self.concat.clear();
        self.concat_version.clear();
        self.print_html.clear();
        self.ext_version.clear();
        self.ext_handles.clear();
    }

    // ---- inline data ------------------------------------------------------------------

    /// `WP_Scripts::print_extra_script()` — returns the data (with sourceURL comment when
    /// not concatenating); prints it when `display`.
    pub fn print_extra_script(&self, ctx: &Ctx, handle: &str, display: bool) -> Option<String> {
        let output = self.get_data(handle, "data")?;
        if !rf_core::php::truthy(output) {
            return None;
        }
        let mut output = rf_core::php::to_php_string(output);
        if !self.do_concat {
            output.push_str(&format!(
                "\n//# sourceURL={}",
                esc::rawurlencode(&format!("{handle}-js-extra"))
            ));
        }
        if display {
            tags::wp_print_inline_script_tag(
                ctx,
                &output,
                attrs(&[("id", json!(format!("{handle}-js-extra")))]),
            );
        }
        Some(output)
    }

    /// `WP_Scripts::get_inline_script_data()`.
    pub fn get_inline_script_data(&self, handle: &str, position: &str) -> String {
        let data: Vec<String> = match self.get_data(handle, position) {
            Some(Value::Array(a)) if !a.is_empty() => {
                a.iter().map(rf_core::php::to_php_string).collect()
            }
            _ => return String::new(),
        };
        let mut data = data;
        data.push(format!(
            "//# sourceURL={}",
            esc::rawurlencode(&format!("{handle}-js-{position}"))
        ));
        data.join("\n").trim_matches('\n').to_string()
    }

    /// `WP_Scripts::get_inline_script_tag()`.
    pub fn get_inline_script_tag(&self, ctx: &Ctx, handle: &str, position: &str) -> String {
        let js = self.get_inline_script_data(handle, position);
        if js.is_empty() {
            return String::new();
        }
        tags::wp_get_inline_script_tag(
            ctx,
            &js,
            attrs(&[("id", json!(format!("{handle}-js-{position}")))]),
        )
    }

    /// `WP_Scripts::print_translations()` — the JS (without sourceURL when `display` is false).
    pub fn print_translations(&self, ctx: &Ctx, handle: &str, display: bool) -> Option<String> {
        let obj = self.deps.registered.get(handle)?;
        let domain = obj.textdomain.clone().filter(|d| !d.is_empty())?;
        let path = obj.translations_path.clone().unwrap_or_default();
        let json = crate::l10n::load_script_textdomain_for(ctx, self, handle, &domain, &path)?;
        let mut output = format!(
            "( function( domain, translations ) {{\n\tvar localeData = translations.locale_data[ domain ] || translations.locale_data.messages;\n\tlocaleData[\"\"].domain = domain;\n\twp.i18n.setLocaleData( localeData, domain );\n}} )( \"{domain}\", {json} );"
        );
        if display {
            output.push_str(&format!(
                "\n//# sourceURL={}",
                esc::rawurlencode(&format!("{handle}-js-translations"))
            ));
            tags::wp_print_inline_script_tag(
                ctx,
                &output,
                attrs(&[("id", json!(format!("{handle}-js-translations")))]),
            );
        }
        Some(output)
    }

    fn has_inline_script(&self, handle: &str, position: Option<&str>) -> bool {
        let t = |p: &str| self.get_data(handle, p).is_some_and(rf_core::php::truthy);
        match position {
            Some(p @ ("before" | "after")) => t(p),
            _ => t("before") || t("after"),
        }
    }

    // ---- strategies & priorities ------------------------------------------------------

    fn get_dependents(&mut self, handle: &str) -> Vec<String> {
        if let Some(d) = self.dependents_map.get(handle) {
            return d.clone();
        }
        let dependents: Vec<String> = self
            .deps
            .registered
            .iter()
            .filter(|(_, d)| d.deps.iter().any(|x| x == handle))
            .map(|(h, _)| h.clone())
            .collect();
        self.dependents_map
            .insert(handle.to_string(), dependents.clone());
        dependents
    }

    fn are_all_dependents_in_footer(&mut self, handle: &str) -> bool {
        for dep in self.get_dependents(handle) {
            if self.deps.groups.get(&dep) == Some(&0) {
                return false;
            }
        }
        true
    }

    fn get_eligible_loading_strategy(&mut self, handle: &str) -> String {
        let intended = self
            .get_data(handle, "strategy")
            .map(rf_core::php::to_php_string)
            .unwrap_or_default();
        if intended.is_empty() || intended == "0" {
            return String::new();
        }
        let initial = if intended == "defer" {
            Some(vec!["defer".to_string()])
        } else {
            None
        };
        let mut stored = IndexMap::new();
        let eligible =
            self.filter_eligible_strategies(handle, initial, HashSet::new(), &mut stored);
        if eligible.is_empty() {
            return String::new();
        }
        if eligible.iter().any(|s| s == "async") {
            "async".into()
        } else {
            "defer".into()
        }
    }

    fn filter_eligible_strategies(
        &mut self,
        handle: &str,
        eligible: Option<Vec<String>>,
        mut checked: HashSet<String>,
        stored: &mut IndexMap<String, Vec<String>>,
    ) -> Vec<String> {
        if let Some(r) = stored.get(handle) {
            return r.clone();
        }
        let mut eligible =
            eligible.unwrap_or_else(|| DELAYED_STRATEGIES.iter().map(|s| s.to_string()).collect());
        if checked.contains(handle) {
            return eligible;
        }
        checked.insert(handle.to_string());
        let Some(item) = self.deps.registered.get(handle) else {
            return eligible;
        };
        let is_alias = !item.has_src();
        if !self.deps.is_enqueued(handle) {
            return eligible;
        }
        let intended = self.get_data(handle, "strategy").cloned();
        let intended_truthy = intended.as_ref().is_some_and(rf_core::php::truthy);
        if !is_alias && !intended_truthy {
            return Vec::new();
        }
        if self.has_inline_script(handle, Some("after")) {
            return Vec::new();
        }
        if intended.as_ref().and_then(|v| v.as_str()) == Some("defer") {
            eligible = vec!["defer".into()];
        }
        for dependent in self.get_dependents(handle) {
            if eligible.is_empty() {
                return Vec::new();
            }
            eligible = self.filter_eligible_strategies(
                &dependent,
                Some(eligible),
                checked.clone(),
                stored,
            );
        }
        stored.insert(handle.to_string(), eligible.clone());
        eligible
    }

    fn get_highest_fetchpriority_with_dependents(
        &mut self,
        handle: &str,
        mut checked: HashSet<String>,
        stored: &mut IndexMap<String, &'static str>,
    ) -> Option<&'static str> {
        if let Some(r) = stored.get(handle) {
            return Some(r);
        }
        if checked.contains(handle) {
            return None;
        }
        checked.insert(handle.to_string());
        if !self.deps.is_enqueued(handle) {
            return None;
        }
        let fp = self
            .get_data(handle, "fetchpriority")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let fp = if is_valid_fetchpriority(&fp) {
            fp.as_str().unwrap_or("auto").to_string()
        } else {
            "auto".into()
        };
        let high = PRIORITIES.len() - 1;
        let mut highest = PRIORITIES.iter().position(|p| *p == fp).unwrap_or(0);
        if highest != high {
            for dependent in self.get_dependents(handle) {
                if let Some(dp) = self.get_highest_fetchpriority_with_dependents(
                    &dependent,
                    checked.clone(),
                    stored,
                ) {
                    highest = highest.max(PRIORITIES.iter().position(|p| *p == dp).unwrap_or(0));
                    if highest == high {
                        break;
                    }
                }
            }
        }
        stored.insert(handle.to_string(), PRIORITIES[highest]);
        Some(PRIORITIES[highest])
    }

    // ---- printing ---------------------------------------------------------------------

    /// `WP_Scripts::do_item()` — prints (or concatenates) one script.
    pub fn do_item(&mut self, ctx: &Ctx, handle: &str, group: Option<i64>) -> bool {
        let Some(obj) = self.deps.registered.get(handle).cloned() else {
            return false;
        };
        let handle_group = self.deps.groups.get(handle).copied().unwrap_or(0);
        if group == Some(0) && handle_group > 0 {
            self.in_footer.push(handle.to_string());
            return false;
        }
        if group.is_none() && self.in_footer.iter().any(|h| h == handle) {
            self.in_footer.retain(|h| h != handle);
        }
        if obj
            .extra
            .get("conditional")
            .is_some_and(rf_core::php::truthy)
        {
            return false;
        }
        let ver = concat_ver(&obj, &self.default_version, self.deps.args.get(handle));
        let src = obj.src_str();
        let strategy = self.get_eligible_loading_strategy(handle);
        let mut intended_strategy = self
            .get_data(handle, "strategy")
            .map(rf_core::php::to_php_string)
            .unwrap_or_default();
        if !is_delayed_strategy(&intended_strategy) {
            intended_strategy.clear();
        }
        if group == Some(0)
            && handle_group == 0
            && !intended_strategy.is_empty()
            && !is_delayed_strategy(&strategy)
            && self.are_all_dependents_in_footer(handle)
        {
            self.in_footer.push(handle.to_string());
            return false;
        }

        let before_script = self.get_inline_script_tag(ctx, handle, "before");
        let after_script = self.get_inline_script_tag(ctx, handle, "after");
        let inline_script_tag = format!("{before_script}{after_script}");
        let translations_stop_concat = obj
            .textdomain
            .as_ref()
            .is_some_and(|d| !d.is_empty() && d != "0");
        let mut translations = String::new();
        if let Some(mut t) = self.print_translations(ctx, handle, false) {
            t.push_str(&format!(
                "\n//# sourceURL={}",
                esc::rawurlencode(&format!("{handle}-js-translations"))
            ));
            translations = tags::wp_get_inline_script_tag(
                ctx,
                &t,
                attrs(&[("id", json!(format!("{handle}-js-translations")))]),
            );
        }

        if self.do_concat {
            let filtered_src = if has_filter(ctx, "script_loader_src") {
                apply_filters(ctx, "script_loader_src", obj.src.clone(), &[json!(handle)])
            } else {
                obj.src.clone()
            };
            let filtered_str = rf_core::php::to_php_string(&filtered_src);
            if filtered_src.is_string()
                && self.in_default_dir(&filtered_str)
                && (!before_script.is_empty()
                    || !after_script.is_empty()
                    || translations_stop_concat
                    || is_delayed_strategy(&strategy))
            {
                self.do_concat = false;
                // Print the so-far concatenated scripts right away to maintain the right order.
                self.print_concatenated(ctx);
                self.reset();
            } else if self.in_default_dir(&filtered_str) {
                if let Some(code) = self.print_extra_script(ctx, handle, false) {
                    self.print_code.push_str(&code);
                }
                self.concat.push_str(&format!("{handle},"));
                self.concat_version.push_str(&format!("{handle}{ver}"));
                return true;
            } else {
                self.ext_handles.push_str(&format!("{handle},"));
                self.ext_version.push_str(&format!("{handle}{ver}"));
            }
        }

        self.print_extra_script(ctx, handle, true);

        // A single item may alias a set of items, by having dependencies, but no source.
        if !obj.has_src() {
            if !inline_script_tag.is_empty() {
                if self.do_concat {
                    self.print_html.push_str(&inline_script_tag);
                } else {
                    echo(ctx, &inline_script_tag);
                }
            }
            return true;
        }

        let src = absolutize(&src, &self.base_url, &self.content_url);
        let added_args = self.deps.args.get(handle).cloned().unwrap_or_default();
        let src = append_version(&src, &obj.ver, &self.default_version, &added_args);
        let src = if has_filter(ctx, "script_loader_src") {
            rf_core::php::to_php_string(&apply_filters(
                ctx,
                "script_loader_src",
                json!(src),
                &[json!(handle)],
            ))
        } else {
            src
        };
        let src = esc::esc_url_raw(ctx, &src);
        if src.is_empty() {
            return true;
        }

        let mut attr = attrs(&[("src", json!(src)), ("id", json!(format!("{handle}-js")))]);
        if !strategy.is_empty() {
            attr.insert(strategy.clone(), Value::Bool(true));
        }
        if !intended_strategy.is_empty() {
            attr.insert("data-wp-strategy".into(), json!(intended_strategy));
        }
        let mut original_fp = obj
            .extra
            .get("fetchpriority")
            .cloned()
            .unwrap_or(Value::Null);
        if original_fp.is_null() || !is_valid_fetchpriority(&original_fp) {
            original_fp = json!("auto");
        }
        let original_fp = original_fp.as_str().unwrap_or("auto").to_string();
        let mut stored = IndexMap::new();
        let actual_fp = self
            .get_highest_fetchpriority_with_dependents(handle, HashSet::new(), &mut stored)
            .map(str::to_string)
            .unwrap_or_else(|| original_fp.clone());
        if actual_fp != "auto" {
            attr.insert("fetchpriority".into(), json!(actual_fp));
        }
        if original_fp != actual_fp {
            attr.insert("data-wp-fetchpriority".into(), json!(original_fp));
        }

        let mut tag = format!("{translations}{before_script}");
        tag.push_str(&tags::wp_get_script_tag(ctx, attr));
        tag.push_str(&after_script);
        if has_filter(ctx, "script_loader_tag") {
            tag = rf_core::php::to_php_string(&apply_filters(
                ctx,
                "script_loader_tag",
                json!(tag),
                &[json!(handle), json!(src)],
            ));
        }
        if self.do_concat {
            self.print_html.push_str(&tag);
        } else {
            echo(ctx, &tag);
        }
        true
    }

    /// `_print_scripts()` — prints the concatenated `load-scripts.php` tag and pending HTML.
    pub fn print_concatenated(&mut self, ctx: &Ctx) {
        let settings = crate::loader::script_concat_settings(ctx);
        let zip = if settings.compress_scripts {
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
            if !self.print_code.is_empty() {
                let code = format!(
                    "{}\n//# sourceURL={}",
                    self.print_code,
                    esc::rawurlencode(&format!("js-inline-concat-{concat}"))
                );
                tags::wp_print_inline_script_tag(ctx, &code, tags::Attrs::new());
            }
            let mut concatenated = String::new();
            for (key, chunk) in str_split(&concat, 128).iter().enumerate() {
                concatenated.push_str(&format!("&load%5Bchunk_{key}%5D={chunk}"));
            }
            let src = format!(
                "{}/wp-admin/load-scripts.php?c={zip}{concatenated}&ver={}",
                self.base_url, self.default_version
            );
            tags::wp_print_script_tag(ctx, attrs(&[("src", json!(src))]));
        }
        if !self.print_html.is_empty() {
            echo(ctx, &self.print_html);
        }
    }
}

/// PHP `str_split( $s, $n )` on bytes (handles are ASCII).
pub(crate) fn str_split(s: &str, n: usize) -> Vec<String> {
    let b = s.as_bytes();
    b.chunks(n)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect()
}

fn scalar_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(rf_core::php::to_php_string(v)),
        _ => None,
    }
}

/// `html_entity_decode( $s, ENT_QUOTES, 'UTF-8' )` for the entities that appear in
/// WordPress strings (named HTML 4 subset + numeric).
pub fn html_entity_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let b = s.as_bytes();
    while i < s.len() {
        if b[i] == b'&'
            && let Some(end) = s[i..].find(';').filter(|e| *e <= 12)
        {
            let ent = &s[i + 1..i + end];
            if let Some(c) = decode_entity(ent) {
                out.push_str(&c);
                i += end + 1;
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap_or('\0');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

fn decode_entity(ent: &str) -> Option<String> {
    if let Some(num) = ent.strip_prefix('#') {
        let code = if let Some(h) = num.strip_prefix(['x', 'X']) {
            u32::from_str_radix(h, 16).ok()?
        } else {
            num.parse().ok()?
        };
        return char::from_u32(code).map(|c| c.to_string());
    }
    let c = match ent {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" | "#039" => "'",
        "nbsp" => "\u{a0}",
        "hellip" => "\u{2026}",
        "ndash" => "\u{2013}",
        "mdash" => "\u{2014}",
        "lsquo" => "\u{2018}",
        "rsquo" => "\u{2019}",
        "ldquo" => "\u{201c}",
        "rdquo" => "\u{201d}",
        "laquo" => "\u{ab}",
        "raquo" => "\u{bb}",
        "copy" => "\u{a9}",
        "reg" => "\u{ae}",
        "trade" => "\u{2122}",
        "times" => "\u{d7}",
        "rarr" => "\u{2192}",
        "larr" => "\u{2190}",
        "uarr" => "\u{2191}",
        "darr" => "\u{2193}",
        "bull" => "\u{2022}",
        "middot" => "\u{b7}",
        "deg" => "\u{b0}",
        "euro" => "\u{20ac}",
        "pound" => "\u{a3}",
        "yen" => "\u{a5}",
        "cent" => "\u{a2}",
        "sect" => "\u{a7}",
        "para" => "\u{b6}",
        "iexcl" => "\u{a1}",
        "iquest" => "\u{bf}",
        "shy" => "\u{ad}",
        "minus" => "\u{2212}",
        "prime" => "\u{2032}",
        "Prime" => "\u{2033}",
        "thinsp" => "\u{2009}",
        "ensp" => "\u{2002}",
        "emsp" => "\u{2003}",
        "zwj" => "\u{200d}",
        "zwnj" => "\u{200c}",
        "lrm" => "\u{200e}",
        "rlm" => "\u{200f}",
        "sbquo" => "\u{201a}",
        "bdquo" => "\u{201e}",
        "dagger" => "\u{2020}",
        "Dagger" => "\u{2021}",
        "permil" => "\u{2030}",
        "lsaquo" => "\u{2039}",
        "rsaquo" => "\u{203a}",
        _ => return None,
    };
    Some(c.to_string())
}

// =========================================================================================
// Per-request instance and the functions.wp-scripts.php API.

/// Holder for the per-request `$wp_scripts` global.
#[derive(Default)]
pub struct ScriptsGlobal(Option<Rc<RefCell<WpScripts>>>);

/// Whether `$wp_scripts` has been instantiated this request.
pub fn wp_scripts_instantiated(ctx: &Ctx) -> bool {
    ctx.st::<ScriptsGlobal>().borrow().0.is_some()
}

/// `wp_scripts()` — the per-request instance, created from the boot template and
/// initialised with request-dependent registrations (`wp_default_scripts` action).
pub fn wp_scripts(ctx: &Ctx) -> Rc<RefCell<WpScripts>> {
    if let Some(s) = ctx.st::<ScriptsGlobal>().borrow().0.clone() {
        return s;
    }
    let template = crate::registry::scripts_template(ctx);
    let rc = Rc::new(RefCell::new(template));
    ctx.st::<ScriptsGlobal>().borrow_mut().0 = Some(rc.clone());
    {
        let mut s = rc.borrow_mut();
        crate::registry::run_scripts_initializers(ctx, &mut s);
    }
    rc
}

/// Run `f` with mutable access to `$wp_scripts`; returns `default` (with a warning) if the
/// instance is already borrowed (re-entrant call from a filter callback).
pub fn with_scripts<R>(ctx: &Ctx, default: R, f: impl FnOnce(&mut WpScripts) -> R) -> R {
    let rc = wp_scripts(ctx);

    match rc.try_borrow_mut() {
        Ok(mut s) => f(&mut s),
        Err(_) => {
            tracing::warn!("rf-assets: re-entrant access to $wp_scripts ignored");
            default
        }
    }
}

/// `_wp_scripts_maybe_doing_it_wrong()` — only logs.
fn maybe_doing_it_wrong(ctx: &Ctx, function: &str, handle: &str) {
    use rf_core::hooks::did_action;
    if did_action(ctx, "init") > 0
        || did_action(ctx, "wp_enqueue_scripts") > 0
        || did_action(ctx, "admin_enqueue_scripts") > 0
        || did_action(ctx, "login_enqueue_scripts") > 0
    {
        return;
    }
    tracing::trace!(
        "_doing_it_wrong: {function}: Scripts and styles should not be registered or enqueued until the init hooks ({handle})."
    );
}

/// Arguments of `wp_register_script()` / `wp_enqueue_script()` (`$args`).
#[derive(Debug, Clone, Default)]
pub struct ScriptArgs {
    pub in_footer: bool,
    pub strategy: Option<String>,
    pub fetchpriority: Option<String>,
    pub module_dependencies: Option<Value>,
}

impl ScriptArgs {
    /// Footer args (`true` passed as the legacy `$in_footer`).
    pub fn footer() -> Self {
        ScriptArgs {
            in_footer: true,
            ..Default::default()
        }
    }
    /// From a PHP-style `$args` value (bool or array).
    pub fn from_value(v: &Value) -> Self {
        match v {
            Value::Object(m) => ScriptArgs {
                in_footer: m.get("in_footer").is_some_and(rf_core::php::truthy),
                strategy: m
                    .get("strategy")
                    .filter(|v| rf_core::php::truthy(v))
                    .map(rf_core::php::to_php_string),
                fetchpriority: m
                    .get("fetchpriority")
                    .filter(|v| rf_core::php::truthy(v))
                    .map(rf_core::php::to_php_string),
                module_dependencies: m
                    .get("module_dependencies")
                    .filter(|v| rf_core::php::truthy(v))
                    .cloned(),
            },
            other => ScriptArgs {
                in_footer: rf_core::php::truthy(other),
                ..Default::default()
            },
        }
    }
    fn is_empty(&self) -> bool {
        !self.in_footer
            && self.strategy.is_none()
            && self.fetchpriority.is_none()
            && self.module_dependencies.is_none()
    }
}

/// `_wp_scripts_add_args_data()`.
fn add_args_data(s: &mut WpScripts, handle: &str, args: &ScriptArgs) {
    if args.in_footer {
        s.add_data(handle, "group", Value::from(1));
    }
    if let Some(st) = &args.strategy {
        s.add_data(handle, "strategy", json!(st));
    }
    if let Some(fp) = &args.fetchpriority {
        s.add_data(handle, "fetchpriority", json!(fp));
    }
    if let Some(md) = &args.module_dependencies {
        s.add_data(handle, "module_dependencies", md.clone());
        let deferred = args.strategy.as_deref() == Some("defer");
        if !args.in_footer && !deferred {
            tracing::debug!(
                "_doing_it_wrong: script {handle} with module_dependencies must be in the footer or deferred"
            );
        }
    }
}

/// `wp_register_script( $handle, $src, $deps, $ver, $args )`. `src` `""` = `false`;
/// `ver`: `Value::Bool(false)` (default version), `Value::Null` (none) or a string.
pub fn wp_register_script(
    ctx: &Ctx,
    handle: &str,
    src: &str,
    deps: &[&str],
    ver: Value,
    args: ScriptArgs,
) -> bool {
    maybe_doing_it_wrong(ctx, "wp_register_script", handle);
    let src = if src.is_empty() {
        Value::Bool(false)
    } else {
        json!(src)
    };
    with_scripts(ctx, false, |s| {
        let r = s.add(handle, src, deps, ver, Value::Null);
        add_args_data(s, handle, &args);
        r
    })
}

/// `wp_enqueue_script( $handle, $src, $deps, $ver, $args )`.
pub fn wp_enqueue_script(
    ctx: &Ctx,
    handle: &str,
    src: &str,
    deps: &[&str],
    ver: Value,
    args: ScriptArgs,
) {
    maybe_doing_it_wrong(ctx, "wp_enqueue_script", handle);
    with_scripts(ctx, (), |s| {
        if !src.is_empty() || !args.is_empty() {
            let (h, _) = split_handle(handle);
            if !src.is_empty() {
                s.add(h, json!(src), deps, ver, Value::Null);
            }
            if !args.is_empty() {
                add_args_data(s, h, &args);
            }
        }
        s.enqueue(handle);
    })
}

/// `wp_enqueue_script( $handle )` for an already registered handle.
pub fn wp_enqueue_script_handle(ctx: &Ctx, handle: &str) {
    wp_enqueue_script(
        ctx,
        handle,
        "",
        &[],
        Value::Bool(false),
        ScriptArgs::default(),
    );
}

/// `wp_dequeue_script()`.
pub fn wp_dequeue_script(ctx: &Ctx, handle: &str) {
    with_scripts(ctx, (), |s| s.dequeue(handle));
}

/// `wp_deregister_script()` (refuses core handles in the admin like WordPress).
pub fn wp_deregister_script(ctx: &Ctx, handle: &str) {
    let current = rf_core::hooks::current_filter(ctx).unwrap_or_default();
    if (env::is_admin(ctx) && current != "admin_enqueue_scripts")
        || (env::pagenow(ctx) == "wp-login.php" && current != "login_enqueue_scripts")
    {
        const NOT_ALLOWED: &[&str] = &[
            "jquery",
            "jquery-core",
            "jquery-migrate",
            "jquery-ui-core",
            "jquery-ui-accordion",
            "jquery-ui-autocomplete",
            "jquery-ui-button",
            "jquery-ui-datepicker",
            "jquery-ui-dialog",
            "jquery-ui-draggable",
            "jquery-ui-droppable",
            "jquery-ui-menu",
            "jquery-ui-mouse",
            "jquery-ui-position",
            "jquery-ui-progressbar",
            "jquery-ui-resizable",
            "jquery-ui-selectable",
            "jquery-ui-slider",
            "jquery-ui-sortable",
            "jquery-ui-spinner",
            "jquery-ui-tabs",
            "jquery-ui-tooltip",
            "jquery-ui-widget",
            "underscore",
            "backbone",
        ];
        if NOT_ALLOWED.contains(&handle) {
            tracing::debug!(
                "_doing_it_wrong: Do not deregister the {handle} script in the administration area."
            );
            return;
        }
    }
    with_scripts(ctx, (), |s| s.remove(&[handle]));
}

/// `wp_script_is( $handle, $status )`.
pub fn wp_script_is(ctx: &Ctx, handle: &str, status: &str) -> bool {
    with_scripts(ctx, false, |s| s.query(handle, status))
}

/// `wp_script_add_data()`.
pub fn wp_script_add_data(ctx: &Ctx, handle: &str, key: &str, value: Value) -> bool {
    with_scripts(ctx, false, |s| s.add_data(handle, key, value))
}

/// `wp_add_inline_script( $handle, $data, $position )`.
pub fn wp_add_inline_script(ctx: &Ctx, handle: &str, data: &str, position: &str) -> bool {
    maybe_doing_it_wrong(ctx, "wp_add_inline_script", handle);
    let data = if data.to_ascii_lowercase().contains("</script>") {
        tracing::debug!("_doing_it_wrong: Do not pass <script> tags to wp_add_inline_script().");
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
            regex::Regex::new(r"(?is)<script[^>]*>(.*)</script>").unwrap()
        });
        RE.replace(data, "$1").trim().to_string()
    } else {
        data.to_string()
    };
    with_scripts(ctx, false, |s| s.add_inline_script(handle, &data, position))
}

/// `wp_localize_script( $handle, $object_name, $l10n )`.
pub fn wp_localize_script(ctx: &Ctx, handle: &str, object_name: &str, l10n: Value) -> bool {
    with_scripts(ctx, false, |s| s.localize(handle, object_name, l10n))
}

/// `wp_set_script_translations( $handle, $domain, $path )`.
pub fn wp_set_script_translations(ctx: &Ctx, handle: &str, domain: &str, path: &str) -> bool {
    if !wp_scripts_instantiated(ctx) {
        return false;
    }
    with_scripts(ctx, false, |s| s.set_translations(handle, domain, path))
}

/// `wp_print_scripts( $handles )` — fires `wp_print_scripts`, prints and returns the done list.
pub fn wp_print_scripts(ctx: &Ctx, handles: Option<Vec<String>>) -> Vec<String> {
    rf_core::hooks::do_action(ctx, "wp_print_scripts", &[]);
    let handles = handles.filter(|h| !h.is_empty());
    if !wp_scripts_instantiated(ctx) && handles.is_none() {
        return Vec::new();
    }
    with_scripts(ctx, Vec::new(), |s| s.do_items(ctx, handles, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_decode() {
        assert_eq!(html_entity_decode("Crunching&hellip;"), "Crunching\u{2026}");
        assert_eq!(
            html_entity_decode("&#8220;%s&#8221; x"),
            "\u{201c}%s\u{201d} x"
        );
        assert_eq!(html_entity_decode("Next &gt;"), "Next >");
        assert_eq!(html_entity_decode("a & b"), "a & b");
    }

    #[test]
    fn split() {
        assert_eq!(str_split("abcde", 2), vec!["ab", "cd", "e"]);
    }
}
