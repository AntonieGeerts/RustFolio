//! rf-auth — WordPress 7.1.5 authentication for RustFolio: password hashing, auth
//! cookies, sessions, nonces, application passwords, password reset, `wp_die()`.
//!
//! Users and user meta are read with raw SQL (rf-auth sits below rf-models). WordPress'
//! `WP_User`/`WP_Error` hook arguments use the value conventions documented in [`users`].
//!
//! # Public API
//!
//! **Passwords** ([`password`], [`phpass`])
//! * `wp_hash_password(ctx, password) -> String` (`$wp$2y$…`), `wp_check_password(ctx, password, hash, user_id) -> bool`
//!   (`$wp$`, `$2y$`, `$P$`, md5), `wp_password_needs_rehash(ctx, hash, user_id) -> bool`,
//!   `wp_set_password(ctx, password, user_id) -> RfResult<()>`
//! * `wp_fast_hash(msg) -> String`, `wp_verify_fast_hash(msg, hash) -> bool`
//! * `wp_generate_password(ctx, len, special, extra) -> String`, `wp_generate_uuid4() -> String`
//! * `PasswordHash` (phpass: `hash_password`, `check_password`, `crypt_private` …),
//!   `password_verify`/`php_crypt` (bcrypt, MD5-crypt `$1$`, SHA-crypt `$5$`/`$6$`, Argon2)
//! * `password::{password_hash, password_needs_rehash}`: PHP's functions for `2y`, `argon2i`,
//!   `argon2id` (`wp_hash_password_algorithm` may select Argon2 like in WordPress)
//!
//! **Salts** ([`salt`]): `wp_salt(ctx, scheme) -> String`, `wp_hash(ctx, data, scheme) -> String`,
//! `wp_hash_algo(ctx, data, scheme, algo) -> RfResult<String>`
//!
//! **Cookies** ([`constants`], [`cookies`])
//! * `cookie_constants(ctx) -> Rc<CookieConstants>` (COOKIEHASH, AUTH_COOKIE, … COOKIE_DOMAIN), time constants
//! * `wp_generate_auth_cookie(ctx, user_id, expiration, scheme, token) -> RfResult<String>`,
//!   `generate_auth_cookie_for(ctx, &AuthUser, expiration, scheme, token) -> String`
//! * `wp_parse_auth_cookie(ctx, cookie, scheme) -> Option<AuthCookie>`,
//!   `wp_validate_auth_cookie(ctx, cookie, scheme) -> RfResult<Option<u64>>`
//! * `wp_set_auth_cookie(ctx, user_id, remember, secure: Option<bool>, token) -> RfResult<()>`, `wp_clear_auth_cookie(ctx)`
//!
//! **Sessions** ([`sessions`]): `SessionTokens::get_instance(ctx, user_id)` with `create/get/verify/update/
//! destroy/destroy_others/destroy_all/get_all`, `UserMetaSessionTokens`, `SessionStore` trait,
//! `wp_get_session_token`, `wp_get_all_sessions`, `wp_destroy_current_session`,
//! `wp_destroy_other_sessions`, `wp_destroy_all_sessions`
//!
//! **Nonces & referers** ([`nonces`]): `wp_nonce_tick`, `wp_create_nonce(ctx, action) -> String`,
//! `wp_verify_nonce(ctx, nonce, action) -> Option<u8>` (1/2/None), `wp_nonce_field`, `wp_nonce_url`,
//! `wp_referer_field`, `wp_original_referer_field`, `wp_get_referer`, `wp_get_raw_referer`,
//! `wp_get_original_referer`, `check_admin_referer`, `check_ajax_referer`, `wp_nonce_ays`,
//! `wp_logout_url`, `wp_lostpassword_url`
//!
//! **wp_die** ([`die`]): `wp_die(ctx, message, title, args) -> RfError` (Halt with the exact
//! WordPress HTML/JSON/JSONP/XML/XML-RPC/Ajax response), `wp_die_response`, `DieMessage`,
//! `DieArgs` (`before_settings` = errors raised while wp-settings.php loads, also
//! `wp_die_early`), `DieHandlers` registry, `die_text`, `get_language_attributes` /
//! `bloginfo_language` (locale-based, also without a database)
//!
//! **Authentication** ([`authenticate`]): `wp_authenticate(ctx, user, pass) -> Result<AuthUser, WpError>`,
//! the `authenticate` callbacks, `wp_signon(ctx, Option<Credentials>, Option<bool>)`, `wp_logout`,
//! `wp_validate_logged_in_cookie`, `wp_validate_application_password`, `wp_set_current_user`,
//! `auth_redirect`, `php_auth_credentials`
//!
//! **Application passwords** ([`app_passwords`]): `ApplicationPasswords::{create_new_application_password,
//! get_user_application_passwords, get_user_application_password, update_application_password,
//! record_application_password_usage, delete_application_password, delete_all_application_passwords,
//! chunk_password, hash_password, check_password, is_in_use}`, `wp_is_application_passwords_available[_for_user]`
//!
//! **Password reset** ([`reset`]): `get_password_reset_key`, `check_password_reset_key`,
//! `reset_password`, `retrieve_password`, `build_retrieve_password_email`,
//! `wp_is_password_reset_allowed_for_user(ctx, &AuthUser)` /
//! `wp_is_password_reset_allowed_for_user_id(ctx, user_id)`, `Mailer` registry + `wp_mail`,
//! `LocaleSwitcher` registry (`switch_to_user_locale` / `restore_previous_locale` for the
//! reset email). User-facing strings go through `rf_core::l10n::__` (the binary's translator).
//!
//! **Formatting helpers** ([`fmt`], local ports because rf-formatting is a sibling crate):
//! `sanitize_user`, `sanitize_text_field`, `remove_accents[_locale]` (full WordPress table),
//! `is_email`, `esc_url`/`sanitize_url` (incl. `wp_kses_bad_protocol`,
//! `wp_kses_normalize_entities`, bracket encoding), `wp_specialchars_decode`, `strip_tags`
//! (`php_strip_tags_ex` port), `parse_url`, `add_query_arg`/`remove_query_arg` (faithful:
//! re-encodes the existing query like PHP; rf-core's version keeps it verbatim)
//!
//! **Redirects** ([`redirect`]): `wp_sanitize_redirect`, `wp_validate_redirect`, `wp_redirect`,
//! `wp_safe_redirect`, `nocache_headers`, `wp_get_nocache_headers` (without `Last-Modified`),
//! `wp_get_nocache_headers_value` (PHP's array incl. `'Last-Modified' => false`), `exit`
//!
//! **PHP helpers**: `php_trim` (PHP `trim()` with the default character list).
//!
//! **Request kind** ([`request`]): read from rf-core's `ReqEnv` (`ctx.env()`); `RequestFlags`
//! (DOING_AJAX/REST_REQUEST/XMLRPC_REQUEST/WP_ADMIN overrides), `wp_doing_ajax`,
//! `wp_is_serving_rest_request` (only true once `REST_REQUEST` is set), `wp_is_json_request`,
//! `is_blog_admin` …
//!
//! # Integration notes
//! * [`register`] installs `determine_current_user` (`wp_validate_auth_cookie` @10,
//!   `wp_validate_logged_in_cookie` @20, `wp_validate_application_password` @20) and the
//!   default `authenticate` filters. `Ctx::current_user_id()` then authenticates lazily.
//! * Request kinds come from `ctx.env()` (rf-core `ReqEnv`); [`request::RequestFlags`] is only
//!   needed to override them. `$_SERVER['REQUEST_URI']` is `ctx.request_uri()` (honours
//!   `ctx.set_request_uri()`), e.g. in `wp_referer_field()`.
//! * **REST cookie auth** (rf-rest's job, `rest_cookie_check_errors`): if the user was
//!   determined from cookies (hook `auth_cookie_valid`/`auth_cookie_*` to record the status,
//!   like `rest_cookie_collect_status`), require a nonce from `_wpnonce` or the
//!   `X-WP-Nonce` header and call `wp_verify_nonce(ctx, nonce, "wp_rest")`; on failure
//!   return `rest_cookie_invalid_nonce` (403) and on a missing nonce call
//!   `wp_set_current_user(ctx, 0)`. Application-password failures can be collected by
//!   hooking `application_password_failed_authentication`.
//! * Mail: install a sender with `b.registry::<rf_auth::reset::Mailer>().set(...)`.
//! * User updates: rf-auth cannot depend on rf-models; the binary should install
//!   rf-models' `wp_update_user()` with `b.registry::<rf_auth::UserUpdater>().set(...)` so
//!   `get_password_reset_key()` runs the full `wp_update_user()` (`profile_update` …).
//!   Without it the `wp_users` columns are written directly.
#![allow(clippy::result_large_err, clippy::type_complexity)]

pub mod app_passwords;
pub mod authenticate;
pub mod branding;
pub mod constants;
pub mod cookies;
pub mod crypt;
pub mod crypto;
pub mod die;
pub mod fmt;
mod fmt_data;
pub mod nonces;
pub mod password;
pub mod phpass;
pub mod redirect;
pub mod request;
pub mod reset;
pub mod salt;
pub mod sessions;
pub mod users;

pub use app_passwords::ApplicationPasswords;
pub use authenticate::{
    Credentials, auth_redirect, wp_authenticate, wp_logout, wp_set_current_user, wp_signon,
};
pub use constants::{CookieConstants, cookie_constants};
pub use cookies::{
    AuthCookie, wp_clear_auth_cookie, wp_generate_auth_cookie, wp_parse_auth_cookie,
    wp_set_auth_cookie, wp_validate_auth_cookie,
};
pub use die::{DieArgs, DieMessage, wp_die, wp_die_early};
pub use nonces::{
    check_admin_referer, check_ajax_referer, wp_create_nonce, wp_nonce_field, wp_nonce_url,
    wp_verify_nonce,
};
pub use password::{php_trim, wp_check_password, wp_fast_hash, wp_hash_password, wp_verify_fast_hash};
pub use reset::{LocaleSwitcher, MailMessage, Mailer};
pub use salt::{wp_hash, wp_salt};
pub use sessions::{SessionTokens, wp_get_session_token};
pub use users::{AuthUser, UserUpdater};

use rf_core::AppBuilder;

/// Install this crate's hooks and registries at boot: the `determine_current_user`
/// callbacks, the default `authenticate` filter chain, and empty [`Mailer`],
/// [`die::DieHandlers`], [`sessions::SessionManagers`] and [`UserUpdater`] registries.
pub fn register(b: &mut AppBuilder) {
    authenticate::register_hooks(b);
    b.registry::<reset::Mailer>();
    b.registry::<reset::LocaleSwitcher>();
    b.registry::<die::DieHandlers>();
    b.registry::<sessions::SessionManagers>();
    b.registry::<users::UserUpdater>();
}
