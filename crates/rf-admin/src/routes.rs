//! Route registration: every `wp-admin/*.php` entry script rf-admin serves.

use rf_core::routes::{Handler, Routes};
use rf_core::AppBuilder;
use std::sync::Arc;

/// `(script path, handler)` for every screen rf-admin implements.
pub fn admin_routes() -> Vec<(&'static str, Handler)> {
    let mut v: Vec<(&'static str, Handler)> = vec![
        ("wp-admin/admin.php", Arc::new(admin_php)),
        ("wp-admin/admin-ajax.php", Arc::new(crate::ajax::admin_ajax)),
        ("wp-admin/admin-post.php", Arc::new(crate::ajax::admin_post)),
        ("wp-admin/options.php", Arc::new(crate::settings::options_php)),
        ("wp-admin/users.php", Arc::new(crate::users_screen::users_php)),
        ("wp-admin/edit-tags.php", Arc::new(crate::terms_screen::edit_tags_php)),
        ("wp-admin/term.php", Arc::new(crate::terms_screen::term_php)),
        ("wp-admin/tools.php", Arc::new(crate::simple_screens::tools_php)),
        ("wp-admin/privacy.php", Arc::new(crate::simple_screens::privacy_php)),
        ("wp-admin/freedoms.php", Arc::new(crate::simple_screens::freedoms_php)),
        ("wp-admin/contribute.php", Arc::new(crate::simple_screens::contribute_php)),
        ("wp-admin/options-general.php", Arc::new(crate::options_screens::options_general)),
        ("wp-admin/options-permalink.php", Arc::new(crate::options_screens::options_permalink)),
        ("wp-admin/options-privacy.php", Arc::new(crate::privacy::options_privacy)),
        ("wp-admin/edit-comments.php", Arc::new(crate::comments_screen::edit_comments_php)),
        ("wp-admin/comment.php", Arc::new(crate::comments_screen::comment_php)),
        ("wp-admin/profile.php", Arc::new(crate::user_edit::profile_php)),
        ("wp-admin/user-edit.php", Arc::new(crate::user_edit::user_edit_php)),
        ("wp-admin/user-new.php", Arc::new(crate::user_edit::user_new_php)),
        ("wp-admin/privacy-policy-guide.php", Arc::new(crate::privacy::privacy_policy_guide_php)),
        ("wp-admin/my-sites.php", Arc::new(crate::simple_screens::my_sites_php)),
        ("wp-admin/index.php", Arc::new(crate::dashboard::index_php)),
        ("wp-admin/import.php", Arc::new(crate::import_screen::import_php)),
        ("wp-admin/export.php", Arc::new(crate::export_screen::export_php)),
        ("wp-admin/credits.php", Arc::new(crate::simple_screens::credits_php)),
        ("wp-admin/authorize-application.php", Arc::new(crate::authorize_application::authorize_application_php)),
        ("wp-admin/moderation.php", Arc::new(crate::simple_screens::moderation_php)),
        ("wp-admin/link-manager.php", Arc::new(crate::simple_screens::link_manager_php)),
        ("wp-admin/link-add.php", Arc::new(crate::simple_screens::link_manager_php)),
        ("wp-admin/link.php", Arc::new(crate::simple_screens::link_manager_php)),
        ("wp-admin/options-media.php", Arc::new(crate::options_screens::options_media)),
        ("wp-admin/options-writing.php", Arc::new(crate::options_screens::options_writing)),
        ("wp-admin/options-reading.php", Arc::new(crate::options_screens::options_reading)),
        ("wp-admin/options-discussion.php", Arc::new(crate::options_screens::options_discussion)),
        ("wp-admin/ms-admin.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-edit.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-options.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-sites.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-themes.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-upgrade-network.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-users.php", Arc::new(crate::simple_screens::ms_redirect_php)),
        ("wp-admin/ms-delete-site.php", Arc::new(crate::simple_screens::ms_delete_site_php)),
        ("wp-admin/press-this.php", Arc::new(crate::simple_screens::press_this_php)),
    ];
    // Single site: every network / user admin screen ends in network/admin.php's
    // "Multisite support is not enabled." or user/admin.php's redirect.
    for s in NETWORK_SCRIPTS {
        v.push((s, Arc::new(crate::simple_screens::network_admin_php) as Handler));
    }
    for s in USER_SCRIPTS {
        v.push((s, Arc::new(crate::simple_screens::user_admin_php) as Handler));
    }
    v
}

/// The `wp-admin/network/*.php` entry scripts of WordPress 7.1.5 (all load network/admin.php).
const NETWORK_SCRIPTS: &[&str] = &[
    "wp-admin/network/about.php", "wp-admin/network/admin.php", "wp-admin/network/contribute.php",
    "wp-admin/network/credits.php", "wp-admin/network/edit.php", "wp-admin/network/freedoms.php",
    "wp-admin/network/index.php", "wp-admin/network/plugin-editor.php", "wp-admin/network/plugin-install.php",
    "wp-admin/network/plugins.php", "wp-admin/network/privacy.php", "wp-admin/network/profile.php",
    "wp-admin/network/settings.php", "wp-admin/network/setup.php", "wp-admin/network/site-info.php",
    "wp-admin/network/site-new.php", "wp-admin/network/site-settings.php", "wp-admin/network/site-themes.php",
    "wp-admin/network/site-users.php", "wp-admin/network/sites.php", "wp-admin/network/theme-editor.php",
    "wp-admin/network/theme-install.php", "wp-admin/network/themes.php", "wp-admin/network/update-core.php",
    "wp-admin/network/update.php", "wp-admin/network/upgrade.php", "wp-admin/network/user-edit.php",
    "wp-admin/network/user-new.php", "wp-admin/network/users.php",
];

/// The `wp-admin/user/*.php` entry scripts (all load user/admin.php).
const USER_SCRIPTS: &[&str] = &[
    "wp-admin/user/about.php", "wp-admin/user/admin.php", "wp-admin/user/contribute.php", "wp-admin/user/credits.php",
    "wp-admin/user/freedoms.php", "wp-admin/user/index.php", "wp-admin/user/privacy.php", "wp-admin/user/profile.php",
    "wp-admin/user/user-edit.php",
];

/// `wp-admin/admin.php` requested directly: plugin pages (`?page=`), importers (`?import=`)
/// and `admin_action_{$action}` all end inside [`crate::bootstrap::admin_bootstrap`];
/// otherwise PHP outputs nothing.
pub fn admin_php(ctx: &rf_core::Ctx) -> rf_core::RfResult<rf_core::Response> {
    crate::bootstrap::run_screen(ctx, |_| Ok(()))
}

/// Register the routes into `Routes`.
pub fn register_routes(b: &mut AppBuilder) {
    let routes = b.registry::<Routes>();
    for (path, h) in admin_routes() {
        routes.script(path, h);
    }
}
