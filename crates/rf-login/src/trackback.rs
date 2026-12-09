//! `wp-trackback.php`: receives trackback pings and answers with the XML responses of
//! `trackback_response()`.

use crate::bridges::bridges;
use crate::util::{__, echo, post_str};
use rf_core::hooks::do_action;
use rf_core::options::get_option_str;
use rf_core::{Ctx, Response, RfError, RfResult, json};

/// `trackback_response( $error, $error_message )`: echoes the XML answer; an error answer
/// ends the request (`Err(Halt)`).
pub fn trackback_response(ctx: &Ctx, error: bool, error_message: &str) -> RfResult<()> {
    ctx.header("Content-Type", &format!("text/xml; charset={}", get_option_str(ctx, "blog_charset")));
    if error {
        echo(ctx, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        echo(ctx, "<response>\n");
        echo(ctx, "<error>1</error>\n");
        echo(ctx, &format!("<message>{}</message>\n", rf_formatting::escape::esc_xml(ctx, error_message)));
        echo(ctx, "</response>");
        return Err(halt());
    }
    echo(ctx, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    echo(ctx, "<response>\n");
    echo(ctx, "<error>0</error>\n");
    echo(ctx, "</response>");
    Ok(())
}

fn php_empty(s: &str) -> bool {
    s.is_empty() || s == "0"
}

fn halt() -> RfError {
    rf_auth::redirect::exit()
}

/// The main-query post ID `wp-trackback.php` uses when `is_single() || is_page()`:
/// the [`crate::bridges::LoginBridges::main_query_post_id`] slot, else an emulation of
/// `wp( array( 'tb' => '1' ) )` for plain query URLs: a published post or page addressed by
/// `?p=` / `?page_id=` (with `WP::send_headers()`' `X-Pingback` header), or the 404 handling
/// (`status_header( 404 )` + `nocache_headers()`) when it doesn't exist.
fn main_query_post_id(ctx: &Ctx) -> RfResult<Option<u64>> {
    if let Some(f) = bridges(ctx).main_query_post_id {
        return Ok(f(ctx));
    }
    for (var, want_page) in [("p", false), ("page_id", true)] {
        let Some(raw) = ctx.req.query(var) else { continue };
        let id = rf_core::php::intval(raw);
        if id <= 0 {
            continue;
        }
        if let Some(p) = rf_models::posts::get_post(ctx, id as u64)? {
            let ok = if want_page { p.post_type == "page" } else { p.post_type != "page" };
            if ok && p.post_status == "publish" {
                if rf_models::comments::pings_open(ctx, p.id)? {
                    ctx.header("X-Pingback", &rf_core::links::site_url(ctx, "xmlrpc.php"));
                }
                return Ok(Some(p.id));
            }
        }
        ctx.status(404);
        rf_auth::redirect::nocache_headers(ctx);
        return Ok(None);
    }
    Ok(None)
}

/// The `wp-trackback.php` handler.
pub fn wp_trackback_php(ctx: &Ctx) -> RfResult<Response> {
    let r = trackback_inner(ctx).map(|_| Response::new(200));
    crate::util::respond(ctx, r)
}

fn trackback_inner(ctx: &Ctx) -> RfResult<()> {
    // wp( array( 'tb' => '1' ) ): `is_trackback()` is true, which selects the XML `wp_die` handler.
    rf_auth::request::update_request_flags(ctx, |f| f.is_feed = true);
    let main_id = main_query_post_id(ctx)?;
    ctx.set_current_user_id(0);
    let mut post_id: Option<i64> = None;
    if !ctx.req.query("tb_id").is_some_and(|v| !v.is_empty() && v != "0") {
        let uri = ctx.request_uri();
        let last = uri.rsplit('/').next().unwrap_or("");
        post_id = Some(rf_core::php::intval(last));
    }
    let trackback_url = post_str(ctx, "url").map(|u| crate::util::sanitize_url(ctx, u)).unwrap_or_default();
    let mut charset =
        post_str(ctx, "charset").map(|c| rf_formatting::sanitize::sanitize_text_field(ctx, c)).unwrap_or_default();
    let title = post_str(ctx, "title").map(|t| rf_formatting::sanitize::sanitize_text_field(ctx, t)).unwrap_or_default();
    let excerpt =
        post_str(ctx, "excerpt").map(|t| rf_formatting::sanitize::sanitize_textarea_field(ctx, t)).unwrap_or_default();
    let blog_name =
        post_str(ctx, "blog_name").map(|t| rf_formatting::sanitize::sanitize_text_field(ctx, t)).unwrap_or_default();

    if !charset.is_empty() {
        charset = crate::util::php_trim(&charset).to_uppercase().replace([',', ' '], "");
        if !is_mb_encoding(&charset) {
            charset = String::new();
        }
    }
    if charset.is_empty() {
        charset = "ASCII, UTF-8, ISO-8859-1, JIS, EUC-JP, SJIS".into();
    }
    if charset.contains("UTF-7") {
        return Err(halt());
    }
    // mb_convert_encoding(): request data is decoded as UTF-8 already; the blog charset is
    // UTF-8, so the conversion is the identity for every UTF-8 compatible input.

    if let Some(id) = main_id {
        post_id = Some(id as i64);
    }
    let post_id = match post_id.filter(|id| *id != 0) {
        Some(id) => id,
        None => return trackback_response(ctx, true, &__(ctx, "I really need an ID for this to work.")),
    };
    let post_id_u = post_id.max(0) as u64;

    if php_empty(&title) && php_empty(&trackback_url) && php_empty(&blog_name) {
        let link = match rf_models::posts::get_post(ctx, post_id_u)? {
            Some(p) => rf_models::posts::insert::get_permalink(ctx, &p)?,
            None => String::new(),
        };
        rf_auth::redirect::wp_redirect(ctx, &link, 302)?;
        return Err(halt());
    }
    if !php_empty(&trackback_url) && !php_empty(&title) {
        do_action(
            ctx,
            "pre_trackback_post",
            &[json!(post_id), json!(trackback_url), json!(charset), json!(title), json!(excerpt), json!(blog_name)],
        );
        ctx.header("Content-Type", &format!("text/xml; charset={}", get_option_str(ctx, "blog_charset")));
        if !rf_models::comments::pings_open(ctx, post_id_u)? {
            return trackback_response(ctx, true, &__(ctx, "Sorry, trackbacks are closed for this item."));
        }
        let title = rf_formatting::text::wp_html_excerpt(&title, 250, Some("&#8230;"));
        let excerpt = rf_formatting::text::wp_html_excerpt(&excerpt, 252, Some("&#8230;"));
        let comment_content = format!("<strong>{title}</strong>\n\n{excerpt}");
        let db = ctx.db();
        let dupe = db.get_results(
            &format!("SELECT * FROM {} WHERE comment_post_ID = ? AND comment_author_url = ?", db.comments()),
            (post_id, trackback_url.clone()),
        )?;
        if !dupe.is_empty() {
            return trackback_response(ctx, true, &__(ctx, "There is already a ping from that URL for this post."));
        }
        let commentdata = json!({
            "comment_post_ID": post_id,
            "comment_author": blog_name,
            "comment_author_email": "",
            "comment_author_url": trackback_url,
            "comment_content": comment_content,
            "comment_type": "trackback",
        });
        let trackback_id = match rf_models::comments::wp_new_comment(ctx, &commentdata, false)? {
            Ok(id) => id,
            Err(e) => return trackback_response(ctx, true, e.get_error_message()),
        };
        do_action(ctx, "trackback_post", &[json!(trackback_id)]);
        trackback_response(ctx, false, "")?;
    }
    Ok(())
}

/// `in_array( $charset, mb_list_encodings(), true )` for the encodings mbstring lists
/// (upper-cased, as `wp-trackback.php` compares them).
fn is_mb_encoding(charset: &str) -> bool {
    const ENCODINGS: &[&str] = &[
        "BASE64", "UUENCODE", "HTML-ENTITIES", "QUOTED-PRINTABLE", "7BIT", "8BIT", "UCS-4", "UCS-4BE", "UCS-4LE",
        "UCS-2", "UCS-2BE", "UCS-2LE", "UTF-32", "UTF-32BE", "UTF-32LE", "UTF-16", "UTF-16BE", "UTF-16LE", "UTF-8",
        "UTF-7", "UTF7-IMAP", "ASCII", "EUC-JP", "SJIS", "EUCJP-WIN", "EUC-JP-2004", "SJIS-MAC", "SJIS-MOBILE#DOCOMO",
        "SJIS-MOBILE#KDDI", "SJIS-MOBILE#SOFTBANK", "UTF-8-MOBILE#DOCOMO", "UTF-8-MOBILE#KDDI-A",
        "UTF-8-MOBILE#KDDI-B", "UTF-8-MOBILE#SOFTBANK", "ISO-2022-JP-MOBILE#KDDI", "JIS", "ISO-2022-JP", "ISO-2022-JP-2004",
        "ISO-2022-JP-MS", "GB18030", "WINDOWS-1252", "WINDOWS-1254", "ISO-8859-1", "ISO-8859-2", "ISO-8859-3",
        "ISO-8859-4", "ISO-8859-5", "ISO-8859-6", "ISO-8859-7", "ISO-8859-8", "ISO-8859-9", "ISO-8859-10",
        "ISO-8859-13", "ISO-8859-14", "ISO-8859-15", "ISO-8859-16", "EUC-CN", "CP936", "HZ", "EUC-TW", "BIG-5",
        "CP950", "EUC-KR", "UHC", "ISO-2022-KR", "WINDOWS-1251", "CP866", "KOI8-R", "KOI8-U", "ARMSCII-8", "CP850",
        "ISO-2022-JP-2004", "ISO-2022-JP-MOBILE#KDDI", "CP50220", "CP50221", "CP50222", "CP51932", "CP932",
    ];
    ENCODINGS.contains(&charset)
}
