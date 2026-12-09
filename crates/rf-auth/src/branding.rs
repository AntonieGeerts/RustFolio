//! RustFolio branding helpers shared by the crates that print user-visible screens
//! (rf-admin, rf-admin-site, rf-admin-content, rf-login, rf-install).
//!
//! The switch is the wp-config.php constant **`RUSTFOLIO_BRANDING`** (default `true`). The
//! PHP-parity tests and rf-difftest define it `false`; then nothing here changes output and
//! RustFolio stays byte-identical to WordPress 7.1.5. The binary's `branding` module
//! installs the hooks (gettext filters, logos, footer …); the screen crates call
//! [`enabled`] where WordPress markup is hard-coded (about pages, dashboard widgets,
//! installer logo link).
//!
//! # Which mentions of "WordPress" stay ([`is_kept_mention`])
//!
//! [`rebrand`] replaces "WordPress" with "RustFolio" in UI strings, except where the word is
//! a factual statement that would become false if renamed:
//!
//! * **External services and their directories** — `WordPress.org`, `WordPress.com`,
//!   `WordPress.tv`, "WordPress Plugin Directory", "WordPress Theme Directory", the
//!   WordPress mobile apps, "Make WordPress" teams, the WordPress Hosting Team: these are
//!   names of real third-party services/projects.
//! * **Compatibility statements** — "WordPress 7.1.5", "WordPress %s", "version(s) of
//!   WordPress", "WordPress version", "Requires WordPress": plugins and themes declare the
//!   WordPress API level they need; RustFolio reports `$wp_version` 7.1.5 for them.
//! * **Credits and data formats** — "based on WordPress", "WordPress contributors",
//!   "WordPress Foundation", "the WordPress team" (theme author credit), "Import from
//!   WordPress", "WordPress Importer", "WordPress eXtended RSS" / WordPress export files
//!   (WXR is the WordPress data format RustFolio reads and writes).
//! * **Identifiers** — part of a longer word or a URL path (`github.com/WordPress/…`).

use rf_core::{Config, Ctx};

/// The product name.
pub const PRODUCT: &str = "RustFolio";

/// The RustFolio project home (used where WordPress links to wordpress.org as "the
/// software's home": installer logo, About screens, admin bar menu).
pub const PROJECT_URL: &str = "https://github.com/AntonieGeerts/RustFolio";

/// `RUSTFOLIO_BRANDING` from a configuration (default `true`).
pub fn enabled_cfg(cfg: &Config) -> bool {
    cfg.constant_bool("RUSTFOLIO_BRANDING", true)
}

/// `RUSTFOLIO_BRANDING` for this request's App (default `true`).
pub fn enabled(ctx: &Ctx) -> bool {
    enabled_cfg(ctx.cfg())
}

/// Parity mode: behave exactly like WordPress 7.1.5 (rf-difftest, PHP-parity tests). The
/// `RUSTFOLIO_PARITY` constant when wp-config.php defines it, otherwise "branding off"
/// (`RUSTFOLIO_BRANDING` false), which is how every parity configuration is set up today.
///
/// Interim reader until rf-core's settings registry (roadmap P0-F1) owns `RUSTFOLIO_PARITY`.
pub fn parity_mode_cfg(cfg: &Config) -> bool {
    match cfg.constant("RUSTFOLIO_PARITY") {
        Some(_) => cfg.constant_bool("RUSTFOLIO_PARITY", false),
        None => !enabled_cfg(cfg),
    }
}

/// [`parity_mode_cfg`] for this request's App.
pub fn parity_mode(ctx: &Ctx) -> bool {
    parity_mode_cfg(ctx.cfg())
}

/// "RustFolio 0.0.1".
pub fn product_version() -> String {
    format!("{PRODUCT} {}", rf_core::RUSTFOLIO_VERSION)
}

/// "WordPress 7.1.5 compatible" (the compatibility claim shown next to the version).
pub fn compat_label() -> String {
    format!("WordPress {} compatible", rf_core::WP_VERSION)
}

/// Words after "WordPress" that make it a kept mention (see the module docs).
pub const KEEP_AFTER: &[&str] = &[
    ".org",
    ".com",
    ".tv",
    ".net",
    "/",
    " %",
    " Plugin Directory",
    " Theme Directory",
    " plugin directory",
    " theme directory",
    " Foundation",
    " mobile app",
    // "the WordPress app" (the mobile app) as a whole word, not "WordPress application"/"applies".
    " app.",
    " app,",
    " app:",
    " app ",
    " app'",
    " app)",
    " app<",
    " apps",
    " Hosting Team",
    " Importer",
    " eXtended RSS",
    " export file",
    " contributors",
    " team",
    " (WXR)",
    " version",
    " Version",
    " and PHP version",
    " core version",
];

/// Words before "WordPress" that make it a kept mention.
pub const KEEP_BEFORE: &[&str] = &[
    "version of ",
    "versions of ",
    "Requires ",
    "requires ",
    "Make ",
    "Import from ",
    "based on ",
    "Based on ",
    "/",
    ".",
];

/// Whether the "WordPress" at byte offset `pos` of `s` must stay (module docs).
pub fn is_kept_mention(s: &str, pos: usize) -> bool {
    let before = &s[..pos];
    let after = &s[pos + "WordPress".len()..];
    // Part of an identifier (`WordPressCom`, `isWordPress`).
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if before.chars().next_back().is_some_and(ident) || after.chars().next().is_some_and(ident) {
        return true;
    }
    if KEEP_AFTER.iter().any(|k| after.starts_with(k)) || KEEP_BEFORE.iter().any(|k| before.ends_with(k)) {
        return true;
    }
    // "WordPress 7.1.5", "WordPress&nbsp;7".
    let rest = after.strip_prefix(' ').or_else(|| after.strip_prefix("&nbsp;"));
    rest.and_then(|r| r.chars().next()).is_some_and(|c| c.is_ascii_digit())
}

/// `s` with every "WordPress" that is not a kept mention replaced by "RustFolio";
/// `None` when nothing changes (the common case, checked with one substring search).
pub fn rebrand(s: &str) -> Option<String> {
    if !s.contains("WordPress") {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut changed = false;
    for (pos, _) in s.match_indices("WordPress") {
        if is_kept_mention(s, pos) {
            continue;
        }
        out.push_str(&s[last..pos]);
        out.push_str(PRODUCT);
        last = pos + "WordPress".len();
        changed = true;
    }
    if !changed {
        return None;
    }
    out.push_str(&s[last..]);
    // Email signature of `wp_new_blog_notification()`: "--The WordPress Team\nhttps://wordpress.org/"
    // names the team that sent it, so its link goes to the RustFolio project as well.
    const SIGNATURE: &str = "The RustFolio Team\nhttps://wordpress.org/";
    if out.contains(SIGNATURE) {
        out = out.replace(SIGNATURE, &format!("The {PRODUCT} Team\n{PROJECT_URL}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebrands_ui_strings() {
        assert_eq!(rebrand("Welcome to WordPress!").as_deref(), Some("Welcome to RustFolio!"));
        assert_eq!(
            rebrand("%1$s &lsaquo; %2$s &#8212; WordPress").as_deref(),
            Some("%1$s &lsaquo; %2$s &#8212; RustFolio")
        );
        assert_eq!(rebrand("Powered by WordPress").as_deref(), Some("Powered by RustFolio"));
        assert_eq!(rebrand("About WordPress").as_deref(), Some("About RustFolio"));
        assert_eq!(rebrand("WordPress &rsaquo; Installation").as_deref(), Some("RustFolio &rsaquo; Installation"));
        assert_eq!(
            rebrand("the core of WordPress and with WordPress.org").as_deref(),
            Some("the core of RustFolio and with WordPress.org")
        );
        assert_eq!(rebrand("no brand here"), None);
        assert_eq!(
            rebrand("developed independently from the core WordPress application").as_deref(),
            Some("developed independently from the core RustFolio application")
        );
        assert_eq!(rebrand("WordPress applies defaults").as_deref(), Some("RustFolio applies defaults"));
        assert_eq!(
            rebrand("Thanks!\n\n--The WordPress Team\nhttps://wordpress.org/\n").as_deref(),
            Some("Thanks!\n\n--The RustFolio Team\nhttps://github.com/AntonieGeerts/RustFolio\n")
        );
    }

    #[test]
    fn keeps_factual_mentions() {
        for s in [
            "Search WordPress.org themes",
            "Compatibility with WordPress %s: Yes",
            "Requires WordPress Version:",
            "This plugin does not work with your version of WordPress.",
            "https://github.com/WordPress/gutenberg",
            "Plugins in the WordPress Plugin Directory",
            "WordPress 7.1.5 compatible",
            "based on WordPress",
            "Make WordPress",
            "isWordPressSite",
            "By the WordPress team",
            "Get the WordPress app.",
            "Install the WordPress app: Keep",
        ] {
            assert_eq!(rebrand(s), None, "{s}");
        }
    }
}
