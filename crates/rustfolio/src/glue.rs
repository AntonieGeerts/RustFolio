//! Integration glue: connects the pluggable slots the crates expose to each other.
//!
//! Wave-1 crates only depend on rf-core, so wherever WordPress calls a function that lives in
//! a sibling crate they expose a slot (registry struct with `Arc<dyn Fn>` / fn pointers, a
//! `set_*` function, or an invented `rf_*` hook). [`wire`] fills those slots at boot;
//! [`finalize`] copies registrations that several crates keep their own view of.
//!
//! | Slot (crate) | Implementation |
//! |---|---|
//! | `rf_core::options::OptionSanitizer` | `rf_formatting::sanitize::sanitize_option` (records settings errors; more complete than rf-schema's) |
//! | `rf_formatting::util::CapabilityChecker` | `rf_models::capabilities::current_user_can` |
//! | `rf_themejson::theme_json::CurrentUserCanHook` | `rf_models::capabilities::current_user_can` |
//! | `rf_auth::UserUpdater` | `rf_models::users::wp_update_user` |
//! | `rf_themejson::resolver::ThemeJsonTranslatorHook` | rf-l10n `_x()` |
//! | `gettext*` filters used by rf-formatting / rf-assets / rf-schema `__()` | rf-l10n bridge filters ([`gettext_bridge`]) |
//! | `rf_models::users::date_create::DateCreateBridge` | rf-l10n timelib `date_create()` |
//! | `rf_models::posts::insert::ContentBridges::current_theme_supports` | [`current_theme_supports`] (rf-theme) |
//! | `rf_blocks::BlockHookPoints` | kses/safecss/sanitize_text_field/esc_url/wpautop (rf-formatting), Interactivity SSR (rf-html), get_post/get_post_meta (rf-models), global `$post` (rf-query, [`wave2`]) |
//! | rf-blocks bindings `core/post-meta`, `core/post-data`, `core/term-data` | ports of `wp-includes/block-bindings/*.php` over rf-models, rf-query (`get_the_date()`) and rf-rewrite (`get_term_link()`) |
//! | `rf_assets::env::AssetProviders` | nonces (rf-auth), locales/word count/script translations (rf-l10n), theme facts + global styles (rf-themejson), current screen `is_block_editor` (rf-admin), shortcode tags (rf-formatting), user meta (rf-models); block types/styles and style-engine stores are read by rf-assets from rf-blocks / rf-themejson directly |
//! | `rf_blocks::BlockAssetRegistry` (non-core block assets, `without_core()`) | rf-assets styles/scripts/modules initializers |
//! | `rf_blocks::BlockHookPoints::asset_queue` (block asset enqueues) | rf-assets' WP_Styles / WP_Scripts / WP_Script_Modules queues |
//! | hooks `rf_wp_filter_kses`, `rf_verify_unfiltered_html_comment_nonce`, `rf_kses_force_comment_filters` (rf-models) | rf-formatting kses / rf-auth nonces |
//! | hook `rf_wp_hash_password` (rf-models) | `rf_auth::wp_hash_password` |
//! | hook `rf_is_rtl` (rf-auth `wp_die`) | `rf_l10n::is_rtl` |
//! | hook `rf_interactivity_router_region_processed` (rf-html) | prints `print_router_markup()` on `wp_footer` |
//! | `_wp_footnotes_kses_init` (post.php, owned by nobody) | ported here |
//! | `rf_schema::l10n::set_translator` (per request) | [`install_schema_translator`] (rf-l10n), called by the bootstrap for installing requests |
//! | every wave-2 slot (rf-query `LinkProvider` / `ThemeBridge`, rf-rewrite `RewriteBridges`, rf-theme `ThemeSlots`, rf-media `MediaBridges` / `AsyncUploadBridges`, rf-rest `RestBridges` + `MediaHandler`, rf-login `LoginBridges`, rf-admin `AdminSlots`, rf-xmlrpc `XmlrpcBridges`, `ContentBridges` permalink / page templates / get_posts / `$post` / `$content_width`, hooks `rf_url_to_postid`, `rf_comments_per_page_query_var`) | [`wave2`] (ownership decisions in its module docs) |
//!
//! Request facts (rf-l10n `RequestEnv`, rf-auth `RequestFlags`, rf-assets
//! `AssetsRequestFlags`) are synced from `ctx.env()` by [`sync_request_flags`]; the main
//! query's `is_feed()` / `is_embed()` by [`sync_query_flags`] once the query ran.
//!
//! The wave-1 TODO list of this module is closed: everything it listed is wired in
//! [`wave2`] or owned by the wave-2 crate itself (`rest_api_init` / `wp_cron` on `init`,
//! theme text domains, `check_theme_switched`, block support `apply`s, admin providers).
//! Wave-3 slots (front controller, comment template, block library, widgets, menus, REST
//! site controllers, admin screens) are wired in [`wave3`]. Still open: the REST image
//! editor (`MediaHandler::edit_media_item`) and the pattern directory
//! (`ThemeSlots::remote_patterns`).

use rf_core::hooks::has_filter;
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::sync::Arc;

pub mod wave2;
pub mod wave3;

/// Install every slot implementation (called by [`crate::boot::register_all`] after all
/// crates registered, before `rf_blocks::init`).
pub fn wire(b: &mut AppBuilder) {
    wire_options_and_caps(b);
    wire_l10n(b);
    wire_models(b);
    wire_rf_hooks(b);
    wire_blocks(b);
    wire_assets(b);
    install_footnotes_kses(b);
    wave2::wire(b);
    wave3::wire(b);
}

// ---------------------------------------------------------------------------------------
// Options, capabilities, users.

fn wire_options_and_caps(b: &mut AppBuilder) {
    // sanitize_option(): rf-formatting's port is complete (all branches, add_settings_error()
    // like WordPress); rf-schema's is a reduced copy for the installer.
    b.ext.insert(rf_core::options::OptionSanitizer(Arc::new(
        |ctx: &Ctx, name: &str, value: Value| {
            rf_formatting::sanitize::sanitize_option(ctx, name, &value)
        },
    )));
    rf_formatting::util::set_capability_checker(b, |ctx, cap| {
        rf_models::capabilities::current_user_can(ctx, cap, &[])
    });
    rf_themejson::theme_json::set_current_user_can(b, |ctx, cap| {
        rf_models::capabilities::current_user_can(ctx, cap, &[])
    });
    b.registry::<rf_auth::UserUpdater>()
        .set(|ctx, data| rf_models::users::wp_update_user(ctx, &Value::Object(data.clone())));
}

fn wire_models(b: &mut AppBuilder) {
    // WP_Date_Query: the complete timelib port.
    b.registry::<rf_models::users::date_create::DateCreateBridge>()
        .date_create = Some(date_create_local);
    let cb = b.registry::<rf_models::posts::insert::ContentBridges>();
    cb.current_theme_supports = Some(current_theme_supports);
    // get_permalink / get_page_templates / get_posts / $post / $content_width: see
    // [`wave2::wire`].
}

/// `date_create( $s, wp_timezone() )` as a site-local date-time (for `WP_Date_Query`).
fn date_create_local(ctx: &Ctx, s: &str) -> Option<chrono::NaiveDateTime> {
    let tz = rf_l10n::wp_timezone(ctx);
    let now = (
        ctx.request_time,
        ((ctx.request_time_float.fract()) * 1e6) as u32,
    );
    let dt = rf_l10n::timelib::date_create(s, &tz, now)?;
    let local = dt.with_timezone(tz).format("Y-m-d H:i:s");
    chrono::NaiveDateTime::parse_from_str(&local, "%Y-%m-%d %H:%M:%S").ok()
}

/// `current_theme_supports( $feature, ...$args )` (rf-theme's `$_wp_theme_features`, with
/// the per-feature argument checks and the `current_theme_supports-{$feature}` filter).
pub fn current_theme_supports(ctx: &Ctx, feature: &str, args: &[Value]) -> bool {
    rf_theme::supports::current_theme_supports(ctx, feature, args)
}

// ---------------------------------------------------------------------------------------
// Localization.

/// Per-request re-entrancy guard of the gettext bridge.
#[derive(Default)]
struct GettextBridgeGuard(bool);

fn guarded<T>(ctx: &Ctx, f: impl FnOnce() -> T) -> T {
    let st = ctx.st::<GettextBridgeGuard>();
    st.borrow_mut().0 = true;
    let r = f();
    st.borrow_mut().0 = false;
    r
}

fn in_bridge(ctx: &Ctx) -> bool {
    ctx.st::<GettextBridgeGuard>().borrow().0
}

fn domain_has_translations(ctx: &Ctx, domain: &str) -> bool {
    rf_l10n::get_translations_for_domain(ctx, domain) == rf_l10n::DomainTranslations::Translations
}

fn arg(a: &[Value], i: usize) -> String {
    a.get(i).map(to_php_string).unwrap_or_default()
}

/// The gettext bridge. rf-formatting, rf-assets (and rf-schema without a translator)
/// translate by applying the `gettext*` filters to the *untranslated* text, expecting
/// "rf-l10n to hook those filters". The bridge runs first (`i32::MIN`), like the lookup in
/// PHP's `translate()` that happens before the filters: it replaces the original text with
/// rf-l10n's *raw* translation, so every other callback sees the translated text exactly
/// once, as in WordPress.
///
/// rf-l10n's own `__()` & co. look the string up first and then apply the same filters; the
/// bridge recognizes those calls (the value is no longer the original) and does nothing.
/// rf-l10n has no public filter-less lookup, so the raw translation is obtained by calling
/// rf-l10n with the `gettext*` callbacks of the tag (and its per-domain variant) suspended
/// ([`without_filters`]). With an `en_US` site (no translations loaded) it is a cheap no-op.
pub fn gettext_bridge(b: &mut AppBuilder) {
    const ID: &str = "rustfolio::gettext_bridge";
    // The bridge leaves rf-l10n's own `__()` results unchanged (see above).
    b.registry::<rf_theme::supports::InitialThemeFeaturesCache>().transparent_gettext_callbacks.push(ID.to_string());
    b.hooks.add_filter("gettext", ID, i32::MIN, |ctx, v, a| {
        let (text, domain) = (arg(a, 0), arg(a, 1));
        if !bridge_applies(ctx, &v, &text, &domain)
            || !rf_l10n::has_translation(ctx, &text, &domain, None)
        {
            return v;
        }
        Value::String(raw_translation(
            ctx,
            &["gettext", &format!("gettext_{domain}")],
            || rf_l10n::translate(ctx, &text, &domain),
        ))
    });
    b.hooks
        .add_filter("gettext_with_context", ID, i32::MIN, |ctx, v, a| {
            let (text, context, domain) = (arg(a, 0), arg(a, 1), arg(a, 2));
            if !bridge_applies(ctx, &v, &text, &domain) {
                return v;
            }
            Value::String(raw_translation_x(ctx, &text, &context, &domain))
        });
    b.hooks.add_filter("ngettext", ID, i32::MIN, |ctx, v, a| {
        let (single, plural, domain) = (arg(a, 0), arg(a, 1), arg(a, 3));
        let n = a.get(2).map(rf_core::php::value_intval).unwrap_or(0);
        let english = if n == 1 { &single } else { &plural };
        if !bridge_applies(ctx, &v, english, &domain) {
            return v;
        }
        Value::String(raw_translation(
            ctx,
            &["ngettext", &format!("ngettext_{domain}")],
            || rf_l10n::_n(ctx, &single, &plural, n, &domain),
        ))
    });
    b.hooks
        .add_filter("ngettext_with_context", ID, i32::MIN, |ctx, v, a| {
            let (single, plural, context, domain) = (arg(a, 0), arg(a, 1), arg(a, 3), arg(a, 4));
            let n = a.get(2).map(rf_core::php::value_intval).unwrap_or(0);
            let english = if n == 1 { &single } else { &plural };
            if !bridge_applies(ctx, &v, english, &domain) {
                return v;
            }
            Value::String(raw_translation(
                ctx,
                &[
                    "ngettext_with_context",
                    &format!("ngettext_with_context_{domain}"),
                ],
                || rf_l10n::_nx(ctx, &single, &plural, n, &context, &domain),
            ))
        });
}

/// The bridge acts on calls made with the untranslated text for a domain that has
/// translations, and never inside its own lookups.
fn bridge_applies(ctx: &Ctx, v: &Value, original: &str, domain: &str) -> bool {
    !in_bridge(ctx) && v.as_str() == Some(original) && domain_has_translations(ctx, domain)
}

/// `$translations->translate( $text, $context )` without filters.
fn raw_translation_x(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    raw_translation(
        ctx,
        &[
            "gettext_with_context",
            &format!("gettext_with_context_{domain}"),
        ],
        || rf_l10n::_x(ctx, text, context, domain),
    )
}

/// Run an rf-l10n gettext call with the callbacks of `tags` suspended (and the bridge
/// guard set), i.e. its raw lookup.
fn raw_translation(ctx: &Ctx, tags: &[&str], f: impl FnOnce() -> String) -> String {
    guarded(ctx, || without_filters(ctx, tags, f))
}

/// Temporarily remove every callback of `tags` from the request hooks, run `f`, then put
/// them back in their original order. Safe inside a running `apply_filters()` of the same
/// tag: rf-core's WP_Hook iteration re-reads the list only between priorities.
pub fn without_filters<T>(ctx: &Ctx, tags: &[&str], f: impl FnOnce() -> T) -> T {
    let saved: Vec<(String, Vec<rf_core::hooks::HookEntry>)> = tags
        .iter()
        .filter(|t| has_filter(ctx, t))
        .map(|t| (t.to_string(), ctx.hooks.borrow().callbacks(t)))
        .collect();
    for (tag, entries) in &saved {
        let mut h = ctx.hooks.borrow_mut();
        for e in entries {
            h.remove_filter(tag, &e.id, Some(e.priority));
        }
    }
    let r = f();
    for (tag, entries) in saved {
        let mut h = ctx.hooks.borrow_mut();
        for e in entries {
            h.add_filter_arc(&tag, &e.id, e.priority, e.cb.clone());
        }
    }
    r
}

fn wire_l10n(b: &mut AppBuilder) {
    gettext_bridge(b);
    // theme.json strings (theme-i18n.json): the "$translations->translate()" step (no filters).
    rf_themejson::resolver::set_theme_json_translator(b, |ctx, text, context, domain| {
        if !domain_has_translations(ctx, domain) {
            return text.to_string();
        }
        raw_translation_x(ctx, text, context, domain)
    });
}

/// Install rf-l10n as the translator of rf-schema's installer strings for this request
/// (`wp_install()`, `populate_options()`, default content). rf-l10n's `__()`/`_x()` apply the
/// gettext filters themselves, as rf-schema's contract requires.
pub fn install_schema_translator(ctx: &Ctx) {
    rf_schema::l10n::set_translator(
        ctx,
        std::rc::Rc::new(|ctx: &Ctx, text: &str, context: &str| {
            guarded(ctx, || {
                if context.is_empty() {
                    rf_l10n::__(ctx, text, "default")
                } else {
                    rf_l10n::_x(ctx, text, context, "default")
                }
            })
        }),
    );
}

// ---------------------------------------------------------------------------------------
// Request flags.

/// Push the request facts in `ctx.env()` into the crates that keep their own per-request
/// copy (rf-l10n `RequestEnv`, rf-auth `RequestFlags`, rf-assets `AssetsRequestFlags`).
/// Called by the bootstrap; call again after changing `ctx.env_mut()` (e.g. the REST server
/// after `parse_request`).
pub fn sync_request_flags(ctx: &Ctx) {
    let env = ctx.env().clone();
    let blog_admin = env.is_admin
        && !env.is_network_admin
        && !env.is_user_admin
        && !env.doing_ajax
        && env.pagenow != "admin-post.php"
        && env.pagenow != "async-upload.php";
    rf_l10n::set_request_env(
        ctx,
        rf_l10n::RequestEnv {
            is_admin: Some(env.is_admin),
            is_network_admin: Some(env.is_network_admin),
            installing: Some(env.installing),
            pagenow: Some(env.pagenow.clone()),
            text_direction: None,
            local_package: None,
        },
    );
    rf_auth::request::update_request_flags(ctx, |f| {
        f.doing_ajax = Some(env.doing_ajax);
        f.rest_request = Some(env.rest_request);
        f.xmlrpc_request = Some(env.xmlrpc_request);
        f.is_admin = Some(env.is_admin);
        f.is_blog_admin = Some(blog_admin);
    });
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_admin = Some(env.is_admin);
        f.is_network_admin = Some(env.is_network_admin);
        f.is_rest = Some(env.rest_request);
        f.installing = Some(env.installing);
        f.pagenow = Some(env.pagenow.clone());
    });
}

/// Sync the main query's `is_feed()` / `is_embed()` into rf-auth's and rf-assets' request
/// flags (called by the front controller once `$wp->main()` ran the query).
pub fn sync_query_flags(ctx: &Ctx) {
    let is_feed = rf_query::conditionals::is_feed(ctx, &json!(""));
    let is_embed = rf_query::conditionals::is_embed(ctx);
    rf_auth::request::update_request_flags(ctx, |f| f.is_feed = is_feed);
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_feed = Some(is_feed);
        f.is_embed = Some(is_embed);
    });
}

// ---------------------------------------------------------------------------------------
// Invented rf_* hooks.

fn wire_rf_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    // rf-models wp_filter_comment(): `wp_filter_kses` on the comment content.
    h.add_filter("rf_wp_filter_kses", "wp_filter_kses", 10, |ctx, v, _| {
        Value::String(rf_formatting::kses::wp_filter_kses(ctx, &to_php_string(&v)))
    });
    // rf-models wp_handle_comment_submission(): wp_verify_nonce( $_POST['_wp_unfiltered_html_comment'], ... ).
    h.add_filter(
        "rf_verify_unfiltered_html_comment_nonce",
        "wp_verify_nonce",
        10,
        |ctx, _v, a| {
            let nonce = arg(a, 0);
            json!(rf_auth::wp_verify_nonce(ctx, &nonce, &arg(a, 1)).is_some())
        },
    );
    // ... and when it fails: kses_remove_filters(); kses_init_filters();
    // remove_filter( 'pre_comment_content', 'wp_filter_post_kses' ); add_filter( 'pre_comment_content', 'wp_filter_kses' );
    h.add_action(
        "rf_kses_force_comment_filters",
        "kses_force_comment_filters",
        10,
        |ctx, _| {
            rf_formatting::kses::kses_remove_filters(ctx);
            rf_formatting::kses::kses_init_filters(ctx);
            rf_core::hooks::remove_filter(ctx, "pre_comment_content", "wp_filter_post_kses", None);
            rf_core::hooks::add_filter(
                ctx,
                "pre_comment_content",
                "wp_filter_kses",
                10,
                |c, v, _| Value::String(rf_formatting::kses::wp_filter_kses(c, &to_php_string(&v))),
            );
        },
    );
    // rf-models wp_insert_user() & co.: the real wp_hash_password() (incl. its filters).
    h.add_filter(
        "rf_wp_hash_password",
        "wp_hash_password",
        10,
        |ctx, _v, a| Value::String(rf_auth::wp_hash_password(ctx, &arg(a, 0))),
    );
    // rf-auth wp_die(): is_rtl().
    h.add_filter("rf_is_rtl", "is_rtl", 10, |ctx, _v, _| {
        json!(rf_l10n::is_rtl(ctx))
    });
    // rf-html data-wp-router-region: add_action( 'wp_footer', array( $this, 'print_router_markup' ) ).
    h.add_action(
        "rf_interactivity_router_region_processed",
        "WP_Interactivity_API::router",
        10,
        |ctx, _| {
            rf_core::hooks::add_action(
                ctx,
                "wp_footer",
                "WP_Interactivity_API::print_router_markup",
                10,
                |ctx, _| {
                    ctx.echo(rf_html::interactivity::print_router_markup());
                },
            );
        },
    );
}

// ---------------------------------------------------------------------------------------
// Blocks.

fn text_fn(f: fn(&Ctx, &str) -> String) -> rf_blocks::hookpoints::TextFn {
    Arc::new(f)
}

fn wire_blocks(b: &mut AppBuilder) {
    {
        let hp = b.registry::<rf_blocks::BlockHookPoints>();
        hp.kses_post = Some(text_fn(rf_formatting::kses::wp_kses_post));
        hp.safecss_filter_attr = Some(text_fn(rf_formatting::kses::safecss_filter_attr));
        hp.sanitize_text_field = Some(text_fn(rf_formatting::sanitize::sanitize_text_field));
        hp.esc_url = Some(text_fn(rf_formatting::escape::esc_url));
        hp.interactivity_process_directives = Some(text_fn(
            rf_html::interactivity::wp_interactivity_process_directives,
        ));
        // `add_filter( 'the_content', 'wpautop' )` is registered by rf-formatting; rf_blocks::init
        // replaces it by a version honouring do_blocks()' suppression, using this callback.
        hp.wpautop = Some(Arc::new(|_ctx, s| rf_formatting::autop::wpautop(s, true)));
        hp.get_post = Some(Arc::new(|ctx, id| {
            if id <= 0 {
                return Value::Null;
            }
            match rf_models::posts::get_post(ctx, id as u64) {
                Ok(Some(p)) => p.to_value(),
                _ => Value::Null,
            }
        }));
        hp.get_post_meta = Some(Arc::new(|ctx, id, key| {
            if id <= 0 {
                return String::new();
            }
            rf_models::meta::get_post_meta_str(ctx, id as u64, key).unwrap_or_default()
        }));
        // get_stylesheet: rf-blocks' fallback (`stylesheet` option + filter) equals WordPress' until rf-theme.
        // current_post / set_current_post: rf-query. load_pattern_file: rf-theme.
    }
    rf_blocks::set_block_bindings_source_callback(
        b,
        "core/post-meta",
        Arc::new(bindings_post_meta),
    );
    rf_blocks::set_block_bindings_source_callback(
        b,
        "core/post-data",
        Arc::new(bindings_post_data),
    );
    rf_blocks::set_block_bindings_source_callback(
        b,
        "core/term-data",
        Arc::new(bindings_term_data),
    );
}

fn ctx_u64(block: &rf_blocks::Block, key: &str) -> u64 {
    block
        .context
        .get(key)
        .map(rf_core::php::absint)
        .unwrap_or(0)
}

/// The access check shared by the post sources: `( ! is_post_publicly_viewable( $post ) &&
/// ! current_user_can( 'read_post', $post_id ) ) || post_password_required( $post )`.
fn post_readable(ctx: &Ctx, post_id: u64) -> bool {
    let viewable = rf_models::posts::is_post_publicly_viewable(ctx, post_id).unwrap_or(false);
    if !viewable && !rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(post_id)])
    {
        return false;
    }
    !rf_models::posts::password::post_password_required(ctx, post_id).unwrap_or(true)
}

/// `_block_bindings_post_meta_get_value()`.
fn bindings_post_meta(
    ctx: &Ctx,
    args: &Map<String, Value>,
    block: &rf_blocks::Block,
    _attr: &str,
) -> Option<Value> {
    let key = args
        .get("key")
        .filter(|k| !rf_blocks::php_json::php_empty(k))
        .map(to_php_string)?;
    let post_id = ctx_u64(block, "postId");
    if post_id == 0 || !post_readable(ctx, post_id) {
        return None;
    }
    if rf_models::meta::is_protected_meta(ctx, &key, "post") {
        return None;
    }
    let post_type = block
        .context
        .get("postType")
        .map(to_php_string)
        .unwrap_or_default();
    let mut keys = rf_models::meta::get_registered_meta_keys(ctx, "post", &post_type);
    keys.extend(rf_models::meta::get_registered_meta_keys(ctx, "post", ""));
    if !keys.get(&key).is_some_and(|m| truthy(&m.show_in_rest)) {
        return None;
    }
    rf_models::meta::get_post_meta(ctx, post_id, &key, true).ok()
}

/// `get_the_date( $format, $post )` / `get_the_modified_date( $format, $post )` (rf-query).
fn post_time(ctx: &Ctx, post: &rf_models::Post, field: &str, format: &str) -> Option<String> {
    if field == "date" {
        rf_query::general_template::get_the_date(ctx, format, Some(post))
    } else {
        rf_query::general_template::get_the_modified_date(ctx, format, Some(post))
    }
}

/// `_block_bindings_post_data_get_value()`.
fn bindings_post_data(
    ctx: &Ctx,
    args: &Map<String, Value>,
    block: &rf_blocks::Block,
    _attr: &str,
) -> Option<Value> {
    let nonempty = |k: &str| {
        args.get(k)
            .filter(|v| !rf_blocks::php_json::php_empty(v))
            .map(to_php_string)
    };
    let field = nonempty("field").or_else(|| nonempty("key"))?;
    let is_nav = matches!(
        block.name.as_deref(),
        Some("core/navigation-link") | Some("core/navigation-submenu")
    );
    let post_id = if is_nav {
        block
            .attributes()
            .get("id")
            .map(rf_core::php::absint)
            .unwrap_or(0)
    } else {
        ctx_u64(block, "postId")
    };
    if post_id == 0 {
        return None;
    }
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    if !post_readable(ctx, post_id) {
        return None;
    }
    let post = post?;
    match field.as_str() {
        "date" => Some(json!(rf_formatting::escape::esc_attr(
            ctx,
            &post_time(ctx, &post, "date", "c").unwrap_or_default()
        ))),
        "modified" => {
            let m: i64 = post_time(ctx, &post, "modified", "U")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let d: i64 = post_time(ctx, &post, "date", "U")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if m > d {
                Some(json!(rf_formatting::escape::esc_attr(
                    ctx,
                    &post_time(ctx, &post, "modified", "c").unwrap_or_default()
                )))
            } else {
                Some(json!(""))
            }
        }
        "link" => rf_models::posts::insert::get_permalink(ctx, &post)
            .ok()
            .map(|l| json!(rf_formatting::escape::esc_url(ctx, &l))),
        _ => None,
    }
}

/// `get_term_link( $term )` (rf-rewrite).
fn term_link(ctx: &Ctx, term: &rf_models::Term, _tax: &rf_models::Taxonomy) -> String {
    wave2::get_term_link(ctx, term)
}

/// `_block_bindings_term_data_get_value()`.
fn bindings_term_data(
    ctx: &Ctx,
    args: &Map<String, Value>,
    block: &rf_blocks::Block,
    _attr: &str,
) -> Option<Value> {
    let field = args
        .get("field")
        .filter(|v| !rf_blocks::php_json::php_empty(v))
        .map(to_php_string)?;
    let is_nav = matches!(
        block.name.as_deref(),
        Some("core/navigation-link") | Some("core/navigation-submenu")
    );
    let (term_id, taxonomy) = if is_nav {
        let attrs = block.attributes();
        let t = attrs.get("type").map(to_php_string).unwrap_or_default();
        (
            attrs.get("id").map(rf_core::php::absint).unwrap_or(0),
            if t == "tag" {
                "post_tag".to_string()
            } else {
                t
            },
        )
    } else {
        (
            ctx_u64(block, "termId"),
            block
                .context
                .get("taxonomy")
                .map(to_php_string)
                .unwrap_or_default(),
        )
    };
    if term_id == 0 || taxonomy.is_empty() || taxonomy == "0" {
        return None;
    }
    let term = rf_models::terms::get_term(ctx, term_id, &taxonomy)
        .ok()
        .flatten()?;
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy);
    if !tax.as_ref().is_some_and(|t| t.publicly_queryable)
        && !rf_models::capabilities::current_user_can(ctx, "read", &[])
    {
        return None;
    }
    let esc = |s: &str| json!(rf_formatting::escape::esc_html(ctx, s));
    match field.as_str() {
        "id" => Some(esc(&term_id.to_string())),
        "name" => Some(esc(&term.name)),
        "link" => tax.map(|t| {
            json!(rf_formatting::escape::esc_url(
                ctx,
                &term_link(ctx, &term, &t)
            ))
        }),
        "slug" => Some(esc(&term.slug)),
        "description" => Some(json!(rf_formatting::kses::wp_kses_post(
            ctx,
            &term.description
        ))),
        "parent" => Some(esc(&term.parent.to_string())),
        "count" => Some(esc(&term.count.to_string())),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// Script loader.

fn wire_assets(b: &mut AppBuilder) {
        let p = rf_assets::env::providers_mut(b);
    p.create_nonce = Some(Arc::new(rf_auth::wp_create_nonce));
    p.is_block_theme = Some(Arc::new(rf_themejson::theme_env::wp_is_block_theme));
    // `$current_screen->is_block_editor()` read live from rf-admin's current screen (post.php
    // flips it after the screen is set up).
    p.block_editor_screen = Some(Arc::new(|ctx: &Ctx| {
        rf_admin::screen::get_current_screen(ctx).is_some_and(|s| s.borrow().is_block_editor)
    }));
    p.theme_has_theme_json = Some(Arc::new(rf_themejson::theme_env::wp_theme_has_theme_json));
    p.current_theme_supports = Some(Arc::new(|ctx, feature| {
        current_theme_supports(ctx, feature, &[])
    }));
    p.global_stylesheet = Some(Arc::new(rf_themejson::wp_get_global_stylesheet));
    p.add_global_styles_for_blocks = Some(Arc::new(|ctx| {
        let on_demand = rf_assets::loader::wp_should_load_block_assets_on_demand(ctx);
        let is_enqueued = |h: &str| rf_assets::styles::wp_style_is(ctx, h, "enqueued");
        for chunk in rf_themejson::global_styles::wp_add_global_styles_for_blocks(
            ctx,
            on_demand,
            &is_enqueued,
        ) {
            rf_assets::styles::wp_add_inline_style(ctx, "global-styles", &chunk.css);
        }
    }));
    p.locale = Some(Arc::new(rf_l10n::get_locale));
    p.user_locale = Some(Arc::new(|ctx| rf_l10n::get_user_locale(ctx, 0)));
    p.determine_locale = Some(Arc::new(rf_l10n::determine_locale));
    p.load_script_translations = Some(Arc::new(|ctx, handle, src, domain, path, is_module| {
        if is_module {
            rf_l10n::load_script_module_textdomain(ctx, handle, src, domain, path)
        } else {
            rf_l10n::load_script_textdomain(ctx, handle, src, domain, path)
        }
    }));
    p.word_count_type = Some(Arc::new(rf_l10n::wp_get_word_count_type));
    p.shortcode_tags = Some(Arc::new(rf_formatting::shortcodes::shortcode_tag_names));
    p.user_meta = Some(Arc::new(|ctx, user_id, key| {
        if user_id == 0 {
            return None;
        }
        let v = rf_models::users::get_user_meta(ctx, user_id, key, true);
        match &v {
            Value::String(s) if s.is_empty() => None,
            Value::Bool(false) | Value::Null => None,
            _ => Some(v),
        }
    }));
    // block_types / block_styles: rf-assets reads rf-blocks (boot + request registries);
    // style engine stores: rf-assets is a facade over rf-themejson's stores.
    // admin_menu_commands (rf-admin), custom_css / editor_styles / theme_root_name
    // (rf-theme) are installed by their crates.

    // Block assets enqueued while rendering blocks go straight into WP_Styles / WP_Scripts /
    // WP_Script_Modules (`wp_enqueue_style()` in `WP_Block::render()`), so they keep their
    // place among assets enqueued by shortcodes/embeds during the same render.
    b.registry::<rf_blocks::BlockHookPoints>().asset_queue = Some(Arc::new(BlockAssetQueue));
}

/// rf-assets' queues for rf-blocks ([`rf_blocks::BlockHookPoints::asset_queue`]).
struct BlockAssetQueue;

impl rf_blocks::BlockAssetQueue for BlockAssetQueue {
    fn is_enqueued(&self, ctx: &Ctx, kind: rf_blocks::BlockAssetKind, handle: &str) -> bool {
        use rf_blocks::BlockAssetKind as K;
        match kind {
            K::Style => rf_assets::styles::with_styles(ctx, false, |s| s.deps.queue.iter().any(|h| h == handle)),
            K::Script => rf_assets::scripts::with_scripts(ctx, false, |s| s.deps.queue.iter().any(|h| h == handle)),
            K::ScriptModule => rf_assets::script_modules::with_script_modules(ctx, false, |m| m.queue.iter().any(|h| h == handle)),
        }
    }
    fn enqueue(&self, ctx: &Ctx, kind: rf_blocks::BlockAssetKind, handle: &str) {
        use rf_blocks::BlockAssetKind as K;
        match kind {
            K::Style => rf_assets::styles::wp_enqueue_style_handle(ctx, handle),
            K::Script => rf_assets::scripts::wp_enqueue_script_handle(ctx, handle),
            K::ScriptModule => rf_assets::script_modules::wp_enqueue_script_module_id(ctx, handle),
        }
    }
    fn dequeue(&self, ctx: &Ctx, kind: rf_blocks::BlockAssetKind, handle: &str) {
        use rf_blocks::BlockAssetKind as K;
        match kind {
            K::Style => rf_assets::styles::wp_dequeue_style(ctx, handle),
            K::Script => rf_assets::scripts::wp_dequeue_script(ctx, handle),
            K::ScriptModule => rf_assets::script_modules::wp_dequeue_script_module(ctx, handle),
        }
    }
}

/// Register block assets recorded by rf-blocks (non-core blocks registered from metadata;
/// core block assets are registered by rf-assets itself) with the script loader.
///
/// rf-blocks also records the core blocks' handles (it registers at boot assuming separate
/// core block assets). WordPress never registers those through `register_block_style_handle()`:
/// `register_core_block_style_handles()` (rf-assets, `init`@9) does it when core block assets
/// load separately, and otherwise they must not exist. They are filtered out here — doing
/// otherwise also cost ~6 ms per request (345 `src_url()` computations).
fn register_block_assets_with_loader(b: &mut AppBuilder) {
    let reg = b.registry::<rf_blocks::BlockAssetRegistry>().without_core();
    if reg.styles.is_empty() && reg.scripts.is_empty() && reg.script_modules.is_empty() {
        return;
    }
    let reg = Arc::new(reg);
    let r1 = reg.clone();
    rf_assets::registry::add_styles_initializer(b, "rustfolio::block_styles", 20, move |ctx, s| {
        for a in r1.styles.values() {
            if s.registered(&a.handle).is_some() {
                continue;
            }
            let src = a
                .src_url(ctx)
                .map(Value::String)
                .unwrap_or(Value::Bool(false));
            let deps: Vec<&str> = a.deps.iter().map(String::as_str).collect();
            let ver = a
                .ver
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Bool(false));
            s.add(&a.handle, src, &deps, ver, json!("all"));
            if let Some(p) = &a.path {
                s.add_data(&a.handle, "path", json!(p.to_string_lossy()));
            }
            if a.rtl_path.is_some() {
                s.add_data(&a.handle, "rtl", json!("replace"));
                s.add_data(&a.handle, "suffix", json!(a.suffix));
            }
        }
    });
    let r2 = reg.clone();
    rf_assets::registry::add_scripts_initializer(
        b,
        "rustfolio::block_scripts",
        20,
        move |ctx, s| {
            for a in r2.scripts.values() {
                if s.registered(&a.handle).is_some() {
                    continue;
                }
                let src = a
                    .src_url(ctx)
                    .map(Value::String)
                    .unwrap_or(Value::Bool(false));
                let deps: Vec<&str> = a.deps.iter().map(String::as_str).collect();
                let ver = a
                    .ver
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Bool(false));
                s.add(&a.handle, src, &deps, ver, Value::Null);
                if let Some(st) = &a.strategy {
                    s.add_data(&a.handle, "strategy", json!(st));
                }
                if let Some(d) = &a.translations_textdomain {
                    s.set_translations(&a.handle, d, "");
                }
            }
        },
    );
    rf_assets::registry::add_modules_initializer(
        b,
        "rustfolio::block_modules",
        20,
        move |ctx, m| {
            for a in reg.script_modules.values() {
                if m.registered.contains_key(&a.id) {
                    continue;
                }
                let deps = a
                    .deps
                    .iter()
                    .filter_map(rf_assets::script_modules::ModuleDependency::from_value)
                    .collect();
                let ver = a
                    .ver
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Bool(false));
                let src = a.src_url(ctx).unwrap_or_default();
                m.register(
                    &a.id,
                    &src,
                    deps,
                    ver,
                    rf_assets::script_modules::ModuleArgs {
                        in_footer: a.in_footer,
                        fetchpriority: a.fetchpriority.clone(),
                    },
                );
            }
        },
    );
}

// ---------------------------------------------------------------------------------------
// Footnotes (post.php `_wp_footnotes_kses_init`, not owned by any crate).

fn install_footnotes_kses(b: &mut AppBuilder) {
    b.hooks
        .add_action("init", "_wp_footnotes_kses_init", 10, |ctx, _| {
            wp_footnotes_kses_init(ctx)
        });
    b.hooks.add_action(
        "set_current_user",
        "_wp_footnotes_kses_init",
        10,
        |ctx, _| wp_footnotes_kses_init(ctx),
    );
}

/// `_wp_footnotes_kses_init()`.
pub fn wp_footnotes_kses_init(ctx: &Ctx) {
    rf_core::hooks::remove_filter(
        ctx,
        "sanitize_post_meta_footnotes",
        "_wp_filter_post_meta_footnotes",
        None,
    );
    if !rf_models::capabilities::current_user_can(ctx, "unfiltered_html", &[]) {
        rf_core::hooks::add_filter(
            ctx,
            "sanitize_post_meta_footnotes",
            "_wp_filter_post_meta_footnotes",
            10,
            |ctx, v, _| Value::String(wp_filter_post_meta_footnotes(ctx, &to_php_string(&v))),
        );
    }
}

/// `_wp_filter_post_meta_footnotes( $footnotes )`.
pub fn wp_filter_post_meta_footnotes(ctx: &Ctx, footnotes: &str) -> String {
    let decoded: Value = match serde_json::from_str(footnotes) {
        Ok(v @ (Value::Array(_) | Value::Object(_))) => v,
        _ => return String::new(),
    };
    let items: Vec<&Value> = match &decoded {
        Value::Array(a) => a.iter().collect(),
        Value::Object(m) => m.values().collect(),
        _ => Vec::new(),
    };
    let empty = |v: Option<&Value>| v.is_none_or(rf_blocks::php_json::php_empty);
    let mut out = Vec::new();
    for f in items {
        if empty(f.get("content")) || empty(f.get("id")) {
            continue;
        }
        let id = rf_formatting::sanitize::sanitize_key(ctx, &to_php_string(&f["id"]));
        let content = rf_formatting::kses::wp_filter_post_kses(ctx, &to_php_string(&f["content"]));
        out.push(json!({"id": id, "content": content}));
    }
    rf_core::util::wp_json_encode(&Value::Array(out))
}

// ---------------------------------------------------------------------------------------
// Finalize.

/// Copy registrations several crates keep their own view of (called last by
/// [`crate::boot::register_all`]).
pub fn finalize(b: &mut AppBuilder) {
    // blocks/footnotes.php: `register_block_core_footnotes_post_meta()` on `init`@20 (after
    // every post type, plugins' included).
    rf_blocklib_content::text::register_block_core_footnotes_post_meta(b);
    // theme.json processing (rf-themejson) reads block types/styles from its own registries:
    // give it the rf-blocks registry (core + theme/plugin blocks, in registration order).
    let infos: Vec<rf_themejson::blocks::BlockTypeInfo> = b
        .registry::<rf_blocks::BlockTypeRegistry>()
        .get_all_registered()
        .values()
        .map(|bt| rf_themejson::blocks::BlockTypeInfo {
            name: bt.name.clone(),
            supports: bt
                .supports
                .clone()
                .map(Value::Object)
                .unwrap_or(Value::Array(vec![])),
            selectors: if bt.selectors.is_empty() {
                Value::Array(vec![])
            } else {
                Value::Object(bt.selectors.clone())
            },
            styles: Value::Array(bt.styles.clone()),
        })
        .collect();
    if !infos.is_empty() {
        rf_themejson::blocks::register_block_types(b, rf_themejson::blocks::BlockTypes::new(infos));
    }
    register_block_assets_with_loader(b);
}
