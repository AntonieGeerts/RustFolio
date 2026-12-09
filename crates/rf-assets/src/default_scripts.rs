//! `wp_default_scripts()` — every core script registration (script-loader.php).
//!
//! Registrations are split in two halves:
//! * [`wp_default_scripts_static`] — request-independent `add()`/`set_translations()`/
//!   `add_data()` calls, run once at boot to build the template.
//! * [`wp_default_scripts_request`] — the `did_action( 'init' )` parts (localizations and
//!   inline scripts with translated strings, nonces, URLs, the current user), run every time
//!   `wp_scripts()` is instantiated.

use crate::env::{self, __, _n, _x};
use crate::esc;
use crate::scripts::WpScripts;
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Value, json};

/// The static part of `wp_default_scripts()`; `is_admin` adds the admin-only handles.
pub fn wp_default_scripts_static(s: &mut WpScripts, sfx: &str, dsfx: &str, is_admin: bool) {
    s.default_dirs = vec!["/wp-admin/js/".into(), "/wp-includes/js/".into()];
    s.default_version = env::wp_version().to_string();
    s.add_simple(
        "utils",
        &format!("/wp-includes/js/utils{sfx}.js"),
        &[],
        None,
        false,
    );
    s.add_simple(
        "common",
        &format!("/wp-admin/js/common{sfx}.js"),
        &["jquery", "hoverIntent", "utils", "wp-a11y"],
        None,
        true,
    );
    s.set_translations("common", "default", "");
    s.add_simple(
        "wp-sanitize",
        &format!("/wp-includes/js/wp-sanitize{sfx}.js"),
        &[],
        None,
        true,
    );
    s.add_simple(
        "sack",
        &format!("/wp-includes/js/tw-sack{sfx}.js"),
        &[],
        Some("1.6.1"),
        true,
    );
    s.add_simple(
        "quicktags",
        &format!("/wp-includes/js/quicktags{sfx}.js"),
        &[],
        None,
        true,
    );
    s.add_simple(
        "colorpicker",
        &format!("/wp-includes/js/colorpicker{sfx}.js"),
        &["prototype"],
        Some("3517m"),
        false,
    );
    s.add_simple(
        "editor",
        &format!("/wp-admin/js/editor{sfx}.js"),
        &["utils", "jquery"],
        None,
        true,
    );
    s.add_simple(
        "clipboard",
        &format!("/wp-includes/js/clipboard{sfx}.js"),
        &[],
        Some("2.0.11"),
        true,
    );
    s.add_simple(
        "wp-ajax-response",
        &format!("/wp-includes/js/wp-ajax-response{sfx}.js"),
        &["jquery", "wp-a11y"],
        None,
        true,
    );
    s.add_simple(
        "wp-api-request",
        &format!("/wp-includes/js/api-request{sfx}.js"),
        &["jquery"],
        None,
        true,
    );
    s.add_simple(
        "wp-pointer",
        &format!("/wp-includes/js/wp-pointer{sfx}.js"),
        &["jquery-ui-core"],
        None,
        true,
    );
    s.set_translations("wp-pointer", "default", "");
    s.add_simple(
        "autosave",
        &format!("/wp-includes/js/autosave{sfx}.js"),
        &["heartbeat"],
        None,
        true,
    );
    s.add_simple(
        "heartbeat",
        &format!("/wp-includes/js/heartbeat{sfx}.js"),
        &["jquery", "wp-hooks"],
        None,
        true,
    );
    s.add_simple(
        "wp-auth-check",
        &format!("/wp-includes/js/wp-auth-check{sfx}.js"),
        &["heartbeat"],
        None,
        true,
    );
    s.set_translations("wp-auth-check", "default", "");
    s.add_simple(
        "wp-tooltip",
        "/wp-includes/js/wp-tooltip.js",
        &[],
        None,
        true,
    );
    s.add_simple(
        "wp-lists",
        &format!("/wp-includes/js/wp-lists{sfx}.js"),
        &["wp-ajax-response", "jquery-color"],
        None,
        true,
    );
    s.add_simple(
        "site-icon",
        "/wp-admin/js/site-icon.js",
        &["jquery"],
        None,
        true,
    );
    s.set_translations("site-icon", "default", "");
    s.add_simple(
        "prototype",
        "https://ajax.googleapis.com/ajax/libs/prototype/1.7.1.0/prototype.js",
        &[],
        Some("1.7.1"),
        false,
    );
    s.add_simple(
        "scriptaculous-root",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/scriptaculous.js",
        &["prototype"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-builder",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/builder.js",
        &["scriptaculous-root"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-dragdrop",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/dragdrop.js",
        &["scriptaculous-builder", "scriptaculous-effects"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-effects",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/effects.js",
        &["scriptaculous-root"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-slider",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/slider.js",
        &["scriptaculous-effects"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-sound",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/sound.js",
        &["scriptaculous-root"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous-controls",
        "https://ajax.googleapis.com/ajax/libs/scriptaculous/1.9.0/controls.js",
        &["scriptaculous-root"],
        Some("1.9.0"),
        false,
    );
    s.add_simple(
        "scriptaculous",
        "",
        &[
            "scriptaculous-dragdrop",
            "scriptaculous-slider",
            "scriptaculous-controls",
        ],
        None,
        false,
    );
    s.add_simple(
        "cropper",
        "/wp-includes/js/crop/cropper.js",
        &["scriptaculous-dragdrop"],
        None,
        false,
    );
    s.add_simple(
        "jquery",
        "",
        &["jquery-core", "jquery-migrate"],
        Some("3.7.1"),
        false,
    );
    s.add_simple(
        "jquery-core",
        &format!("/wp-includes/js/jquery/jquery{sfx}.js"),
        &[],
        Some("3.7.1"),
        false,
    );
    s.add_simple(
        "jquery-migrate",
        &format!("/wp-includes/js/jquery/jquery-migrate{sfx}.js"),
        &[],
        Some("3.4.1"),
        false,
    );
    s.add_simple(
        "jquery-ui-core",
        &format!("/wp-includes/js/jquery/ui/core{sfx}.js"),
        &["jquery"],
        Some("1.14.2"),
        true,
    );
    s.add_inline_script("jquery-ui-core", "jQuery.uiBackCompat = true;", "before");
    s.add_simple(
        "jquery-effects-core",
        &format!("/wp-includes/js/jquery/ui/effect{sfx}.js"),
        &["jquery"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-blind",
        &format!("/wp-includes/js/jquery/ui/effect-blind{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-bounce",
        &format!("/wp-includes/js/jquery/ui/effect-bounce{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-clip",
        &format!("/wp-includes/js/jquery/ui/effect-clip{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-drop",
        &format!("/wp-includes/js/jquery/ui/effect-drop{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-explode",
        &format!("/wp-includes/js/jquery/ui/effect-explode{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-fade",
        &format!("/wp-includes/js/jquery/ui/effect-fade{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-fold",
        &format!("/wp-includes/js/jquery/ui/effect-fold{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-highlight",
        &format!("/wp-includes/js/jquery/ui/effect-highlight{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-puff",
        &format!("/wp-includes/js/jquery/ui/effect-puff{sfx}.js"),
        &["jquery-effects-core", "jquery-effects-scale"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-pulsate",
        &format!("/wp-includes/js/jquery/ui/effect-pulsate{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-scale",
        &format!("/wp-includes/js/jquery/ui/effect-scale{sfx}.js"),
        &["jquery-effects-core", "jquery-effects-size"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-shake",
        &format!("/wp-includes/js/jquery/ui/effect-shake{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-size",
        &format!("/wp-includes/js/jquery/ui/effect-size{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-slide",
        &format!("/wp-includes/js/jquery/ui/effect-slide{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-effects-transfer",
        &format!("/wp-includes/js/jquery/ui/effect-transfer{sfx}.js"),
        &["jquery-effects-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-accordion",
        &format!("/wp-includes/js/jquery/ui/accordion{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-autocomplete",
        &format!("/wp-includes/js/jquery/ui/autocomplete{sfx}.js"),
        &["jquery-ui-menu", "wp-a11y"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-button",
        &format!("/wp-includes/js/jquery/ui/button{sfx}.js"),
        &[
            "jquery-ui-core",
            "jquery-ui-controlgroup",
            "jquery-ui-checkboxradio",
        ],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-datepicker",
        &format!("/wp-includes/js/jquery/ui/datepicker{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-dialog",
        &format!("/wp-includes/js/jquery/ui/dialog{sfx}.js"),
        &[
            "jquery-ui-resizable",
            "jquery-ui-draggable",
            "jquery-ui-button",
        ],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-menu",
        &format!("/wp-includes/js/jquery/ui/menu{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-mouse",
        &format!("/wp-includes/js/jquery/ui/mouse{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-progressbar",
        &format!("/wp-includes/js/jquery/ui/progressbar{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-selectmenu",
        &format!("/wp-includes/js/jquery/ui/selectmenu{sfx}.js"),
        &["jquery-ui-menu"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-slider",
        &format!("/wp-includes/js/jquery/ui/slider{sfx}.js"),
        &["jquery-ui-mouse"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-spinner",
        &format!("/wp-includes/js/jquery/ui/spinner{sfx}.js"),
        &["jquery-ui-button"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-tabs",
        &format!("/wp-includes/js/jquery/ui/tabs{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-tooltip",
        &format!("/wp-includes/js/jquery/ui/tooltip{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-checkboxradio",
        &format!("/wp-includes/js/jquery/ui/checkboxradio{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-controlgroup",
        &format!("/wp-includes/js/jquery/ui/controlgroup{sfx}.js"),
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-draggable",
        &format!("/wp-includes/js/jquery/ui/draggable{sfx}.js"),
        &["jquery-ui-mouse"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-droppable",
        &format!("/wp-includes/js/jquery/ui/droppable{sfx}.js"),
        &["jquery-ui-draggable"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-resizable",
        &format!("/wp-includes/js/jquery/ui/resizable{sfx}.js"),
        &["jquery-ui-mouse"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-selectable",
        &format!("/wp-includes/js/jquery/ui/selectable{sfx}.js"),
        &["jquery-ui-mouse"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-sortable",
        &format!("/wp-includes/js/jquery/ui/sortable{sfx}.js"),
        &["jquery-ui-mouse"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-position",
        "",
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-ui-widget",
        "",
        &["jquery-ui-core"],
        Some("1.14.2"),
        true,
    );
    s.add_simple(
        "jquery-form",
        &format!("/wp-includes/js/jquery/jquery.form{sfx}.js"),
        &["jquery"],
        Some("4.3.0"),
        true,
    );
    s.add_simple(
        "jquery-color",
        "/wp-includes/js/jquery/jquery.color.min.js",
        &["jquery"],
        Some("3.0.0"),
        true,
    );
    s.add_simple(
        "schedule",
        "/wp-includes/js/jquery/jquery.schedule.js",
        &["jquery"],
        Some("20m"),
        true,
    );
    s.add_simple(
        "jquery-query",
        "/wp-includes/js/jquery/jquery.query.js",
        &["jquery"],
        Some("2.2.3"),
        true,
    );
    s.add_simple(
        "jquery-serialize-object",
        "/wp-includes/js/jquery/jquery.serialize-object.js",
        &["jquery"],
        Some("0.2-wp"),
        true,
    );
    s.add_simple(
        "jquery-hotkeys",
        &format!("/wp-includes/js/jquery/jquery.hotkeys{sfx}.js"),
        &["jquery"],
        Some("0.0.2m"),
        true,
    );
    s.add_simple(
        "jquery-table-hotkeys",
        &format!("/wp-includes/js/jquery/jquery.table-hotkeys{sfx}.js"),
        &["jquery", "jquery-hotkeys"],
        None,
        true,
    );
    s.add_simple(
        "jquery-touch-punch",
        "/wp-includes/js/jquery/jquery.ui.touch-punch.js",
        &["jquery-ui-core", "jquery-ui-mouse"],
        Some("0.2.2"),
        true,
    );
    s.add_simple(
        "suggest",
        &format!("/wp-includes/js/jquery/suggest{sfx}.js"),
        &["jquery"],
        Some("1.1-20110113"),
        true,
    );
    s.add_simple(
        "imagesloaded",
        "/wp-includes/js/imagesloaded.min.js",
        &[],
        Some("5.0.0"),
        true,
    );
    s.add_simple(
        "masonry",
        "/wp-includes/js/masonry.min.js",
        &["imagesloaded"],
        Some("4.2.2"),
        true,
    );
    s.add_simple(
        "jquery-masonry",
        "/wp-includes/js/jquery/jquery.masonry.min.js",
        &["jquery", "masonry"],
        Some("3.1.2b"),
        true,
    );
    s.add_simple(
        "thickbox",
        "/wp-includes/js/thickbox/thickbox.js",
        &["jquery"],
        Some("3.1-20121105"),
        true,
    );
    s.add_simple(
        "jcrop",
        "/wp-includes/js/jcrop/jquery.Jcrop.min.js",
        &["jquery"],
        Some("0.9.15"),
        false,
    );
    s.add_simple(
        "moxiejs",
        &format!("/wp-includes/js/plupload/moxie{sfx}.js"),
        &[],
        Some("1.3.5.1"),
        false,
    );
    s.add_simple(
        "plupload",
        &format!("/wp-includes/js/plupload/plupload{sfx}.js"),
        &["moxiejs"],
        Some("2.1.9"),
        false,
    );
    for h in ["all", "html5", "flash", "silverlight", "html4"] {
        s.add_simple(
            &format!("plupload-{h}"),
            "",
            &["plupload"],
            Some("2.1.1"),
            false,
        );
    }
    s.add_simple(
        "plupload-handlers",
        &format!("/wp-includes/js/plupload/handlers{sfx}.js"),
        &[
            "clipboard",
            "jquery",
            "plupload",
            "underscore",
            "wp-a11y",
            "wp-i18n",
        ],
        None,
        false,
    );
    s.add_simple(
        "wp-plupload",
        &format!("/wp-includes/js/plupload/wp-plupload{sfx}.js"),
        &["plupload", "jquery", "media-models"],
        None,
        true,
    );
    s.add_simple(
        "comment-reply",
        &format!("/wp-includes/js/comment-reply{sfx}.js"),
        &[],
        None,
        true,
    );
    s.add_data("comment-reply", "strategy", json!("async"));
    s.add_data("comment-reply", "fetchpriority", json!("low"));
    s.add_simple(
        "json2",
        &format!("/wp-includes/js/json2{sfx}.js"),
        &[],
        Some("2015-05-03"),
        false,
    );
    s.add_data(
        "json2",
        "conditional",
        json!("_required-conditional-dependency_"),
    );
    s.add_simple(
        "underscore",
        &format!("/wp-includes/js/underscore{dsfx}.js"),
        &[],
        Some("1.13.8"),
        true,
    );
    s.add_simple(
        "backbone",
        &format!("/wp-includes/js/backbone{dsfx}.js"),
        &["underscore", "jquery"],
        Some("1.6.1"),
        true,
    );
    s.add_simple(
        "wp-util",
        &format!("/wp-includes/js/wp-util{sfx}.js"),
        &["underscore", "jquery"],
        None,
        true,
    );
    s.add_simple(
        "wp-backbone",
        &format!("/wp-includes/js/wp-backbone{sfx}.js"),
        &["backbone", "wp-util"],
        None,
        true,
    );
    s.add_simple(
        "revisions",
        &format!("/wp-admin/js/revisions{sfx}.js"),
        &["wp-backbone", "jquery-ui-slider", "hoverIntent"],
        None,
        true,
    );
    s.add_simple(
        "imgareaselect",
        &format!("/wp-includes/js/imgareaselect/jquery.imgareaselect{sfx}.js"),
        &["jquery"],
        None,
        true,
    );
    s.add_simple(
        "mediaelement",
        "",
        &["jquery", "mediaelement-core", "mediaelement-migrate"],
        Some("4.2.17"),
        true,
    );
    s.add_simple(
        "mediaelement-core",
        &format!("/wp-includes/js/mediaelement/mediaelement-and-player{sfx}.js"),
        &[],
        Some("4.2.17"),
        true,
    );
    s.add_simple(
        "mediaelement-migrate",
        &format!("/wp-includes/js/mediaelement/mediaelement-migrate{sfx}.js"),
        &[],
        None,
        true,
    );
    s.add_simple(
        "mediaelement-vimeo",
        "/wp-includes/js/mediaelement/renderers/vimeo.min.js",
        &["mediaelement"],
        Some("4.2.17"),
        true,
    );
    s.add_simple(
        "wp-mediaelement",
        &format!("/wp-includes/js/mediaelement/wp-mediaelement{sfx}.js"),
        &["mediaelement"],
        None,
        true,
    );
    s.add_simple(
        "wp-codemirror",
        "/wp-includes/js/codemirror/codemirror.min.js",
        &[],
        Some("5.65.20"),
        false,
    );
    s.add_simple(
        "csslint",
        "/wp-includes/js/codemirror/csslint.js",
        &[],
        Some("1.0.5"),
        false,
    );
    s.add_simple(
        "esprima",
        "/wp-includes/js/codemirror/esprima.js",
        &[],
        Some("4.0.1"),
        false,
    );
    s.add_simple(
        "jshint",
        "/wp-includes/js/codemirror/fakejshint.js",
        &["esprima"],
        Some("2.9.5"),
        false,
    );
    s.add_simple(
        "jsonlint",
        "/wp-includes/js/codemirror/jsonlint.js",
        &[],
        Some("1.6.3"),
        false,
    );
    s.add_simple(
        "htmlhint",
        "/wp-includes/js/codemirror/htmlhint.js",
        &[],
        Some("1.9.2"),
        false,
    );
    s.add_simple(
        "htmlhint-kses",
        "/wp-includes/js/codemirror/htmlhint-kses.js",
        &["htmlhint"],
        None,
        false,
    );
    s.add_simple(
        "code-editor",
        &format!("/wp-admin/js/code-editor{sfx}.js"),
        &["jquery", "wp-codemirror", "underscore"],
        None,
        false,
    );
    s.add_simple(
        "wp-theme-plugin-editor",
        &format!("/wp-admin/js/theme-plugin-editor{sfx}.js"),
        &[
            "common",
            "wp-util",
            "wp-sanitize",
            "jquery",
            "jquery-ui-core",
            "wp-a11y",
            "underscore",
        ],
        None,
        true,
    );
    s.set_translations("wp-theme-plugin-editor", "default", "");
    s.add_simple(
        "wp-playlist",
        &format!("/wp-includes/js/mediaelement/wp-playlist{sfx}.js"),
        &["wp-util", "backbone", "mediaelement"],
        None,
        true,
    );
    s.add_simple(
        "zxcvbn-async",
        &format!("/wp-includes/js/zxcvbn-async{sfx}.js"),
        &[],
        Some("1.0"),
        false,
    );
    s.add_simple(
        "password-strength-meter",
        &format!("/wp-admin/js/password-strength-meter{sfx}.js"),
        &["jquery", "zxcvbn-async"],
        None,
        true,
    );
    s.set_translations("password-strength-meter", "default", "");
    s.add_simple(
        "password-toggle",
        &format!("/wp-admin/js/password-toggle{sfx}.js"),
        &[],
        None,
        true,
    );
    s.set_translations("password-toggle", "default", "");
    s.add_simple(
        "application-passwords",
        &format!("/wp-admin/js/application-passwords{sfx}.js"),
        &[
            "jquery",
            "wp-util",
            "wp-api-request",
            "wp-date",
            "wp-i18n",
            "wp-hooks",
        ],
        None,
        true,
    );
    s.set_translations("application-passwords", "default", "");
    s.add_simple(
        "auth-app",
        &format!("/wp-admin/js/auth-app{sfx}.js"),
        &["jquery", "wp-api-request", "wp-i18n", "wp-hooks"],
        None,
        true,
    );
    s.set_translations("auth-app", "default", "");
    s.add_simple(
        "user-profile",
        &format!("/wp-admin/js/user-profile{sfx}.js"),
        &[
            "clipboard",
            "jquery",
            "password-strength-meter",
            "wp-util",
            "wp-a11y",
        ],
        None,
        true,
    );
    s.set_translations("user-profile", "default", "");
    s.add_simple(
        "language-chooser",
        &format!("/wp-admin/js/language-chooser{sfx}.js"),
        &["jquery"],
        None,
        true,
    );
    s.add_simple(
        "user-suggest",
        &format!("/wp-admin/js/user-suggest{sfx}.js"),
        &["jquery-ui-autocomplete"],
        None,
        true,
    );
    s.add_simple(
        "admin-bar",
        &format!("/wp-includes/js/admin-bar{sfx}.js"),
        &["hoverintent-js"],
        None,
        true,
    );
    s.add_simple(
        "wplink",
        &format!("/wp-includes/js/wplink{sfx}.js"),
        &["common", "jquery", "wp-a11y", "wp-i18n"],
        None,
        true,
    );
    s.set_translations("wplink", "default", "");
    s.add_simple(
        "wpdialogs",
        &format!("/wp-includes/js/wpdialog{sfx}.js"),
        &["jquery-ui-dialog"],
        None,
        true,
    );
    s.add_simple(
        "word-count",
        &format!("/wp-admin/js/word-count{sfx}.js"),
        &[],
        None,
        true,
    );
    s.add_simple(
        "media-upload",
        &format!("/wp-admin/js/media-upload{sfx}.js"),
        &["thickbox", "shortcode"],
        None,
        true,
    );
    s.add_simple(
        "hoverIntent",
        &format!("/wp-includes/js/hoverIntent{sfx}.js"),
        &["jquery"],
        Some("1.10.2"),
        true,
    );
    s.add_simple(
        "hoverintent-js",
        "/wp-includes/js/hoverintent-js.min.js",
        &[],
        Some("2.2.1"),
        true,
    );
    s.add_simple(
        "customize-base",
        &format!("/wp-includes/js/customize-base{sfx}.js"),
        &["jquery", "underscore"],
        None,
        true,
    );
    s.add_simple(
        "customize-loader",
        &format!("/wp-includes/js/customize-loader{sfx}.js"),
        &["customize-base"],
        None,
        true,
    );
    s.add_simple(
        "customize-preview",
        &format!("/wp-includes/js/customize-preview{sfx}.js"),
        &["wp-a11y", "customize-base"],
        None,
        true,
    );
    s.add_simple(
        "customize-models",
        "/wp-includes/js/customize-models.js",
        &["underscore", "backbone"],
        None,
        true,
    );
    s.add_simple(
        "customize-views",
        "/wp-includes/js/customize-views.js",
        &[
            "jquery",
            "underscore",
            "imgareaselect",
            "customize-models",
            "media-editor",
            "media-views",
        ],
        None,
        true,
    );
    s.add_simple(
        "customize-controls",
        &format!("/wp-admin/js/customize-controls{sfx}.js"),
        &["customize-base", "wp-a11y", "wp-util", "jquery-ui-core"],
        None,
        true,
    );
    s.add_simple(
        "customize-selective-refresh",
        &format!("/wp-includes/js/customize-selective-refresh{sfx}.js"),
        &["jquery", "wp-util", "customize-preview"],
        None,
        true,
    );
    s.add_simple(
        "customize-widgets",
        &format!("/wp-admin/js/customize-widgets{sfx}.js"),
        &[
            "jquery",
            "jquery-ui-sortable",
            "jquery-ui-droppable",
            "wp-backbone",
            "customize-controls",
        ],
        None,
        true,
    );
    s.add_simple(
        "customize-preview-widgets",
        &format!("/wp-includes/js/customize-preview-widgets{sfx}.js"),
        &[
            "jquery",
            "wp-util",
            "customize-preview",
            "customize-selective-refresh",
        ],
        None,
        true,
    );
    s.add_simple(
        "customize-nav-menus",
        &format!("/wp-admin/js/customize-nav-menus{sfx}.js"),
        &[
            "jquery",
            "wp-backbone",
            "customize-controls",
            "accordion",
            "nav-menu",
            "wp-sanitize",
        ],
        None,
        true,
    );
    s.add_simple(
        "customize-preview-nav-menus",
        &format!("/wp-includes/js/customize-preview-nav-menus{sfx}.js"),
        &[
            "jquery",
            "wp-util",
            "customize-preview",
            "customize-selective-refresh",
        ],
        None,
        true,
    );
    s.add_simple(
        "wp-custom-header",
        &format!("/wp-includes/js/wp-custom-header{sfx}.js"),
        &["wp-a11y"],
        None,
        true,
    );
    s.add_simple(
        "accordion",
        &format!("/wp-admin/js/accordion{sfx}.js"),
        &["jquery"],
        None,
        true,
    );
    s.add_simple(
        "shortcode",
        &format!("/wp-includes/js/shortcode{sfx}.js"),
        &["underscore"],
        None,
        true,
    );
    s.add_simple(
        "media-models",
        &format!("/wp-includes/js/media-models{sfx}.js"),
        &["wp-backbone"],
        None,
        true,
    );
    s.add_simple(
        "wp-embed",
        &format!("/wp-includes/js/wp-embed{sfx}.js"),
        &[],
        None,
        false,
    );
    s.add_data("wp-embed", "strategy", json!("defer"));
    s.add_simple(
        "media-views",
        &format!("/wp-includes/js/media-views{sfx}.js"),
        &[
            "utils",
            "media-models",
            "wp-plupload",
            "jquery-ui-sortable",
            "wp-mediaelement",
            "wp-api-request",
            "wp-a11y",
            "clipboard",
        ],
        None,
        true,
    );
    s.set_translations("media-views", "default", "");
    s.add_simple(
        "media-editor",
        &format!("/wp-includes/js/media-editor{sfx}.js"),
        &["shortcode", "media-views"],
        None,
        true,
    );
    s.set_translations("media-editor", "default", "");
    s.add_simple(
        "media-audiovideo",
        &format!("/wp-includes/js/media-audiovideo{sfx}.js"),
        &["media-editor"],
        None,
        true,
    );
    s.add_simple(
        "mce-view",
        &format!("/wp-includes/js/mce-view{sfx}.js"),
        &["shortcode", "jquery", "media-views", "media-audiovideo"],
        None,
        true,
    );
    s.add_simple(
        "wp-api",
        &format!("/wp-includes/js/wp-api{sfx}.js"),
        &["jquery", "backbone", "underscore", "wp-api-request"],
        None,
        true,
    );
    if is_admin {
        s.add_simple(
            "admin-tags",
            &format!("/wp-admin/js/tags{sfx}.js"),
            &["jquery", "wp-ajax-response"],
            None,
            true,
        );
        s.set_translations("admin-tags", "default", "");
        s.add_simple(
            "admin-comments",
            &format!("/wp-admin/js/edit-comments{sfx}.js"),
            &["wp-lists", "quicktags", "jquery-query", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("admin-comments", "default", "");
        s.add_simple(
            "xfn",
            &format!("/wp-admin/js/xfn{sfx}.js"),
            &["jquery"],
            None,
            true,
        );
        s.add_simple(
            "postbox",
            &format!("/wp-admin/js/postbox{sfx}.js"),
            &["jquery-ui-sortable", "wp-a11y", "wp-tooltip"],
            None,
            true,
        );
        s.set_translations("postbox", "default", "");
        s.add_simple(
            "tags-box",
            &format!("/wp-admin/js/tags-box{sfx}.js"),
            &["jquery", "tags-suggest"],
            None,
            true,
        );
        s.set_translations("tags-box", "default", "");
        s.add_simple(
            "tags-suggest",
            &format!("/wp-admin/js/tags-suggest{sfx}.js"),
            &["common", "jquery-ui-autocomplete", "wp-a11y", "wp-i18n"],
            None,
            true,
        );
        s.set_translations("tags-suggest", "default", "");
        s.add_simple(
            "post",
            &format!("/wp-admin/js/post{sfx}.js"),
            &[
                "suggest",
                "wp-lists",
                "postbox",
                "tags-box",
                "underscore",
                "word-count",
                "wp-a11y",
                "wp-sanitize",
                "clipboard",
            ],
            None,
            true,
        );
        s.set_translations("post", "default", "");
        s.add_simple(
            "editor-expand",
            &format!("/wp-admin/js/editor-expand{sfx}.js"),
            &["jquery", "underscore"],
            None,
            true,
        );
        s.add_simple(
            "link",
            &format!("/wp-admin/js/link{sfx}.js"),
            &["wp-lists", "postbox"],
            None,
            true,
        );
        s.add_simple(
            "comment",
            &format!("/wp-admin/js/comment{sfx}.js"),
            &["jquery", "postbox"],
            None,
            true,
        );
        s.set_translations("comment", "default", "");
        s.add_simple(
            "admin-gallery",
            &format!("/wp-admin/js/gallery{sfx}.js"),
            &["jquery-ui-sortable"],
            None,
            false,
        );
        s.add_simple(
            "admin-widgets",
            &format!("/wp-admin/js/widgets{sfx}.js"),
            &[
                "jquery-ui-sortable",
                "jquery-ui-draggable",
                "jquery-ui-droppable",
                "wp-a11y",
            ],
            None,
            true,
        );
        s.set_translations("admin-widgets", "default", "");
        s.add_simple(
            "media-widgets",
            &format!("/wp-admin/js/widgets/media-widgets{sfx}.js"),
            &["jquery", "media-models", "media-views", "wp-api-request"],
            None,
            false,
        );
        s.add_inline_script("media-widgets", "wp.mediaWidgets.init();", "after");
        s.add_simple(
            "media-audio-widget",
            &format!("/wp-admin/js/widgets/media-audio-widget{sfx}.js"),
            &["media-widgets", "media-audiovideo"],
            None,
            false,
        );
        s.add_simple(
            "media-image-widget",
            &format!("/wp-admin/js/widgets/media-image-widget{sfx}.js"),
            &["media-widgets"],
            None,
            false,
        );
        s.add_simple(
            "media-gallery-widget",
            &format!("/wp-admin/js/widgets/media-gallery-widget{sfx}.js"),
            &["media-widgets"],
            None,
            false,
        );
        s.add_simple(
            "media-video-widget",
            &format!("/wp-admin/js/widgets/media-video-widget{sfx}.js"),
            &["media-widgets", "media-audiovideo", "wp-api-request"],
            None,
            false,
        );
        s.add_simple(
            "text-widgets",
            &format!("/wp-admin/js/widgets/text-widgets{sfx}.js"),
            &["jquery", "backbone", "editor", "wp-util", "wp-a11y"],
            None,
            false,
        );
        s.add_simple(
            "custom-html-widgets",
            &format!("/wp-admin/js/widgets/custom-html-widgets{sfx}.js"),
            &["jquery", "backbone", "wp-util", "jquery-ui-core", "wp-a11y"],
            None,
            false,
        );
        s.add_simple(
            "theme",
            &format!("/wp-admin/js/theme{sfx}.js"),
            &["wp-backbone", "wp-a11y", "customize-base"],
            None,
            true,
        );
        s.add_simple(
            "inline-edit-post",
            &format!("/wp-admin/js/inline-edit-post{sfx}.js"),
            &["jquery", "tags-suggest", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("inline-edit-post", "default", "");
        s.add_simple(
            "inline-edit-tax",
            &format!("/wp-admin/js/inline-edit-tax{sfx}.js"),
            &["jquery", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("inline-edit-tax", "default", "");
        s.add_simple(
            "plugin-install",
            &format!("/wp-admin/js/plugin-install{sfx}.js"),
            &["jquery", "jquery-ui-core", "thickbox"],
            None,
            true,
        );
        s.set_translations("plugin-install", "default", "");
        s.add_simple(
            "site-health",
            &format!("/wp-admin/js/site-health{sfx}.js"),
            &[
                "clipboard",
                "jquery",
                "wp-util",
                "wp-a11y",
                "wp-api-request",
                "wp-url",
                "wp-i18n",
                "wp-hooks",
            ],
            None,
            true,
        );
        s.set_translations("site-health", "default", "");
        s.add_simple(
            "privacy-tools",
            &format!("/wp-admin/js/privacy-tools{sfx}.js"),
            &["jquery", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("privacy-tools", "default", "");
        s.add_simple(
            "updates",
            &format!("/wp-admin/js/updates{sfx}.js"),
            &[
                "common",
                "jquery",
                "wp-util",
                "wp-a11y",
                "wp-sanitize",
                "wp-i18n",
            ],
            None,
            true,
        );
        s.set_translations("updates", "default", "");
        s.add_simple(
            "farbtastic",
            "/wp-admin/js/farbtastic.js",
            &["jquery"],
            Some("1.2"),
            false,
        );
        s.add_simple(
            "iris",
            "/wp-admin/js/iris.min.js",
            &[
                "jquery-ui-draggable",
                "jquery-ui-slider",
                "jquery-touch-punch",
            ],
            Some("1.1.1"),
            true,
        );
        s.add_simple(
            "wp-color-picker",
            &format!("/wp-admin/js/color-picker{sfx}.js"),
            &["iris"],
            None,
            true,
        );
        s.set_translations("wp-color-picker", "default", "");
        s.add_simple(
            "dashboard",
            &format!("/wp-admin/js/dashboard{sfx}.js"),
            &[
                "common",
                "jquery",
                "admin-comments",
                "postbox",
                "wp-util",
                "wp-a11y",
                "wp-date",
            ],
            None,
            true,
        );
        s.set_translations("dashboard", "default", "");
        s.add_simple(
            "list-revisions",
            &format!("/wp-includes/js/wp-list-revisions{sfx}.js"),
            &[],
            None,
            false,
        );
        s.add_simple(
            "media-grid",
            &format!("/wp-includes/js/media-grid{sfx}.js"),
            &["media-editor"],
            None,
            true,
        );
        s.add_simple(
            "media",
            &format!("/wp-admin/js/media{sfx}.js"),
            &["jquery", "clipboard", "wp-i18n", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("media", "default", "");
        s.add_simple(
            "image-edit",
            &format!("/wp-admin/js/image-edit{sfx}.js"),
            &["jquery", "jquery-ui-core", "imgareaselect", "wp-a11y"],
            None,
            true,
        );
        s.set_translations("image-edit", "default", "");
        s.add_simple(
            "set-post-thumbnail",
            &format!("/wp-admin/js/set-post-thumbnail{sfx}.js"),
            &["jquery"],
            None,
            true,
        );
        s.set_translations("set-post-thumbnail", "default", "");
        s.add_simple(
            "nav-menu",
            &format!("/wp-admin/js/nav-menu{sfx}.js"),
            &[
                "jquery-ui-sortable",
                "jquery-ui-draggable",
                "jquery-ui-droppable",
                "wp-lists",
                "postbox",
                "underscore",
            ],
            None,
            false,
        );
        s.set_translations("nav-menu", "default", "");
        s.add_simple(
            "custom-header",
            "/wp-admin/js/custom-header.js",
            &["jquery-masonry"],
            None,
            true,
        );
        s.add_simple(
            "custom-background",
            &format!("/wp-admin/js/custom-background{sfx}.js"),
            &["wp-color-picker", "media-views"],
            None,
            true,
        );
        s.add_simple(
            "media-gallery",
            &format!("/wp-admin/js/media-gallery{sfx}.js"),
            &["jquery"],
            None,
            true,
        );
        s.add_simple(
            "svg-painter",
            "/wp-admin/js/svg-painter.js",
            &["jquery"],
            None,
            true,
        );
    }
}

/// `SITECOOKIEPATH`.
pub fn sitecookiepath(ctx: &Ctx) -> String {
    if let Some(p) = ctx.cfg().constant("SITECOOKIEPATH") {
        return p.to_string();
    }
    let siteurl = format!("{}/", rf_core::options::get_option_str(ctx, "siteurl"));
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)https?://[^/]+").unwrap());
    RE.replace(&siteurl, "").into_owned()
}

/// Work around rf-core's `set_url_scheme( $url, 'relative' )`, which turns a site URL without a
/// path into `/` (PHP: `''`), so `site_url( 'x', 'relative' )` yields `//x` instead of `/x`.
fn fix_relative(url: String) -> String {
    match url.strip_prefix("//") {
        Some(rest) => format!("/{rest}"),
        None => url,
    }
}

/// `admin_url( $path, 'relative' )`.
pub fn admin_url_relative(ctx: &Ctx, path: &str) -> String {
    fix_relative(rf_core::links::admin_url_scheme(ctx, path, "relative"))
}

/// `includes_url( $path, $scheme )`.
pub fn includes_url_scheme(ctx: &Ctx, path: &str, scheme: Option<&str>) -> String {
    let url = rf_core::links::site_url_scheme(ctx, "/wp-includes/", scheme);
    let url = if scheme == Some("relative") {
        fix_relative(url)
    } else {
        url
    };
    let url = if path.is_empty() {
        url
    } else {
        format!("{url}{}", path.trim_start_matches('/'))
    };
    rf_core::hooks::apply_filters_str(ctx, "includes_url", url, &[json!(path), json!(scheme)])
}

fn uploader_l10n(ctx: &Ctx) -> Value {
    json!({
        "queue_limit_exceeded": __(ctx, "You have attempted to queue too many files."),
        "file_exceeds_size_limit": __(ctx, "%s exceeds the maximum upload size for this site."),
        "zero_byte_file": __(ctx, "This file is empty. Please try another."),
        "invalid_filetype": __(ctx, "This file cannot be processed by the web server."),
        "not_an_image": __(ctx, "This file is not an image. Please try another."),
        "image_memory_exceeded": __(ctx, "Memory exceeded. Please try another smaller file."),
        "image_dimensions_exceeded": __(ctx, "This is larger than the maximum size. Please try another."),
        "default_error": __(ctx, "An error occurred in the upload. Please try again later."),
        "missing_upload_url": __(ctx, "There was a configuration error. Please contact the server administrator."),
        "upload_limit_exceeded": __(ctx, "You may only upload 1 file."),
        "http_error": __(ctx, "Unexpected response from the server. The file may have been uploaded successfully. Check in the Media Library or reload the page."),
        "http_error_image": __(ctx, "The server cannot process the image. This can happen if the server is busy or does not have enough resources to complete the task. Uploading a smaller image may help. Suggested maximum size is 2560 pixels."),
        "upload_failed": __(ctx, "Upload failed."),
        "big_upload_failed": __(ctx, "Please try uploading this file with the %1$sbrowser uploader%2$s."),
        "big_upload_queued": __(ctx, "%s exceeds the maximum upload size for the multi-file uploader when used in your browser."),
        "io_error": __(ctx, "IO error."),
        "security_error": __(ctx, "Security error."),
        "file_cancelled": __(ctx, "File canceled."),
        "upload_stopped": __(ctx, "Upload stopped."),
        "dismiss": __(ctx, "Dismiss"),
        "crunching": __(ctx, "Crunching&hellip;"),
        "deleted": __(ctx, "moved to the Trash."),
        "error_uploading": __(ctx, "&#8220;%s&#8221; has failed to upload."),
        "unsupported_image": __(ctx, "The server cannot process HEIC images. Convert it to JPEG before uploading."),
        "noneditable_image": __(ctx, "The web server cannot generate responsive image sizes for this image. Convert it to JPEG or PNG before uploading."),
        "file_url_copied": __(ctx, "The file URL has been copied to your clipboard"),
    })
}

fn mejs_strings(ctx: &Ctx) -> Value {
    let pairs: &[(&str, &str)] = &[
        ("mejs.download-file", "Download File"),
        (
            "mejs.install-flash",
            "You are using a browser that does not have Flash player enabled or installed. Please turn on your Flash player plugin or download the latest version from https://get.adobe.com/flashplayer/",
        ),
        ("mejs.fullscreen", "Fullscreen"),
        ("mejs.play", "Play"),
        ("mejs.pause", "Pause"),
        ("mejs.time-slider", "Time Slider"),
        (
            "mejs.time-help-text",
            "Use Left/Right Arrow keys to advance one second, Up/Down arrows to advance ten seconds.",
        ),
        ("mejs.live-broadcast", "Live Broadcast"),
        (
            "mejs.volume-help-text",
            "Use Up/Down Arrow keys to increase or decrease volume.",
        ),
        ("mejs.unmute", "Unmute"),
        ("mejs.mute", "Mute"),
        ("mejs.volume-slider", "Volume Slider"),
        ("mejs.video-player", "Video Player"),
        ("mejs.audio-player", "Audio Player"),
        ("mejs.captions-subtitles", "Captions/Subtitles"),
        ("mejs.captions-chapters", "Chapters"),
        ("mejs.none", "None"),
        ("mejs.afrikaans", "Afrikaans"),
        ("mejs.albanian", "Albanian"),
        ("mejs.arabic", "Arabic"),
        ("mejs.belarusian", "Belarusian"),
        ("mejs.bulgarian", "Bulgarian"),
        ("mejs.catalan", "Catalan"),
        ("mejs.chinese", "Chinese"),
        ("mejs.chinese-simplified", "Chinese (Simplified)"),
        ("mejs.chinese-traditional", "Chinese (Traditional)"),
        ("mejs.croatian", "Croatian"),
        ("mejs.czech", "Czech"),
        ("mejs.danish", "Danish"),
        ("mejs.dutch", "Dutch"),
        ("mejs.english", "English"),
        ("mejs.estonian", "Estonian"),
        ("mejs.filipino", "Filipino"),
        ("mejs.finnish", "Finnish"),
        ("mejs.french", "French"),
        ("mejs.galician", "Galician"),
        ("mejs.german", "German"),
        ("mejs.greek", "Greek"),
        ("mejs.haitian-creole", "Haitian Creole"),
        ("mejs.hebrew", "Hebrew"),
        ("mejs.hindi", "Hindi"),
        ("mejs.hungarian", "Hungarian"),
        ("mejs.icelandic", "Icelandic"),
        ("mejs.indonesian", "Indonesian"),
        ("mejs.irish", "Irish"),
        ("mejs.italian", "Italian"),
        ("mejs.japanese", "Japanese"),
        ("mejs.korean", "Korean"),
        ("mejs.latvian", "Latvian"),
        ("mejs.lithuanian", "Lithuanian"),
        ("mejs.macedonian", "Macedonian"),
        ("mejs.malay", "Malay"),
        ("mejs.maltese", "Maltese"),
        ("mejs.norwegian", "Norwegian"),
        ("mejs.persian", "Persian"),
        ("mejs.polish", "Polish"),
        ("mejs.portuguese", "Portuguese"),
        ("mejs.romanian", "Romanian"),
        ("mejs.russian", "Russian"),
        ("mejs.serbian", "Serbian"),
        ("mejs.slovak", "Slovak"),
        ("mejs.slovenian", "Slovenian"),
        ("mejs.spanish", "Spanish"),
        ("mejs.swahili", "Swahili"),
        ("mejs.swedish", "Swedish"),
        ("mejs.tagalog", "Tagalog"),
        ("mejs.thai", "Thai"),
        ("mejs.turkish", "Turkish"),
        ("mejs.ukrainian", "Ukrainian"),
        ("mejs.vietnamese", "Vietnamese"),
        ("mejs.welsh", "Welsh"),
        ("mejs.yiddish", "Yiddish"),
    ];
    Value::Object(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), json!(__(ctx, v))))
            .collect(),
    )
}

/// The `did_action( 'init' )` part of `wp_default_scripts()`: base URL, localizations and
/// inline scripts that depend on the request, user, locale or options.
pub fn wp_default_scripts_request(ctx: &Ctx, s: &mut WpScripts) {
    let siteurl = rf_core::links::site_url(ctx, "");
    s.base_url = siteurl.clone();
    s.content_url = ctx
        .cfg()
        .constant("WP_CONTENT_URL")
        .unwrap_or("")
        .to_string();
    s.default_version = env::wp_version().to_string();
    s.default_dirs = vec!["/wp-admin/js/".into(), "/wp-includes/js/".into()];
    let is_admin = env::is_admin(ctx);
    let installing = env::wp_installing(ctx);
    let uid = ctx.current_user_id();

    s.localize(
        "utils",
        "userSettings",
        json!({
            "url": sitecookiepath(ctx),
            "uid": uid.to_string(),
            "time": ctx.time().to_string(),
            "secure": if siteurl.starts_with("https://") { "1" } else { "" },
        }),
    );

    let observer_ids = apply_filters(
        ctx,
        "bulk_action_observer_ids",
        json!({"bulk_action": "action", "changeit": "new_role"}),
        &[],
    );
    s.localize("common", "bulkActionObserverIds", observer_ids);

    s.localize(
        "quicktags",
        "quicktagsL10n",
        json!({
            "closeAllOpenTags": __(ctx, "Close all open tags"),
            "closeTags": __(ctx, "close tags"),
            "enterURL": __(ctx, "Enter the URL"),
            "enterImageURL": __(ctx, "Enter the URL of the image"),
            "enterImageDescription": __(ctx, "Enter a description of the image"),
            "textdirection": __(ctx, "text direction"),
            "toggleTextdirection": __(ctx, "Switch Editor Text Direction"),
            "dfw": __(ctx, "Distraction-free writing mode"),
            "strong": __(ctx, "Bold"),
            "strongClose": __(ctx, "Close bold tag"),
            "em": __(ctx, "Italic"),
            "emClose": __(ctx, "Close italic tag"),
            "link": __(ctx, "Insert link"),
            "blockquote": __(ctx, "Blockquote"),
            "blockquoteClose": __(ctx, "Close blockquote tag"),
            "del": __(ctx, "Deleted text (strikethrough)"),
            "delClose": __(ctx, "Close deleted text tag"),
            "ins": __(ctx, "Inserted text"),
            "insClose": __(ctx, "Close inserted text tag"),
            "image": __(ctx, "Insert image"),
            "ul": __(ctx, "Bulleted list"),
            "ulClose": __(ctx, "Close bulleted list tag"),
            "ol": __(ctx, "Numbered list"),
            "olClose": __(ctx, "Close numbered list tag"),
            "li": __(ctx, "List item"),
            "liClose": __(ctx, "Close list item tag"),
            "code": __(ctx, "Code"),
            "codeClose": __(ctx, "Close code tag"),
            "more": __(ctx, "Insert Read More tag"),
        }),
    );

    s.localize(
        "wp-ajax-response",
        "wpAjax",
        json!({
            "noPerm": __(ctx, "Sorry, you are not allowed to do that."),
            "broken": __(ctx, "An error occurred while processing your request. Please try again later."),
        }),
    );

    let rest_root = esc::esc_url_raw(ctx, &rf_core::links::rest_url(ctx, ""));
    s.localize(
        "wp-api-request",
        "wpApiSettings",
        json!({
            "root": rest_root,
            "nonce": if installing { String::new() } else { env::wp_create_nonce(ctx, "wp_rest") },
            "versionString": "wp/v2/",
        }),
    );

    let hb = apply_filters(ctx, "heartbeat_settings", Value::Array(vec![]), &[]);
    s.localize("heartbeat", "heartbeatSettings", hb);

    s.localize(
        "thickbox",
        "thickboxL10n",
        json!({
            "next": __(ctx, "Next &gt;"),
            "prev": __(ctx, "&lt; Prev"),
            "image": __(ctx, "Image"),
            "of": __(ctx, "of"),
            "close": __(ctx, "Close"),
            "noiframes": __(ctx, "This feature requires inline frames. You have iframes disabled or your browser does not support them."),
            "loadingAnimation": includes_url_scheme(ctx, "js/thickbox/loadingAnimation.gif", None),
        }),
    );

    let up = uploader_l10n(ctx);
    s.localize("plupload-handlers", "pluploadL10n", up.clone());
    s.localize("wp-plupload", "pluploadL10n", up);

    s.localize(
        "wp-util",
        "_wpUtilSettings",
        json!({ "ajax": { "url": admin_url_relative(ctx, "admin-ajax.php") } }),
    );

    let lang = {
        let l = env::determine_locale(ctx);
        l.split(['_', '-'])
            .find(|p| !p.is_empty())
            .unwrap_or("")
            .to_lowercase()
    };
    let mejs = json!({ "language": lang, "strings": mejs_strings(ctx) });
    s.add_inline_script(
        "mediaelement-core",
        &format!(
            "var mejsL10n = {};",
            env::json_hex_tag_unescaped_slashes(&mejs)
        ),
        "before",
    );

    let mejs_settings = json!({
        "pluginPath": includes_url_scheme(ctx, "js/mediaelement/", Some("relative")),
        "classPrefix": "mejs-",
        "stretching": "responsive",
        "audioShortcodeLibrary": rf_core::hooks::apply_filters_str(ctx, "wp_audio_shortcode_library", "mediaelement", &[]),
        "videoShortcodeLibrary": rf_core::hooks::apply_filters_str(ctx, "wp_video_shortcode_library", "mediaelement", &[]),
    });
    let mejs_settings = apply_filters(ctx, "mejs_settings", mejs_settings, &[]);
    s.localize("mediaelement", "_wpmejsSettings", mejs_settings);

    s.localize(
        "zxcvbn-async",
        "_zxcvbnSettings",
        json!({ "src": includes_url_scheme(ctx, "/js/zxcvbn.min.js", None) }),
    );

    s.localize(
        "password-strength-meter",
        "pwsL10n",
        json!({
            "unknown": _x(ctx, "Password strength unknown", "password strength"),
            "short": _x(ctx, "Very weak", "password strength"),
            "bad": _x(ctx, "Weak", "password strength"),
            "good": _x(ctx, "Medium", "password strength"),
            "strong": _x(ctx, "Strong", "password strength"),
            "mismatch": _x(ctx, "Mismatch", "password mismatch"),
        }),
    );

    let user_id = ctx
        .req
        .query("user_id")
        .map(rf_core::php::intval)
        .unwrap_or(0);
    s.localize(
        "user-profile",
        "userProfileL10n",
        json!({
            "user_id": user_id,
            "nonce": if installing { String::new() } else { env::wp_create_nonce(ctx, &format!("reset-password-for-{user_id}")) },
        }),
    );

    s.localize(
        "wplink",
        "wpLinkL10n",
        json!({
            "title": __(ctx, "Insert/edit link"),
            "update": __(ctx, "Update"),
            "save": __(ctx, "Add Link"),
            "noTitle": __(ctx, "(no title)"),
            "noMatchesFound": __(ctx, "No results found."),
            "linkSelected": __(ctx, "Link selected."),
            "linkInserted": __(ctx, "Link inserted."),
            "minInputLength": rf_core::php::intval(&_x(ctx, "3", "minimum input length for searching post links")),
        }),
    );

    let theme_install = __(ctx, "You will not be able to install new themes from here yet since your install requires SFTP credentials. For now, please <a href=\"%s\">add themes in the admin</a>.")
    .replacen("%s", &esc::esc_url(ctx, &rf_core::links::admin_url(ctx, "theme-install.php")), 1);
    let button = format!(
        "<button type=\"button\" data-action=\"{}\" class=\"button switch-to-editor\">{}</button>",
        esc::esc_url(ctx, &rf_core::links::admin_url(ctx, "site-editor.php")),
        __(ctx, "Use Site Editor")
    );
    let block_theme_notification = __(ctx, "Hurray! Your theme supports site editing with blocks. <a href=\"%1$s\">Tell me more</a>. %2$s")
        .replacen("%1$s", &__(ctx, "https://wordpress.org/documentation/article/site-editor/"), 1)
        .replacen("%2$s", &button, 1);
    s.localize(
        "customize-controls",
        "_wpCustomizeControlsL10n",
        json!({
            "activate": __(ctx, "Activate &amp; Publish"),
            "save": __(ctx, "Save &amp; Publish"),
            "publish": __(ctx, "Publish"),
            "published": __(ctx, "Published"),
            "saveDraft": __(ctx, "Save Draft"),
            "draftSaved": __(ctx, "Draft Saved"),
            "updating": __(ctx, "Updating"),
            "schedule": _x(ctx, "Schedule", "customizer changeset action/button label"),
            "scheduled": _x(ctx, "Scheduled", "customizer changeset status"),
            "invalid": __(ctx, "Invalid"),
            "saveBeforeShare": __(ctx, "Please save your changes in order to share the preview."),
            "futureDateError": __(ctx, "You must supply a future date to schedule."),
            "saveAlert": __(ctx, "The changes you made will be lost if you navigate away from this page."),
            "saved": __(ctx, "Saved"),
            "cancel": __(ctx, "Cancel"),
            "close": __(ctx, "Close"),
            "action": __(ctx, "Action"),
            "discardChanges": __(ctx, "Discard changes"),
            "cheatin": __(ctx, "An error occurred. Please try again later."),
            "notAllowedHeading": __(ctx, "You need a higher level of permission."),
            "notAllowed": __(ctx, "Sorry, you are not allowed to customize this site."),
            "previewIframeTitle": __(ctx, "Site Preview"),
            "loginIframeTitle": __(ctx, "Session expired"),
            "collapseSidebar": _x(ctx, "Hide Controls", "label for hide controls button without length constraints"),
            "expandSidebar": _x(ctx, "Show Controls", "label for hide controls button without length constraints"),
            "untitledBlogName": __(ctx, "(Untitled)"),
            "unknownRequestFail": __(ctx, "Looks like something&#8217;s gone wrong. Wait a couple seconds, and then try again."),
            "themeDownloading": __(ctx, "Downloading your new theme&hellip;"),
            "themePreviewWait": __(ctx, "Setting up your live preview. This may take a bit."),
            "revertingChanges": __(ctx, "Reverting unpublished changes&hellip;"),
            "trashConfirm": __(ctx, "Are you sure you want to discard your unpublished changes?"),
            "takenOverMessage": __(ctx, "%s has taken over and is currently customizing."),
            "autosaveNotice": __(ctx, "There is a more recent autosave of your changes than the one you are previewing. <a href=\"%s\">Restore the autosave</a>"),
            "videoHeaderNotice": __(ctx, "This theme does not support video headers on this page. Navigate to the front page or another page that supports video headers."),
            "allowedFiles": __(ctx, "Allowed Files"),
            "customCssError": {
                "singular": _n(ctx, "There is %d error which must be fixed before you can save.", "There are %d errors which must be fixed before you can save.", 1),
                "plural": _n(ctx, "There is %d error which must be fixed before you can save.", "There are %d errors which must be fixed before you can save.", 2),
            },
            "pageOnFrontError": __(ctx, "Homepage and posts page must be different."),
            "saveBlockedError": {
                "singular": _n(ctx, "Unable to save due to %s invalid setting.", "Unable to save due to %s invalid settings.", 1),
                "plural": _n(ctx, "Unable to save due to %s invalid setting.", "Unable to save due to %s invalid settings.", 2),
            },
            "scheduleDescription": __(ctx, "Schedule your customization changes to publish (\"go live\") at a future date."),
            "themePreviewUnavailable": __(ctx, "Sorry, you cannot preview new themes when you have changes scheduled or saved as a draft. Please publish your changes, or wait until they publish to preview new themes."),
            "themeInstallUnavailable": theme_install,
            "publishSettings": __(ctx, "Publish Settings"),
            "invalidDate": __(ctx, "Invalid date."),
            "invalidValue": __(ctx, "Invalid value."),
            "blockThemeNotification": block_theme_notification,
        }),
    );

    s.localize(
        "media-models",
        "_wpMediaModelsL10n",
        json!({ "settings": { "ajaxurl": admin_url_relative(ctx, "admin-ajax.php"), "post": { "id": 0 } } }),
    );

    if is_admin {
        s.localize(
            "admin-comments",
            "adminCommentsSettings",
            json!({
                "hotkeys_highlight_first": ctx.req.get.get("hotkeys_highlight_first").is_some(),
                "hotkeys_highlight_last": ctx.req.get.get("hotkeys_highlight_last").is_some(),
            }),
        );
        s.localize(
            "updates",
            "_wpUpdatesSettings",
            json!({ "ajax_nonce": if installing { String::new() } else { env::wp_create_nonce(ctx, "updates") } }),
        );
    }
}

fn settings_map(v: Value) -> rf_core::Map<String, Value> {
    match v {
        Value::Object(m) => m,
        Value::Array(a) => a
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => rf_core::Map::new(),
    }
}

/// `wp_heartbeat_settings( $settings )` (the default `heartbeat_settings` filter).
pub fn wp_heartbeat_settings(ctx: &Ctx, settings: Value, _args: &[Value]) -> Value {
    let mut m = settings_map(settings);
    if !env::is_admin(ctx) {
        m.insert(
            "ajaxurl".into(),
            json!(admin_url_relative(ctx, "admin-ajax.php")),
        );
    }
    if ctx.is_user_logged_in() {
        m.insert(
            "nonce".into(),
            json!(env::wp_create_nonce(ctx, "heartbeat-nonce")),
        );
    }
    if m.is_empty() {
        Value::Array(vec![])
    } else {
        Value::Object(m)
    }
}

/// `wp_heartbeat_set_suspension( $settings )` (admin `heartbeat_settings` filter; not hooked by
/// default, see `crate::register`).
pub fn wp_heartbeat_set_suspension(ctx: &Ctx, settings: Value, _args: &[Value]) -> Value {
    if !env::is_admin(ctx) {
        return settings;
    }
    let pagenow = env::pagenow(ctx);
    if ["post.php", "post-new.php", "edit.php"].contains(&pagenow.as_str()) {
        let mut m = settings_map(settings);
        m.insert("suspension".into(), json!("disable"));
        return Value::Object(m);
    }
    settings
}

/// `wp_just_in_time_script_localization()` (hooked to `wp_print_scripts`).
pub fn wp_just_in_time_script_localization(ctx: &Ctx) {
    let p = env::providers(ctx);
    let shortcodes: Vec<String> = p
        .shortcode_tags
        .as_ref()
        .map(|f| f(ctx))
        .unwrap_or_default();
    let autosave_interval = ctx
        .cfg()
        .constant("AUTOSAVE_INTERVAL")
        .map(rf_core::php::intval)
        .unwrap_or(60);
    crate::scripts::wp_localize_script(
        ctx,
        "autosave",
        "autosaveL10n",
        json!({ "autosaveInterval": autosave_interval, "blog_id": 1 }),
    );
    crate::scripts::wp_localize_script(
        ctx,
        "mce-view",
        "mceViewL10n",
        json!({ "shortcodes": shortcodes }),
    );
    crate::scripts::wp_localize_script(
        ctx,
        "word-count",
        "wordCountL10n",
        json!({ "type": wp_get_word_count_type(ctx), "shortcodes": shortcodes }),
    );
}

/// `wp_get_word_count_type()`.
pub fn wp_get_word_count_type(ctx: &Ctx) -> String {
    if let Some(f) = &env::providers(ctx).word_count_type {
        return f(ctx);
    }
    let t = _x(ctx, "words", "Word count type. Do not translate!");
    if [
        "characters_excluding_spaces",
        "characters_including_spaces",
        "words",
    ]
    .contains(&t.as_str())
    {
        t
    } else {
        "words".into()
    }
}

/// `wp_localize_jquery_ui_datepicker()` (hooked to `wp_enqueue_scripts`/`admin_enqueue_scripts` at 1000).
pub fn wp_localize_jquery_ui_datepicker(ctx: &Ctx) {
    if !crate::scripts::wp_script_is(ctx, "jquery-ui-datepicker", "enqueued") {
        return;
    }
    let loc = env::wp_locale(ctx);
    let date_format = rf_core::options::get_option_str(ctx, "date_format");
    // PHP str_replace with arrays applies each pair sequentially over the whole string.
    let pairs = [
        ("d", "dd"),
        ("j", "d"),
        ("l", "DD"),
        ("z", "o"),
        ("F", "MM"),
        ("M", "M"),
        ("n", "m"),
        ("m", "mm"),
        ("Y", "yy"),
        ("y", "y"),
    ];
    let mut fmt = date_format;
    for (a, b) in pairs {
        fmt = fmt.replace(a, b);
    }
    let defaults = json!({
        "closeText": __(ctx, "Close"),
        "currentText": __(ctx, "Today"),
        "monthNames": loc.month,
        "monthNamesShort": loc.month_abbrev,
        "nextText": _x(ctx, "Next", "datepicker: navigate to next month"),
        "prevText": _x(ctx, "Previous", "datepicker: navigate to previous month"),
        "dayNames": loc.weekday,
        "dayNamesShort": loc.weekday_abbrev,
        "dayNamesMin": loc.weekday_initial,
        "dateFormat": fmt,
        "firstDay": rf_core::options::get_option_i64(ctx, "start_of_week").unsigned_abs(),
        "isRTL": loc.is_rtl(),
    });
    crate::scripts::wp_add_inline_script(
        ctx,
        "jquery-ui-datepicker",
        &format!(
            "jQuery(function(jQuery){{jQuery.datepicker.setDefaults({});}});",
            env::json_hex_tag_unescaped_slashes(&defaults)
        ),
        "after",
    );
}

/// `wp_localize_community_events()` (hooked to `admin_print_scripts-index.php` by the
/// dashboard). `cached_events` is `WP_Community_Events::get_cached_events()` (`false` when
/// nothing is cached); the IP-based location update belongs to the dashboard crate.
pub fn wp_localize_community_events(ctx: &Ctx, cached_events: Value) {
    if !crate::scripts::wp_script_is(ctx, "dashboard", "enqueued") {
        return;
    }
    crate::scripts::wp_localize_script(
        ctx,
        "dashboard",
        "communityEventsData",
        json!({
            "nonce": env::wp_create_nonce(ctx, "community_events"),
            "cache": cached_events,
            "time_format": rf_core::options::get_option(ctx, "time_format"),
        }),
    );
}
