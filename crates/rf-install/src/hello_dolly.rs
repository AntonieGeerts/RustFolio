//! Hello Dolly (`wp-content/plugins/hello.php`, version 1.7.2) as a RustFolio plugin.
//!
//! "This is not just a plugin, it symbolizes the hope and enthusiasm of an entire
//! generation summed up in two words sung most famously by Louis Armstrong: Hello, Dolly."
//!
//! When active (`hello.php` in `active_plugins`), every admin screen shows a random lyric
//! from *Hello, Dolly* in the upper right (`admin_notices`), positioned by a small
//! stylesheet printed on `admin_head` — byte-identical to the PHP plugin.
//!
//! Register it at boot with `b.add_plugin(rf_install::hello_dolly::plugin())`; the
//! server's bootstrap calls [`Plugin::load`] for active plugins, which adds the two hooks
//! for the request (like PHP including the plugin file).

use rf_core::plugin::{Plugin, PluginHeader};
use rf_core::{AppBuilder, Ctx};
use std::sync::Arc;

/// The plugin basename stored in `active_plugins`.
pub const FILE: &str = "hello.php";

/// `$lyrics` of `hello_dolly_get_lyric()` (one lyric per line).
pub const LYRICS: &str = "Hello, Dolly
Well, hello, Dolly
It's so nice to have you back where you belong
You're lookin' swell, Dolly
I can tell, Dolly
You're still glowin', you're still crowin'
You're still goin' strong
I feel the room swayin'
While the band's playin'
One of our old favorite songs from way back when
So, take her wrap, fellas
Dolly, never go away again
Hello, Dolly
Well, hello, Dolly
It's so nice to have you back where you belong
You're lookin' swell, Dolly
I can tell, Dolly
You're still glowin', you're still crowin'
You're still goin' strong
I feel the room swayin'
While the band's playin'
One of our old favorite songs from way back when
So, golly, gee, fellas
Have a little faith in me, fellas
Dolly, never go away
Promise, you'll never go away
Dolly'll never go away again";

/// What `dolly_css()` echoes on `admin_head`.
pub const DOLLY_CSS: &str = "\n\t<style type='text/css'>\n\t#dolly {\n\t\tfloat: right;\n\t\tpadding: 5px 10px;\n\t\tmargin: 0;\n\t\tfont-size: 12px;\n\t\tline-height: 1.6666;\n\t}\n\t.rtl #dolly {\n\t\tfloat: left;\n\t}\n\t.block-editor-page #dolly {\n\t\tdisplay: none;\n\t}\n\t@media screen and (max-width: 782px) {\n\t\t#dolly,\n\t\t.rtl #dolly {\n\t\t\tfloat: none;\n\t\t\tpadding-left: 0;\n\t\t\tpadding-right: 0;\n\t\t}\n\t}\n\t</style>\n\t";

/// The Hello Dolly plugin.
#[derive(Debug, Default, Clone, Copy)]
pub struct HelloDolly;

/// `Arc` for `AppBuilder::add_plugin`.
pub fn plugin() -> Arc<dyn Plugin> {
    Arc::new(HelloDolly)
}

/// Register the plugin with an app under construction.
pub fn register(b: &mut AppBuilder) {
    b.add_plugin(plugin());
}

/// The plugin header of hello.php.
pub fn header() -> PluginHeader {
    PluginHeader {
        name: "Hello Dolly".into(),
        plugin_uri: "http://wordpress.org/plugins/hello-dolly/".into(),
        version: "1.7.2".into(),
        description: "This is not just a plugin, it symbolizes the hope and enthusiasm of an entire generation summed up in two words sung most famously by Louis Armstrong: Hello, Dolly. When activated you will randomly see a lyric from <cite>Hello, Dolly</cite> in the upper right of your admin screen on every page.".into(),
        author: "Matt Mullenweg".into(),
        author_uri: "http://ma.tt/".into(),
        text_domain: "hello-dolly".into(),
        requires_wp: String::new(),
        requires_php: String::new(),
        network: false,
    }
}

impl Plugin for HelloDolly {
    fn file(&self) -> &str {
        FILE
    }
    fn header(&self) -> PluginHeader {
        header()
    }
    /// Including hello.php: `add_action( 'admin_notices', 'hello_dolly' )` and
    /// `add_action( 'admin_head', 'dolly_css' )`.
    fn load(&self, ctx: &Ctx) {
        rf_core::hooks::add_action(ctx, "admin_notices", "hello_dolly", 10, |ctx, _| {
            hello_dolly(ctx)
        });
        rf_core::hooks::add_action(ctx, "admin_head", "dolly_css", 10, |ctx, _| dolly_css(ctx));
    }
}

/// `hello_dolly_get_lyric( $index )` — the lyric line `index` (PHP picks it with
/// `mt_rand( 0, count( $lyrics ) - 1 )`), texturized.
pub fn lyric(ctx: &Ctx, index: usize) -> String {
    let lines: Vec<&str> = LYRICS.split('\n').collect();
    rf_formatting::wptexturize(ctx, lines[index % lines.len()])
}

/// Number of lyric lines.
pub fn lyric_count() -> usize {
    LYRICS.split('\n').count()
}

/// `hello_dolly_get_lyric()`: a random, texturized line.
pub fn hello_dolly_get_lyric(ctx: &Ctx) -> String {
    use rand::Rng;
    let i = rand::thread_rng().gen_range(0..lyric_count());
    lyric(ctx, i)
}

/// The `<p id="dolly">` markup for a chosen (already texturized) lyric.
pub fn dolly_markup(ctx: &Ctx, chosen: &str) -> String {
    let locale = rf_l10n::get_user_locale(ctx, 0);
    let lang = if locale.get(..3) != Some("en_") {
        " lang=\"en\""
    } else {
        ""
    };
    format!(
        "<p id=\"dolly\"><span class=\"screen-reader-text\">{} </span><span dir=\"ltr\"{lang}>{chosen}</span></p>",
        rf_l10n::__(
            ctx,
            "Quote from Hello Dolly song, by Jerry Herman:",
            "default"
        ),
    )
}

/// `hello_dolly()` — echoes the lyric paragraph (`admin_notices`).
pub fn hello_dolly(ctx: &Ctx) {
    let chosen = hello_dolly_get_lyric(ctx);
    ctx.echo(&dolly_markup(ctx, &chosen));
}

/// `dolly_css()` — echoes the stylesheet (`admin_head`).
pub fn dolly_css(ctx: &Ctx) {
    ctx.echo(DOLLY_CSS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_php_source() {
        let src = std::fs::read_to_string("/var/www/wprust/wordpress/wp-content/plugins/hello.php");
        let Ok(src) = src else { return };
        assert!(src.contains(&format!("echo \"{DOLLY_CSS}\";")));
        assert!(src.contains(&format!("$lyrics = \"{LYRICS}\";")));
        assert!(src.contains(&format!("Description: {}\n", header().description)));
        assert!(src.contains("Version: 1.7.2\n"));
        assert_eq!(lyric_count(), 27);
    }
}
