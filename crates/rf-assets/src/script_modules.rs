//! `WP_Script_Modules` (class-wp-script-modules.php) and the script-modules.php API.

use crate::env;
use crate::esc;
use crate::output::echo;
use crate::tags::{self, attrs};
use indexmap::{IndexMap, IndexSet};
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};
use std::cell::RefCell;
use std::rc::Rc;

const PRIORITIES: [&str; 3] = ["low", "auto", "high"];

/// A script module dependency (`id` + `static`/`dynamic` import).
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleDependency {
    pub id: String,
    /// `static` or `dynamic`.
    pub import: String,
}

impl ModuleDependency {
    pub fn static_(id: &str) -> Self {
        ModuleDependency {
            id: id.into(),
            import: "static".into(),
        }
    }
    pub fn dynamic(id: &str) -> Self {
        ModuleDependency {
            id: id.into(),
            import: "dynamic".into(),
        }
    }
    /// Parse a PHP dependency entry (string or `array( 'id' => ..., 'import' => ... )`).
    pub fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::String(s) => Some(ModuleDependency::static_(s)),
            Value::Object(m) => {
                let id = m.get("id")?.as_str()?.to_string();
                let import = if m.get("import").and_then(|v| v.as_str()) == Some("dynamic") {
                    "dynamic"
                } else {
                    "static"
                };
                Some(ModuleDependency {
                    id,
                    import: import.into(),
                })
            }
            _ => None,
        }
    }
}

/// A registered script module.
#[derive(Debug, Clone)]
pub struct ScriptModule {
    pub src: String,
    /// `false` → WordPress version, `null` → none, string → that version.
    pub version: Value,
    pub dependencies: Vec<ModuleDependency>,
    pub in_footer: bool,
    pub fetchpriority: String,
    pub textdomain: Option<String>,
    pub translations_path: Option<String>,
}

/// Registration arguments (`in_footer`, `fetchpriority`).
#[derive(Debug, Clone, Default)]
pub struct ModuleArgs {
    pub in_footer: bool,
    pub fetchpriority: Option<String>,
}

/// `WP_Script_Modules`.
#[derive(Debug, Clone, Default)]
pub struct WpScriptModules {
    pub registered: IndexMap<String, ScriptModule>,
    pub queue: Vec<String>,
    pub done: Vec<String>,
    a11y_available: bool,
    dependents_map: IndexMap<String, Vec<String>>,
    modules_with_missing_dependencies: Vec<String>,
}

impl WpScriptModules {
    pub fn new() -> Self {
        Self::default()
    }

    /// `WP_Script_Modules::register()`.
    pub fn register(
        &mut self,
        id: &str,
        src: &str,
        deps: Vec<ModuleDependency>,
        version: Value,
        args: ModuleArgs,
    ) {
        if id.is_empty() {
            tracing::debug!("_doing_it_wrong: Non-empty string required for id.");
            return;
        }
        if self.registered.contains_key(id) {
            return;
        }
        let fetchpriority = match args.fetchpriority {
            Some(p) if PRIORITIES.contains(&p.as_str()) => p,
            Some(p) => {
                tracing::debug!(
                    "_doing_it_wrong: Invalid fetchpriority `{p}` defined for `{id}` during script registration."
                );
                "auto".into()
            }
            None => "auto".into(),
        };
        self.dependents_map.clear();
        self.registered.insert(
            id.to_string(),
            ScriptModule {
                src: src.to_string(),
                version,
                dependencies: deps,
                in_footer: args.in_footer,
                fetchpriority,
                textdomain: None,
                translations_path: None,
            },
        );
    }

    /// `WP_Script_Modules::get_queue()`.
    pub fn get_queue(&self) -> Vec<String> {
        self.queue.clone()
    }

    /// `WP_Script_Modules::set_fetchpriority()`.
    pub fn set_fetchpriority(&mut self, id: &str, priority: &str) -> bool {
        let Some(m) = self.registered.get_mut(id) else {
            return false;
        };
        let p = if priority.is_empty() {
            "auto"
        } else {
            priority
        };
        if !PRIORITIES.contains(&p) {
            return false;
        }
        m.fetchpriority = p.into();
        true
    }

    /// `WP_Script_Modules::set_in_footer()`.
    pub fn set_in_footer(&mut self, id: &str, in_footer: bool) -> bool {
        match self.registered.get_mut(id) {
            Some(m) => {
                m.in_footer = in_footer;
                true
            }
            None => false,
        }
    }

    /// `WP_Script_Modules::enqueue()`.
    pub fn enqueue(
        &mut self,
        id: &str,
        src: &str,
        deps: Vec<ModuleDependency>,
        version: Value,
        args: ModuleArgs,
    ) {
        if id.is_empty() {
            return;
        }
        if !self.queue.iter().any(|q| q == id) {
            self.queue.push(id.to_string());
        }
        if !self.registered.contains_key(id) && !src.is_empty() {
            self.register(id, src, deps, version, args);
        }
    }

    /// `WP_Script_Modules::dequeue()`.
    pub fn dequeue(&mut self, id: &str) {
        self.queue.retain(|q| q != id);
    }

    /// `WP_Script_Modules::deregister()`.
    pub fn deregister(&mut self, id: &str) {
        self.dequeue(id);
        self.registered.shift_remove(id);
        self.dependents_map.clear();
    }

    /// `WP_Script_Modules::set_translations()`.
    pub fn set_translations(&mut self, id: &str, domain: &str, path: &str) -> bool {
        match self.registered.get_mut(id) {
            Some(m) => {
                m.textdomain = Some(domain.into());
                m.translations_path = Some(path.into());
                true
            }
            None => false,
        }
    }

    /// `WP_Script_Modules::get_registered()`.
    pub fn get_registered(&self, id: &str) -> Option<&ScriptModule> {
        self.registered.get(id)
    }

    fn get_highest_fetchpriority(&self, ids: &[String]) -> &'static str {
        let high = PRIORITIES.len() - 1;
        let mut highest = 0;
        for id in ids {
            if let Some(m) = self.registered.get(id) {
                highest = highest.max(
                    PRIORITIES
                        .iter()
                        .position(|p| *p == m.fetchpriority)
                        .unwrap_or(0),
                );
                if highest == high {
                    break;
                }
            }
        }
        PRIORITIES[highest]
    }

    /// `WP_Script_Modules::get_dependencies()` — ids in discovery order.
    pub fn get_dependencies(&self, ids: &[String], import_types: &[&str]) -> Vec<String> {
        let mut all: IndexSet<String> = IndexSet::new();
        let mut queue: std::collections::VecDeque<String> = ids.iter().cloned().collect();
        while let Some(id) = queue.pop_front() {
            let Some(m) = self.registered.get(&id) else {
                continue;
            };
            for d in &m.dependencies {
                if !all.contains(&d.id)
                    && import_types.contains(&d.import.as_str())
                    && self.registered.contains_key(&d.id)
                {
                    all.insert(d.id.clone());
                    queue.push_back(d.id.clone());
                }
            }
        }
        all.into_iter().collect()
    }

    fn get_dependents(&mut self, id: &str) -> Vec<String> {
        if let Some(d) = self.dependents_map.get(id) {
            return d.clone();
        }
        let deps: Vec<String> = self
            .registered
            .iter()
            .filter(|(_, m)| m.dependencies.iter().any(|d| d.id == id))
            .map(|(k, _)| k.clone())
            .collect();
        self.dependents_map.insert(id.to_string(), deps.clone());
        deps
    }

    fn get_recursive_dependents(&mut self, id: &str) -> Vec<String> {
        let mut dependents: IndexSet<String> = IndexSet::new();
        let mut queue: std::collections::VecDeque<String> =
            std::collections::VecDeque::from([id.to_string()]);
        let mut processed: IndexSet<String> = IndexSet::new();
        while let Some(cur) = queue.pop_front() {
            if !self.registered.contains_key(&cur) || processed.contains(&cur) {
                continue;
            }
            processed.insert(cur.clone());
            for d in self.get_dependents(&cur) {
                if dependents.insert(d.clone()) {
                    queue.push_back(d);
                }
            }
        }
        dependents.into_iter().collect()
    }

    /// `WP_Script_Modules::get_sorted_dependencies()`.
    pub fn get_sorted_dependencies(
        &mut self,
        ids: &[String],
        import_types: &[&str],
    ) -> Vec<String> {
        let mut sorted: Vec<String> = Vec::new();
        for id in ids {
            self.sort_item_dependencies(id, import_types, &mut sorted);
        }
        let mut seen = IndexSet::new();
        sorted
            .into_iter()
            .filter(|s| seen.insert(s.clone()))
            .collect()
    }

    fn sort_item_dependencies(
        &mut self,
        id: &str,
        import_types: &[&str],
        sorted: &mut Vec<String>,
    ) -> bool {
        if sorted.iter().any(|s| s == id) {
            return true;
        }
        let Some(m) = self.registered.get(id) else {
            return false;
        };
        let dependency_ids: Vec<String> = m
            .dependencies
            .iter()
            .filter(|d| import_types.contains(&d.import.as_str()))
            .map(|d| d.id.clone())
            .collect();
        let missing: Vec<&String> = dependency_ids
            .iter()
            .filter(|d| !self.registered.contains_key(d.as_str()))
            .collect();
        if !missing.is_empty() {
            if !self
                .modules_with_missing_dependencies
                .iter()
                .any(|m| m == id)
            {
                tracing::debug!(
                    "_doing_it_wrong: The script module with the ID \"{id}\" was enqueued with dependencies that are not registered."
                );
                self.modules_with_missing_dependencies.push(id.to_string());
            }
            return false;
        }
        for dep in &dependency_ids {
            if !self.sort_item_dependencies(dep, import_types, sorted) {
                return false;
            }
        }
        sorted.push(id.to_string());
        true
    }

    /// `WP_Script_Modules::get_src()` (applies `script_module_loader_src`).
    pub fn get_src(&self, ctx: &Ctx, id: &str) -> String {
        let Some(m) = self.registered.get(id) else {
            return String::new();
        };
        let mut src = m.src.clone();
        if !src.is_empty() {
            match &m.version {
                Value::Bool(false) => {
                    src = rf_core::util::add_query_arg(&[("ver", Some(env::wp_version()))], &src)
                }
                Value::Null => {}
                v => {
                    src = rf_core::util::add_query_arg(
                        &[("ver", Some(&rf_core::php::to_php_string(v)))],
                        &src,
                    )
                }
            }
        }
        if has_filter(ctx, "script_module_loader_src") {
            match apply_filters(ctx, "script_module_loader_src", json!(src), &[json!(id)]) {
                Value::String(s) => s,
                _ => String::new(),
            }
        } else {
            src
        }
    }

    /// `WP_Script_Modules::get_import_map()`.
    pub fn get_import_map(&mut self, ctx: &Ctx) -> IndexMap<String, String> {
        let mut classic_deps: Vec<String> = Vec::new();
        if crate::scripts::wp_scripts_instantiated(ctx) {
            let rc = crate::scripts::wp_scripts(ctx);
            if let Ok(scripts) = rc.try_borrow() {
                let mut handles: Vec<String> = scripts
                    .deps
                    .queue
                    .iter()
                    .chain(scripts.deps.to_do.iter())
                    .chain(scripts.deps.done.iter())
                    .cloned()
                    .collect();
                let mut processed: IndexSet<String> = IndexSet::new();
                while let Some(handle) = handles.pop() {
                    if processed.contains(&handle) || !scripts.deps.registered.contains_key(&handle)
                    {
                        continue;
                    }
                    processed.insert(handle.clone());
                    if let Some(Value::Array(mods)) =
                        scripts.get_data(&handle, "module_dependencies")
                    {
                        for m in mods {
                            let id = match m {
                                Value::String(s) => s.clone(),
                                Value::Object(o) => match o.get("id").and_then(|v| v.as_str()) {
                                    Some(s) => s.to_string(),
                                    None => continue,
                                },
                                _ => continue,
                            };
                            if self.registered.contains_key(&id) {
                                classic_deps.push(id);
                            } else {
                                tracing::debug!(
                                    "_doing_it_wrong: script {handle} has unregistered module dependency {id}"
                                );
                            }
                        }
                    }
                    if let Some(d) = scripts.deps.registered.get(&handle) {
                        for dep in &d.deps {
                            if !processed.contains(dep) {
                                handles.push(dep.clone());
                            }
                        }
                    }
                }
            }
        }
        let mut seed = self.queue.clone();
        seed.extend(classic_deps.iter().cloned());
        let mut ids: IndexSet<String> = classic_deps.into_iter().collect();
        for d in self.get_dependencies(&seed, &["static", "dynamic"]) {
            ids.insert(d);
        }
        let mut imports = IndexMap::new();
        for id in ids {
            let src = self.get_src(ctx, &id);
            if !src.is_empty() {
                imports.insert(id, src);
            }
        }
        imports
    }

    /// `WP_Script_Modules::print_import_map()`.
    pub fn print_import_map(&mut self, ctx: &Ctx) {
        let imports = self.get_import_map(ctx);
        if imports.is_empty() {
            return;
        }
        let map = json!({ "imports": imports });
        tags::wp_print_inline_script_tag(
            ctx,
            &env::json_hex_tag_unescaped_slashes(&map),
            attrs(&[("type", json!("importmap")), ("id", json!("wp-importmap"))]),
        );
    }

    fn print_script_module(&mut self, ctx: &Ctx, id: &str) {
        if self.done.iter().any(|d| d == id) || !self.queue.iter().any(|q| q == id) {
            return;
        }
        self.done.push(id.to_string());
        let src = self.get_src(ctx, id);
        if src.is_empty() {
            return;
        }
        let mut a = attrs(&[
            ("type", json!("module")),
            ("src", json!(src)),
            ("id", json!(format!("{id}-js-module"))),
        ]);
        let own = self
            .registered
            .get(id)
            .map(|m| m.fetchpriority.clone())
            .unwrap_or_else(|| "auto".into());
        let dependents = self.get_recursive_dependents(id);
        let mut ids = vec![id.to_string()];
        ids.extend(
            self.queue
                .iter()
                .filter(|q| dependents.contains(q))
                .cloned(),
        );
        let fp = self.get_highest_fetchpriority(&ids);
        if fp != "auto" {
            a.insert("fetchpriority".into(), json!(fp));
        }
        if fp != own {
            a.insert("data-wp-fetchpriority".into(), json!(own));
        }
        tags::wp_print_script_tag(ctx, a);
    }

    /// `WP_Script_Modules::print_head_enqueued_script_modules()`.
    pub fn print_head_enqueued_script_modules(&mut self, ctx: &Ctx) {
        let queue = self.queue.clone();
        'outer: for id in self.get_sorted_dependencies(&queue, &["static", "dynamic"]) {
            let Some(m) = self.registered.get(&id) else {
                continue;
            };
            if m.in_footer {
                continue;
            }
            for dep in self.get_dependencies(std::slice::from_ref(&id), &["static", "dynamic"]) {
                if self.queue.contains(&dep)
                    && self.registered.get(&dep).is_some_and(|d| d.in_footer)
                {
                    continue 'outer;
                }
            }
            self.print_script_module(ctx, &id);
        }
    }

    /// `WP_Script_Modules::print_enqueued_script_modules()`.
    pub fn print_enqueued_script_modules(&mut self, ctx: &Ctx) {
        let queue = self.queue.clone();
        for id in self.get_sorted_dependencies(&queue, &["static", "dynamic"]) {
            self.print_script_module(ctx, &id);
        }
    }

    /// `WP_Script_Modules::print_script_module_preloads()`.
    pub fn print_script_module_preloads(&mut self, ctx: &Ctx) {
        let queue = self.queue.clone();
        for id in self.get_sorted_dependencies(&queue, &["static"]) {
            if self.queue.contains(&id) {
                continue;
            }
            let src = self.get_src(ctx, &id);
            if src.is_empty() {
                continue;
            }
            let enqueued_dependents: Vec<String> = self
                .get_recursive_dependents(&id)
                .into_iter()
                .filter(|d| self.queue.contains(d))
                .collect();
            let highest = self.get_highest_fetchpriority(&enqueued_dependents);
            let own = self
                .registered
                .get(&id)
                .map(|m| m.fetchpriority.clone())
                .unwrap_or_else(|| "auto".into());
            let mut out = format!(
                "<link rel=\"modulepreload\" href=\"{}\" id=\"{}\"",
                esc::esc_url(ctx, &src),
                esc::esc_attr(&format!("{id}-js-modulepreload"))
            );
            if highest != "auto" {
                out.push_str(&format!(" fetchpriority=\"{}\"", esc::esc_attr(highest)));
            }
            if highest != own && own != "auto" {
                out.push_str(&format!(
                    " data-wp-fetchpriority=\"{}\"",
                    esc::esc_attr(&own)
                ));
            }
            out.push_str(">\n");
            echo(ctx, &out);
        }
    }

    /// `WP_Script_Modules::print_script_module_translations()`.
    pub fn print_script_module_translations(&mut self, ctx: &Ctx) {
        let queue = self.queue.clone();
        for id in self.get_sorted_dependencies(&queue, &["static", "dynamic"]) {
            let Some(m) = self.registered.get(&id) else {
                continue;
            };
            let domain = m.textdomain.clone().unwrap_or_else(|| "default".into());
            let path = m.translations_path.clone().unwrap_or_default();
            let src = m.src.clone();
            let Some(json_t) =
                crate::l10n::load_script_module_textdomain(ctx, &id, &src, &domain, &path)
            else {
                continue;
            };
            let func = "( domain, translations ) => {\n\tconst localeData = translations.locale_data[ domain ] || translations.locale_data.messages;\n\tlocaleData[\"\"].domain = domain;\n\twp.i18n.setLocaleData( localeData, domain );\n}";
            let script_id = format!("wp-script-module-translation-data-{id}");
            let output = format!(
                "( {func} )( {}, {json_t} );\n//# sourceURL={}",
                env::json_hex_tag_unescaped_slashes(&json!(domain)),
                esc::rawurlencode(&script_id)
            );
            if !crate::scripts::wp_script_is(ctx, "wp-i18n", "done") {
                crate::scripts::with_scripts(ctx, (), |s| {
                    s.do_items(ctx, Some(vec!["wp-i18n".into()]), None);
                });
            }
            tags::wp_print_inline_script_tag(ctx, &output, attrs(&[("id", json!(script_id))]));
        }
    }

    /// `WP_Script_Modules::print_script_module_data()`.
    pub fn print_script_module_data(&mut self, ctx: &Ctx) {
        let mut modules: IndexSet<String> = IndexSet::new();
        for id in self.queue.clone() {
            if id == "@wordpress/a11y" {
                self.a11y_available = true;
            }
            modules.insert(id);
        }
        for id in self.get_import_map(ctx).into_keys() {
            if id == "@wordpress/a11y" {
                self.a11y_available = true;
            }
            modules.insert(id);
        }
        for id in modules {
            let hook = format!("script_module_data_{id}");
            if !has_filter(ctx, &hook) {
                continue;
            }
            let data = apply_filters(ctx, &hook, Value::Array(vec![]), &[]);
            let non_empty = match &data {
                Value::Object(m) => !m.is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => false,
            };
            if non_empty {
                let flags = rf_core::util::JsonFlags {
                    hex_tag: true,
                    unescaped_slashes: true,
                    unescaped_unicode: true,
                    ..Default::default()
                };
                let mut json_s = rf_core::util::php_json_encode(&env::php_json_value(data), flags);
                // JSON_UNESCAPED_LINE_TERMINATORS: U+2028/2029 stay literal (already the case).
                json_s = json_s
                    .replace("\\u2028", "\u{2028}")
                    .replace("\\u2029", "\u{2029}");
                tags::wp_print_inline_script_tag(
                    ctx,
                    &json_s,
                    attrs(&[
                        ("type", json!("application/json")),
                        ("id", json!(format!("wp-script-module-data-{id}"))),
                    ]),
                );
            }
        }
    }

    /// `WP_Script_Modules::print_a11y_script_module_html()`.
    pub fn print_a11y_script_module_html(&self, ctx: &Ctx) {
        if !self.a11y_available {
            return;
        }
        echo(
            ctx,
            &format!(
                "<div style=\"position:absolute;margin:-1px;padding:0;height:1px;width:1px;overflow:hidden;clip-path:inset(50%);border:0;word-wrap:normal !important;\"><p id=\"a11y-speak-intro-text\" class=\"a11y-speak-intro-text\" hidden>{}</p><div id=\"a11y-speak-assertive\" class=\"a11y-speak-region\" aria-live=\"assertive\" aria-relevant=\"additions text\" aria-atomic=\"true\"></div><div id=\"a11y-speak-polite\" class=\"a11y-speak-region\" aria-live=\"polite\" aria-relevant=\"additions text\" aria-atomic=\"true\"></div></div>",
                env::esc_html__(ctx, "Notifications")
            ),
        );
    }
}

// =========================================================================================

/// Holder for the per-request `$wp_script_modules` global.
#[derive(Default)]
pub struct ScriptModulesGlobal(Option<Rc<RefCell<WpScriptModules>>>);

/// `wp_script_modules()` — the per-request instance. The default modules are registered when
/// `$wp_scripts` is instantiated (`wp_default_script_modules()` runs on `wp_default_scripts`).
pub fn wp_script_modules(ctx: &Ctx) -> Rc<RefCell<WpScriptModules>> {
    if let Some(s) = ctx.st::<ScriptModulesGlobal>().borrow().0.clone() {
        return s;
    }
    let rc = Rc::new(RefCell::new(WpScriptModules::new()));
    ctx.st::<ScriptModulesGlobal>().borrow_mut().0 = Some(rc.clone());
    {
        let mut m = rc.borrow_mut();
        crate::registry::run_modules_initializers(ctx, &mut m);
    }
    rc
}

/// Set when `$wp_scripts` was instantiated (registering the default modules) while
/// `$wp_script_modules` was borrowed; the registration then runs when the borrow ends.
#[derive(Default)]
pub(crate) struct PendingDefaultModules(pub bool);

/// Run `f` with mutable access to `$wp_script_modules`.
pub fn with_script_modules<R>(
    ctx: &Ctx,
    default: R,
    f: impl FnOnce(&mut WpScriptModules) -> R,
) -> R {
    let rc = wp_script_modules(ctx);

    match rc.try_borrow_mut() {
        Ok(mut m) => {
            let r = f(&mut m);
            let pending = std::mem::take(&mut ctx.st::<PendingDefaultModules>().borrow_mut().0);
            if pending {
                crate::registry::wp_default_script_modules(ctx, &mut m);
            }
            r
        }
        Err(_) => {
            tracing::warn!("rf-assets: re-entrant access to $wp_script_modules ignored");
            default
        }
    }
}

/// `wp_register_script_module()`.
pub fn wp_register_script_module(
    ctx: &Ctx,
    id: &str,
    src: &str,
    deps: Vec<ModuleDependency>,
    version: Value,
    args: ModuleArgs,
) {
    with_script_modules(ctx, (), |m| m.register(id, src, deps, version, args))
}

/// `wp_enqueue_script_module()`.
pub fn wp_enqueue_script_module(
    ctx: &Ctx,
    id: &str,
    src: &str,
    deps: Vec<ModuleDependency>,
    version: Value,
    args: ModuleArgs,
) {
    with_script_modules(ctx, (), |m| m.enqueue(id, src, deps, version, args))
}

/// `wp_enqueue_script_module( $id )` for a registered module.
pub fn wp_enqueue_script_module_id(ctx: &Ctx, id: &str) {
    wp_enqueue_script_module(
        ctx,
        id,
        "",
        Vec::new(),
        Value::Bool(false),
        ModuleArgs::default(),
    )
}

/// `wp_dequeue_script_module()`.
pub fn wp_dequeue_script_module(ctx: &Ctx, id: &str) {
    with_script_modules(ctx, (), |m| m.dequeue(id))
}

/// `wp_deregister_script_module()`.
pub fn wp_deregister_script_module(ctx: &Ctx, id: &str) {
    with_script_modules(ctx, (), |m| m.deregister(id))
}

/// `wp_set_script_module_translations()`.
pub fn wp_set_script_module_translations(ctx: &Ctx, id: &str, domain: &str, path: &str) -> bool {
    with_script_modules(ctx, false, |m| m.set_translations(id, domain, path))
}

/// `wp_enqueue_block_editor_script_modules()`.
pub fn wp_enqueue_block_editor_script_modules(ctx: &Ctx) {
    wp_enqueue_script_module_id(ctx, "@wordpress/latex-to-mathml/loader");
}

/// Script modules marked as compatible with client-side navigation
/// (`WP_Interactivity_API::add_client_navigation_support_to_script_module()`).
#[derive(Default, Debug)]
pub struct ClientNavigationModules(pub IndexSet<String>);

/// `wp_interactivity()->add_client_navigation_support_to_script_module( $id )`.
pub fn add_client_navigation_support_to_script_module(ctx: &Ctx, id: &str) {
    ctx.st::<ClientNavigationModules>()
        .borrow_mut()
        .0
        .insert(id.to_string());
}

/// `WP_Interactivity_API::add_load_on_client_navigation_attribute_to_script_modules()`
/// (`wp_script_attributes` filter callback).
pub fn add_load_on_client_navigation_attribute_to_script_modules(
    ctx: &Ctx,
    attributes: Value,
) -> Value {
    let Value::Object(mut a) = attributes else {
        return attributes;
    };
    let is_module = a.get("type").and_then(|v| v.as_str()) == Some("module");
    if let (true, Some(id)) = (
        is_module,
        a.get("id").and_then(|v| v.as_str()).map(str::to_string),
    ) {
        let base = id.strip_suffix("-js-module").unwrap_or(&id).to_string();
        if ctx
            .st::<ClientNavigationModules>()
            .borrow()
            .0
            .contains(&base)
        {
            a.insert(
                "data-wp-router-options".into(),
                json!(rf_core::util::wp_json_encode(
                    &json!({"loadOnClientNavigation": true})
                )),
            );
        }
    }
    Value::Object(a)
}
