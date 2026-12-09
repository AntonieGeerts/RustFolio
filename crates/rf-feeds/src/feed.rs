//! wp-includes/feed.php — the feed template tags — plus `get_the_generator()` /
//! `the_generator()` (general-template.php) and the comment-template.php functions the
//! comment feeds use (`get_comment_text()`, `comment_text()`, `get_comment_time()`,
//! `get_comments_number()`, `get_comments_link()`), which no earlier crate ports for the
//! front end.
//!
//! Functions that echo in PHP echo into `ctx` here too; their `get_*` counterparts return
//! the string. "Current post" / "current comment" are rf-query's globals (`$post`,
//! `$comment`), as in WordPress.

use rf_core::hooks::{apply_filters, apply_filters_str, current_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};
use rf_formatting::escape::{esc_attr, esc_url, sanitize_url};
use rf_l10n::__;
use rf_models::{Comment, Post};
use rf_query::post_template::{get_the_id, resolve_post};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `get_bloginfo_rss( $show )`.
pub fn get_bloginfo_rss(ctx: &Ctx, show: &str) -> String {
    rf_core::bloginfo::get_bloginfo_rss(ctx, show)
}

/// `bloginfo_rss( $show )` (echoes).
pub fn bloginfo_rss(ctx: &Ctx, show: &str) {
    rf_core::bloginfo::bloginfo_rss(ctx, show);
}

/// `get_default_feed()`.
pub fn get_default_feed(ctx: &Ctx) -> String {
    rf_rewrite::wp::get_default_feed(ctx)
}

/// `feed_content_type( $type )`.
pub fn feed_content_type(ctx: &Ctx, type_: &str) -> String {
    rf_rewrite::wp::feed_content_type(ctx, type_)
}

/// `get_wp_title_rss( $deprecated = '&#8211;' )`.
pub fn get_wp_title_rss(ctx: &Ctx) -> String {
    let title = rf_query::general_template::wp_get_document_title(ctx);
    apply_filters_str(ctx, "get_wp_title_rss", title, &[json!("&#8211;")])
}

/// `wp_title_rss()` (echoes).
pub fn wp_title_rss(ctx: &Ctx) {
    let t = apply_filters_str(
        ctx,
        "wp_title_rss",
        get_wp_title_rss(ctx),
        &[json!("&#8211;")],
    );
    e(ctx, &t);
}

/// `get_the_title_rss( $post )` (`None` = the current post).
pub fn get_the_title_rss(ctx: &Ctx, post: Option<&Post>) -> String {
    let title = rf_query::post_template::get_the_title(ctx, post);
    apply_filters_str(ctx, "the_title_rss", title, &[])
}

/// `the_title_rss()` (echoes).
pub fn the_title_rss(ctx: &Ctx) {
    let t = get_the_title_rss(ctx, None);
    e(ctx, &t);
}

/// `get_the_content_feed( $feed_type )` (`""` = the default feed).
pub fn get_the_content_feed(ctx: &Ctx, feed_type: &str) -> String {
    let feed_type = if feed_type.is_empty() {
        get_default_feed(ctx)
    } else {
        feed_type.to_string()
    };
    let content = rf_query::post_template::get_the_content(ctx, None, false, None);
    let content = apply_filters_str(ctx, "the_content", content, &[]);
    let content = content.replace("]]>", "]]&gt;");
    apply_filters_str(ctx, "the_content_feed", content, &[json!(feed_type)])
}

/// `the_content_feed( $feed_type )` (echoes).
pub fn the_content_feed(ctx: &Ctx, feed_type: &str) {
    let c = get_the_content_feed(ctx, feed_type);
    e(ctx, &c);
}

/// What `the_excerpt_rss()` echoes.
pub fn get_the_excerpt_rss(ctx: &Ctx) -> String {
    let output = rf_query::post_template::get_the_excerpt(ctx, None);
    apply_filters_str(ctx, "the_excerpt_rss", output, &[])
}

/// `the_excerpt_rss()` (echoes).
pub fn the_excerpt_rss(ctx: &Ctx) {
    let x = get_the_excerpt_rss(ctx);
    e(ctx, &x);
}

/// `get_permalink()` of the current post (`''` without one).
fn current_permalink(ctx: &Ctx) -> String {
    match resolve_post(ctx, None) {
        Some(p) => rf_query::links::get_permalink(ctx, &p),
        None => String::new(),
    }
}

/// What `the_permalink_rss()` echoes.
pub fn get_the_permalink_rss(ctx: &Ctx) -> String {
    let link = apply_filters_str(ctx, "the_permalink_rss", current_permalink(ctx), &[]);
    esc_url(ctx, &link)
}

/// `the_permalink_rss()` (echoes).
pub fn the_permalink_rss(ctx: &Ctx) {
    let l = get_the_permalink_rss(ctx);
    e(ctx, &l);
}

/// `comments_link_feed()` (echoes).
pub fn comments_link_feed(ctx: &Ctx) {
    let link = apply_filters_str(ctx, "comments_link_feed", get_comments_link(ctx, None), &[]);
    let l = esc_url(ctx, &link);
    e(ctx, &l);
}

/// `get_comment( $comment )`: `None` = the global `$comment`.
fn comment_or_global(ctx: &Ctx, comment: Option<&Comment>) -> Option<Comment> {
    match comment {
        Some(c) => Some(c.clone()),
        None => rf_query::global_comment(ctx),
    }
}

/// `get_comment_guid( $comment_id )` (`None` = `false`).
pub fn get_comment_guid(ctx: &Ctx, comment: Option<&Comment>) -> Option<String> {
    let c = comment_or_global(ctx, comment)?;
    let post = rf_models::posts::get_post(ctx, c.comment_post_id)
        .ok()
        .flatten();
    let guid = rf_query::post_template::get_the_guid(ctx, post.as_ref());
    // get_the_guid( $id ) of a missing post: get_post() → null → guid '' and ID 0.
    let guid = if post.is_none() {
        apply_filters_str(ctx, "get_the_guid", String::new(), &[json!(0)])
    } else {
        guid
    };
    Some(format!("{guid}#comment-{}", c.comment_id))
}

/// `comment_guid( $comment_id )` (echoes).
pub fn comment_guid(ctx: &Ctx, comment: Option<&Comment>) {
    let g = get_comment_guid(ctx, comment).unwrap_or_default();
    let g = esc_url(ctx, &g);
    e(ctx, &g);
}

/// `get_comment_link( $comment )` (`None` = the global `$comment`).
pub fn get_comment_link(ctx: &Ctx, comment: Option<&Comment>) -> String {
    match comment_or_global(ctx, comment) {
        Some(c) => {
            rf_models::comments::template::get_comment_link(ctx, &c, &json!([])).unwrap_or_default()
        }
        None => String::new(),
    }
}

/// `comment_link( $comment )` (echoes).
pub fn comment_link(ctx: &Ctx, comment: Option<&Comment>) {
    let link = apply_filters_str(ctx, "comment_link", get_comment_link(ctx, comment), &[]);
    let l = esc_url(ctx, &link);
    e(ctx, &l);
}

/// `get_comment_author()` of the global comment.
fn current_comment_author(ctx: &Ctx) -> String {
    match rf_query::global_comment(ctx) {
        Some(c) => rf_models::comments::template::get_comment_author(ctx, &c),
        None => {
            // get_comment_author() without a comment: '' author → __( 'Anonymous' ).
            let a = __(ctx, "Anonymous", "default");
            apply_filters_str(ctx, "get_comment_author", a, &[json!("0"), Value::Null])
        }
    }
}

/// `get_comment_author_rss()`.
pub fn get_comment_author_rss(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "comment_author_rss", current_comment_author(ctx), &[])
}

/// `comment_author_rss()` (echoes).
pub fn comment_author_rss(ctx: &Ctx) {
    let a = get_comment_author_rss(ctx);
    e(ctx, &a);
}

/// `comment_text_rss()` (echoes).
pub fn comment_text_rss(ctx: &Ctx) {
    let t = get_comment_text(ctx, None, &json!([]));
    let t = apply_filters_str(ctx, "comment_text_rss", t, &[]);
    e(ctx, &t);
}

/// `get_the_category_rss( $type )` (`""` = the default feed).
pub fn get_the_category_rss(ctx: &Ctx, type_: &str) -> String {
    let type_ = if type_.is_empty() {
        get_default_feed(ctx)
    } else {
        type_.to_string()
    };
    let post_id = get_the_id(ctx).unwrap_or(0);
    let categories = if post_id == 0 {
        Vec::new()
    } else {
        rf_query::category_template::get_the_category(ctx, post_id)
    };
    let tags = if post_id == 0 {
        None
    } else {
        rf_query::category_template::get_the_tags(ctx, post_id)
    };
    let filter = if type_ == "atom" { "raw" } else { "rss" };
    let mut cat_names: Vec<String> = Vec::new();
    for c in &categories {
        cat_names.push(to_php_string(&rf_models::terms::sanitize_term_field(
            ctx,
            "name",
            json!(c.name),
            c.term_id,
            "category",
            filter,
        )));
    }
    for t in tags.iter().flatten() {
        cat_names.push(to_php_string(&rf_models::terms::sanitize_term_field(
            ctx,
            "name",
            json!(t.name),
            t.term_id,
            "post_tag",
            filter,
        )));
    }
    // array_unique(): keeps the first occurrence.
    let mut unique: Vec<String> = Vec::new();
    for n in cat_names {
        if !unique.contains(&n) {
            unique.push(n);
        }
    }
    let mut the_list = String::new();
    let charset = rf_core::options::get_option_str(ctx, "blog_charset");
    for cat_name in &unique {
        if type_ == "rdf" {
            the_list.push_str(&format!(
                "\t\t<dc:subject><![CDATA[{cat_name}]]></dc:subject>\n"
            ));
        } else if type_ == "atom" {
            the_list.push_str(&format!(
                "<category scheme=\"{}\" term=\"{}\" />",
                esc_attr(ctx, &get_bloginfo_rss(ctx, "url")),
                esc_attr(ctx, cat_name)
            ));
        } else {
            let decoded = if charset.eq_ignore_ascii_case("utf-8")
                || charset.eq_ignore_ascii_case("utf8")
                || charset.is_empty()
            {
                rf_formatting::entities::html_entity_decode_ex(
                    cat_name,
                    rf_formatting::phpfn::Quotes::Double,
                    rf_formatting::entities::EntDocType::Html401,
                )
            } else {
                cat_name.clone()
            };
            the_list.push_str(&format!("\t\t<category><![CDATA[{decoded}]]></category>\n"));
        }
    }
    apply_filters_str(ctx, "the_category_rss", the_list, &[json!(type_)])
}

/// `the_category_rss( $type )` (echoes).
pub fn the_category_rss(ctx: &Ctx, type_: &str) {
    let l = get_the_category_rss(ctx, type_);
    e(ctx, &l);
}

/// What `html_type_rss()` echoes: `xhtml` or `html`.
pub fn get_html_type_rss(ctx: &Ctx) -> &'static str {
    let t = rf_core::bloginfo::get_bloginfo(ctx, "html_type", "raw");
    if t.contains("xhtml") { "xhtml" } else { "html" }
}

/// `html_type_rss()` (echoes).
pub fn html_type_rss(ctx: &Ctx) {
    let t = get_html_type_rss(ctx);
    e(ctx, t);
}

/// The `enclosure` custom field values of the current post (`get_post_custom()`).
fn enclosures(ctx: &Ctx) -> Vec<String> {
    let custom = rf_query::post_template::get_post_custom(ctx, 0);
    match custom.get("enclosure") {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(v) if !v.is_null() => vec![to_php_string(v)],
        _ => Vec::new(),
    }
}

/// `rss_enclosure()` (echoes).
pub fn rss_enclosure(ctx: &Ctx) {
    if rf_query::post_template::post_password_required(ctx, None) {
        return;
    }
    for enc in enclosures(ctx) {
        let enclosure: Vec<&str> = enc.split('\n').collect();
        if enclosure.len() < 3 {
            continue;
        }
        // Only the first element, e.g. 'audio/mpeg' from 'audio/mpeg mpga mp2 mp3'.
        let t = php_trim(enclosure[2]);
        let type_ = t.split([' ', '\t']).next().unwrap_or("");
        let length = php_int(php_trim(enclosure[1])).unsigned_abs();
        let tag = format!(
            "<enclosure url=\"{}\" length=\"{}\" type=\"{}\" />\n",
            esc_url(ctx, php_trim(enclosure[0])),
            length,
            esc_attr(ctx, type_)
        );
        let out = apply_filters_str(ctx, "rss_enclosure", tag, &[]);
        e(ctx, &out);
    }
}

/// `atom_enclosure()` (echoes).
pub fn atom_enclosure(ctx: &Ctx) {
    if rf_query::post_template::post_password_required(ctx, None) {
        return;
    }
    for enc in enclosures(ctx) {
        let enclosure: Vec<&str> = enc.split('\n').collect();
        let mut url = "";
        let mut type_ = "";
        let mut length = String::from("0");
        let mimes = rf_models::posts::counts::get_allowed_mime_types(ctx, None);
        if let Some(u) = enclosure.first() {
            url = php_trim(u);
        }
        for i in 1..=2 {
            if let Some(part) = enclosure.get(i) {
                if rf_core::php::is_numeric(part) {
                    length = php_trim(part).to_string();
                } else if mimes.values().any(|m| m == part) {
                    type_ = php_trim(part);
                }
            }
        }
        // sprintf( '%d', esc_attr( $length ) ).
        let len_d = php_int(&esc_attr(ctx, &length));
        let tag = format!(
            "<link href=\"{}\" rel=\"enclosure\" length=\"{}\" type=\"{}\" />\n",
            esc_url(ctx, url),
            len_d,
            esc_attr(ctx, type_)
        );
        let out = apply_filters_str(ctx, "atom_enclosure", tag, &[]);
        e(ctx, &out);
    }
}

/// PHP 8's `(int)` of a string (what `absint()` / `sprintf( '%d' )` do): the leading
/// numeric prefix, read as a float when it has a fraction or an exponent (`"1.5e3"` →
/// 1500), saturated to the `int` range.
fn php_int(s: &str) -> i64 {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let b = t.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int_start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let mut digits = i > int_start;
    let mut float = false;
    if b.get(i) == Some(&b'.') {
        let mut j = i + 1;
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if j > i + 1 || digits {
            digits = true;
            float = true;
            i = j;
        }
    }
    if digits && matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exp_start = j;
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if j > exp_start {
            float = true;
            i = j;
        }
    }
    if !digits {
        return 0;
    }
    if float {
        rf_core::php::floatval(&t[..i]) as i64
    } else {
        rf_core::php::intval(&t[..i])
    }
}

/// PHP `trim()` (default character list " \t\n\r\0\x0B").
fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `prep_atom_text_construct( $data )` → `(type, data)`: `text` when the data has no markup,
/// `xhtml` (wrapped in an XHTML `<div>`) when it is well-formed XML, otherwise `html`
/// (in a CDATA section, or `htmlspecialchars()`ed when it contains `]]>`).
pub fn prep_atom_text_construct(data: &str) -> (String, String) {
    if !data.contains('<') && !data.contains('&') {
        return ("text".into(), data.to_string());
    }
    if xml_well_formed(&format!("<div>{data}</div>")) {
        if !data.contains('<') {
            return ("text".into(), data.to_string());
        }
        return (
            "xhtml".into(),
            format!("<div xmlns='http://www.w3.org/1999/xhtml'>{data}</div>"),
        );
    }
    if !data.contains("]]>") {
        ("html".into(), format!("<![CDATA[{data}]]>"))
    } else {
        (
            "html".into(),
            rf_formatting::phpfn::htmlspecialchars(
                data,
                rf_formatting::phpfn::Quotes::Both,
                rf_formatting::phpfn::DocType::Html401,
                true,
            ),
        )
    }
}

/// The XML 1.0 well-formedness check `prep_atom_text_construct()` gets from `xml_parse()`
/// (libxml2, no DTD, not namespace-aware): one root element, balanced tags, unique and
/// quoted attributes without `<` or bare `&`, only the predefined / valid numeric character
/// references, no `]]>` in text, well-formed comments / CDATA sections / processing
/// instructions (the target is a name without `:` and not `xml`), and only XML `Char`s.
pub fn xml_well_formed(doc: &str) -> bool {
    fn is_name_start(c: char) -> bool {
        c.is_alphabetic() || c == '_' || c == ':' || (c as u32) > 0x7f
    }
    fn is_name_char(c: char) -> bool {
        is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.'
    }
    /// XML 1.0 `Char` (a Rust `char` is never a surrogate).
    fn is_xml_char(c: char) -> bool {
        matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')
    }
    fn chars_ok(s: &str) -> bool {
        s.chars().all(is_xml_char)
    }
    const WS: [char; 4] = [' ', '\t', '\n', '\r'];
    fn check_refs(s: &str) -> bool {
        let mut rest = s;
        while let Some(i) = rest.find('&') {
            let after = &rest[i + 1..];
            let Some(end) = after.find(';') else {
                return false;
            };
            let name = &after[..end];
            let ok = match name {
                "amp" | "lt" | "gt" | "quot" | "apos" => true,
                n if n.starts_with("#x") => {
                    n.len() > 2
                        && u32::from_str_radix(&n[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .is_some_and(is_xml_char)
                }
                n if n.starts_with('#') => {
                    n.len() > 1
                        && n[1..].bytes().all(|b| b.is_ascii_digit())
                        && n[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32)
                            .is_some_and(is_xml_char)
                }
                _ => false,
            };
            if !ok {
                return false;
            }
            rest = &after[end + 1..];
        }
        true
    }
    let mut stack: Vec<String> = Vec::new();
    let mut rest = doc;
    let mut seen_root = false;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            // Text after the root element.
            return stack.is_empty() && rest.trim_matches(WS).is_empty() && seen_root;
        };
        let text = &rest[..lt];
        if stack.is_empty() && !text.trim_matches(WS).is_empty() {
            return false;
        }
        if !chars_ok(text) || !check_refs(text) || text.contains("]]>") {
            return false;
        }
        rest = &rest[lt..];
        if let Some(r) = rest.strip_prefix("<!--") {
            let Some(end) = r.find("--") else {
                return false;
            };
            if !r[end..].starts_with("-->") || !chars_ok(&r[..end]) {
                return false;
            }
            rest = &r[end + 3..];
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            if stack.is_empty() {
                return false;
            }
            let Some(end) = r.find("]]>") else {
                return false;
            };
            if !chars_ok(&r[..end]) {
                return false;
            }
            rest = &r[end + 3..];
        } else if let Some(r) = rest.strip_prefix("<?") {
            // xmlParsePI(): a target name (not `xml` in any case, no `:`), then `?>` or
            // white space and the data up to `?>`.
            if !r.chars().next().is_some_and(is_name_start) {
                return false;
            }
            let t_end = r
                .char_indices()
                .find(|(_, c)| !is_name_char(*c))
                .map(|(i, _)| i)
                .unwrap_or(r.len());
            let target = &r[..t_end];
            if target.eq_ignore_ascii_case("xml") || target.contains(':') {
                return false;
            }
            let after = &r[t_end..];
            if let Some(x) = after.strip_prefix("?>") {
                rest = x;
                continue;
            }
            if !after.starts_with(WS) {
                return false;
            }
            let Some(end) = after.find("?>") else {
                return false;
            };
            if !chars_ok(&after[..end]) {
                return false;
            }
            rest = &after[end + 2..];
        } else if let Some(r) = rest.strip_prefix("</") {
            let Some(end) = r.find('>') else { return false };
            let name = r[..end].trim_end_matches(WS);
            match stack.pop() {
                Some(open) if open == name => {}
                _ => return false,
            }
            rest = &r[end + 1..];
        } else {
            let r = &rest[1..];
            if !r.chars().next().is_some_and(is_name_start) {
                return false;
            }
            let name_end = r
                .char_indices()
                .find(|(_, c)| !is_name_char(*c))
                .map(|(i, _)| i)
                .unwrap_or(r.len());
            let name = &r[..name_end];
            let mut p = &r[name_end..];
            let mut attrs: Vec<&str> = Vec::new();
            let self_closing;
            loop {
                let trimmed = p.trim_start_matches(WS);
                let had_ws = trimmed.len() != p.len();
                p = trimmed;
                if let Some(x) = p.strip_prefix("/>") {
                    self_closing = true;
                    p = x;
                    break;
                }
                if let Some(x) = p.strip_prefix('>') {
                    self_closing = false;
                    p = x;
                    break;
                }
                if !had_ws || !p.chars().next().is_some_and(is_name_start) {
                    return false;
                }
                let an_end = p
                    .char_indices()
                    .find(|(_, c)| !is_name_char(*c))
                    .map(|(i, _)| i)
                    .unwrap_or(p.len());
                let an = &p[..an_end];
                if attrs.contains(&an) {
                    return false;
                }
                attrs.push(an);
                p = p[an_end..].trim_start_matches(WS);
                let Some(x) = p.strip_prefix('=') else {
                    return false;
                };
                p = x.trim_start_matches(WS);
                let q = match p.chars().next() {
                    Some(q @ ('"' | '\'')) => q,
                    _ => return false,
                };
                let Some(end) = p[1..].find(q) else {
                    return false;
                };
                let val = &p[1..1 + end];
                if val.contains('<') || !chars_ok(val) || !check_refs(val) {
                    return false;
                }
                p = &p[1 + end + 1..];
            }
            if stack.is_empty() {
                if seen_root {
                    return false;
                }
                seen_root = true;
            }
            if !self_closing {
                stack.push(name.to_string());
            }
            rest = p;
        }
    }
    stack.is_empty() && seen_root
}

/// `atom_site_icon()` (echoes).
pub fn atom_site_icon(ctx: &Ctx) {
    let url = rf_models::attachments::get_site_icon_url(ctx, 32, "");
    if !url.is_empty() {
        e(
            ctx,
            &format!(
                "<icon>{}</icon>\n",
                rf_formatting::texturize::convert_chars(&url)
            ),
        );
    }
}

/// `rss2_site_icon()` (echoes).
pub fn rss2_site_icon(ctx: &Ctx) {
    let mut rss_title = get_wp_title_rss(ctx);
    if rss_title.is_empty() {
        rss_title = get_bloginfo_rss(ctx, "name");
    }
    let url = rf_models::attachments::get_site_icon_url(ctx, 32, "");
    if !url.is_empty() {
        e(
            ctx,
            &format!(
                "\n<image>\n\t<url>{}</url>\n\t<title>{}</title>\n\t<link>{}</link>\n\t<width>32</width>\n\t<height>32</height>\n</image> \n",
                rf_formatting::texturize::convert_chars(&url),
                rss_title,
                get_bloginfo_rss(ctx, "url")
            ),
        );
    }
}

/// `get_self_link()`: the current URL on the home host.
pub fn get_self_link(ctx: &Ctx) -> String {
    let home = rf_core::links::home_url(ctx, "");
    let parsed = rf_formatting::url::wp_parse_url(&home);
    let mut domain = parsed
        .as_ref()
        .and_then(|p| p.host.clone())
        .unwrap_or_default();
    if let Some(port) = parsed.as_ref().and_then(|p| p.port) {
        domain.push_str(&format!(":{port}"));
    }
    rf_core::links::set_url_scheme(ctx, &format!("http://{domain}{}", ctx.request_uri()), None)
}

/// What `self_link()` echoes.
pub fn get_self_link_display(ctx: &Ctx) -> String {
    let l = apply_filters_str(ctx, "self_link", get_self_link(ctx), &[]);
    esc_url(ctx, &l)
}

/// `self_link()` (echoes).
pub fn self_link(ctx: &Ctx) {
    let l = get_self_link_display(ctx);
    e(ctx, &l);
}

/// `get_feed_build_date( $format )`: the latest modification time of the queried posts
/// (and comments, for comment feeds), else `get_lastpostmodified( 'GMT' )`. `None` =
/// `false`.
pub fn get_feed_build_date(ctx: &Ctx, format: &str) -> Option<String> {
    let q = rf_query::main_query(ctx);
    let utc = rf_l10n::datetime::TimeZone::utc();
    let mut datetime = None;
    if q.have_posts(ctx) {
        let mut times: Vec<String> = q
            .posts()
            .iter()
            .map(|p| p.post_modified_gmt.clone())
            .collect();
        if q.is_comment_feed() && q.data().comment_count > 0 {
            times.extend(q.data().comments.iter().map(|c| c.comment_date_gmt.clone()));
        }
        // max() over non-numeric strings compares them as strings.
        let max = times.into_iter().max().unwrap_or_default();
        datetime = rf_l10n::date::date_create_immutable_from_format(ctx, "Y-m-d H:i:s", &max, &utc);
    }
    if datetime.is_none() {
        let last = rf_models::posts::get_lastpostmodified(ctx, "GMT", "any")
            .ok()
            .flatten()
            .unwrap_or_default();
        datetime =
            rf_l10n::date::date_create_immutable_from_format(ctx, "Y-m-d H:i:s", &last, &utc);
    }
    let max_modified_time = match &datetime {
        Some(d) => json!(d.format(format)),
        None => Value::Bool(false),
    };
    let v = apply_filters(
        ctx,
        "get_feed_build_date",
        max_modified_time,
        &[json!(format)],
    );
    match v {
        Value::Bool(false) | Value::Null => None,
        v => Some(to_php_string(&v)),
    }
}

/// `get_the_generator( $type )`. An empty type is derived from the current action
/// (`rss2_head` → `rss2`, `rss_head` / `opml_head` → `comment`, `rdf_header` → `rdf`,
/// `atom_head` / `comments_atom_head` / `app_head` → `atom`). `None` = `null`.
pub fn get_the_generator(ctx: &Ctx, type_: &str) -> Option<String> {
    let mut type_ = type_.to_string();
    if type_.is_empty() {
        let current = current_filter(ctx)?;
        if current.is_empty() {
            return None;
        }
        type_ = match current.as_str() {
            "rss2_head" | "commentsrss2_head" => "rss2",
            "rss_head" | "opml_head" => "comment",
            "rdf_header" => "rdf",
            "atom_head" | "comments_atom_head" | "app_head" => "atom",
            _ => "",
        }
        .to_string();
    }
    let version = || rf_core::bloginfo::get_bloginfo(ctx, "version", "raw");
    let gen_ = match type_.as_str() {
        "html" => format!(
            "<meta name=\"generator\" content=\"WordPress {}\">",
            esc_attr(ctx, &version())
        ),
        "xhtml" => format!(
            "<meta name=\"generator\" content=\"WordPress {}\" />",
            esc_attr(ctx, &version())
        ),
        "atom" => format!(
            "<generator uri=\"https://wordpress.org/\" version=\"{}\">WordPress</generator>",
            esc_attr(ctx, &get_bloginfo_rss(ctx, "version"))
        ),
        "rss2" => format!(
            "<generator>{}</generator>",
            sanitize_url(
                ctx,
                &format!(
                    "https://wordpress.org/?v={}",
                    get_bloginfo_rss(ctx, "version")
                ),
                None
            )
        ),
        "rdf" => format!(
            "<admin:generatorAgent rdf:resource=\"{}\" />",
            sanitize_url(
                ctx,
                &format!(
                    "https://wordpress.org/?v={}",
                    get_bloginfo_rss(ctx, "version")
                ),
                None
            )
        ),
        "comment" => format!(
            "<!-- generator=\"WordPress/{}\" -->",
            esc_attr(ctx, &version())
        ),
        "export" => format!(
            "<!-- generator=\"WordPress/{}\" created=\"{}\" -->",
            esc_attr(ctx, &get_bloginfo_rss(ctx, "version")),
            chrono::DateTime::from_timestamp(ctx.time(), 0)
                .unwrap_or_default()
                .format("%Y-%m-%d %H:%M")
        ),
        // An unknown type: `$gen` is undefined (null) in PHP.
        _ => return filter_generator(ctx, &type_, Value::Null),
    };
    filter_generator(ctx, &type_, json!(gen_))
}

/// `apply_filters( "get_the_generator_{$type}", $gen, $type )` (`None` = `null`).
fn filter_generator(ctx: &Ctx, type_: &str, gen_: Value) -> Option<String> {
    let v = apply_filters(
        ctx,
        &format!("get_the_generator_{type_}"),
        gen_,
        &[json!(type_)],
    );
    if v.is_null() {
        None
    } else {
        Some(to_php_string(&v))
    }
}

/// `the_generator( $type )` (echoes the filtered generator and a newline).
pub fn the_generator(ctx: &Ctx, type_: &str) {
    let g = get_the_generator(ctx, type_)
        .map(Value::String)
        .unwrap_or(Value::Null);
    let g = apply_filters(ctx, "the_generator", g, &[json!(type_)]);
    e(ctx, &format!("{}\n", to_php_string(&g)));
}

// ---------------------------------------------------------------------------------------
// comment-template.php
// ---------------------------------------------------------------------------------------

/// `get_comment_text( $comment, $args )` (`None` = the global `$comment`). In comment
/// feeds a reply is prefixed with "In reply to `<parent>`.".
pub fn get_comment_text(ctx: &Ctx, comment: Option<&Comment>, args: &Value) -> String {
    let c = comment_or_global(ctx, comment);
    let mut text = c
        .as_ref()
        .map(|c| c.comment_content.clone())
        .unwrap_or_default();
    if let Some(c) = &c
        && rf_query::conditionals::is_comment_feed(ctx)
        && c.comment_parent != 0
        && let Some(parent) = rf_models::comments::get_comment(ctx, c.comment_parent)
            .ok()
            .flatten()
    {
        let parent_link = esc_url(ctx, &get_comment_link(ctx, Some(&parent)));
        let name = rf_models::comments::template::get_comment_author(ctx, &parent);
        let fmt = rf_formatting::entities::ent2ncr(ctx, &__(ctx, "In reply to %s.", "default"));
        text = format!(
            "{}\n\n{text}",
            rf_core::util::sprintf(&fmt, &[&format!("<a href=\"{parent_link}\">{name}</a>")])
        );
    }
    let cv = c
        .as_ref()
        .map(rf_models::comments::comment_to_value)
        .unwrap_or(Value::Null);
    apply_filters_str(ctx, "get_comment_text", text, &[cv, args.clone()])
}

/// What `comment_text( $comment, $args )` echoes.
pub fn get_comment_text_display(ctx: &Ctx, comment: Option<&Comment>, args: &Value) -> String {
    let c = comment_or_global(ctx, comment);
    let text = get_comment_text(ctx, c.as_ref(), args);
    let cv = c
        .as_ref()
        .map(rf_models::comments::comment_to_value)
        .unwrap_or(Value::Null);
    apply_filters_str(ctx, "comment_text", text, &[cv, args.clone()])
}

/// `comment_text( $comment, $args )` (echoes).
pub fn comment_text(ctx: &Ctx, comment: Option<&Comment>) {
    let t = get_comment_text_display(ctx, comment, &json!([]));
    e(ctx, &t);
}

/// `get_comment_time( $format, $gmt, $translate, $comment )`.
pub fn get_comment_time(
    ctx: &Ctx,
    format: &str,
    gmt: bool,
    translate: bool,
    comment: Option<&Comment>,
) -> String {
    let Some(c) = comment_or_global(ctx, comment) else {
        return String::new();
    };
    let date = if gmt {
        &c.comment_date_gmt
    } else {
        &c.comment_date
    };
    let f = if format.is_empty() {
        rf_core::options::get_option_str(ctx, "time_format")
    } else {
        format.to_string()
    };
    let t = rf_l10n::date::mysql2date(ctx, &f, date, translate)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    to_php_string(&apply_filters(
        ctx,
        "get_comment_time",
        t,
        &[
            json!(format),
            json!(gmt),
            json!(translate),
            rf_models::comments::comment_to_value(&c),
        ],
    ))
}

/// `get_comments_number( $post )` (`None` = the current post): the filtered
/// `comment_count` (a numeric string, like `$post->comment_count`).
pub fn get_comments_number(ctx: &Ctx, post: Option<&Post>) -> Value {
    let p = resolve_post(ctx, post);
    let n = p
        .as_ref()
        .map(|p| json!(p.comment_count.to_string()))
        .unwrap_or(json!(0));
    let id = p.as_ref().map(|p| p.id).unwrap_or(0);
    apply_filters(ctx, "get_comments_number", n, &[json!(id)])
}

/// `get_comments_link( $post )` (`None` = the current post, passed as `0` to the filter).
pub fn get_comments_link(ctx: &Ctx, post: Option<&Post>) -> String {
    let hash = if truthy(&get_comments_number(ctx, post)) {
        "#comments"
    } else {
        "#respond"
    };
    let p = resolve_post(ctx, post);
    let link = p
        .as_ref()
        .map(|p| rf_query::links::get_permalink(ctx, p))
        .unwrap_or_default();
    let arg = post.map(|p| p.to_value()).unwrap_or(json!(0));
    apply_filters_str(ctx, "get_comments_link", format!("{link}{hash}"), &[arg])
}

/// `comments_open()` for the current post.
pub fn comments_open(ctx: &Ctx) -> bool {
    match get_the_id(ctx) {
        Some(id) => rf_models::comments::comments_open(ctx, id).unwrap_or(false),
        None => rf_core::hooks::apply_filters_bool(ctx, "comments_open", false, &[json!(0)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_text_construct() {
        assert_eq!(
            prep_atom_text_construct("plain"),
            ("text".into(), "plain".into())
        );
        assert_eq!(
            prep_atom_text_construct("a &amp; b"),
            ("text".into(), "a &amp; b".into())
        );
        assert_eq!(
            prep_atom_text_construct("<b>x</b>"),
            (
                "xhtml".into(),
                "<div xmlns='http://www.w3.org/1999/xhtml'><b>x</b></div>".into()
            )
        );
        assert_eq!(
            prep_atom_text_construct("<b>x"),
            ("html".into(), "<![CDATA[<b>x]]>".into())
        );
        assert_eq!(
            prep_atom_text_construct("a &nbsp; b"),
            ("html".into(), "<![CDATA[a &nbsp; b]]>".into())
        );
        assert_eq!(
            prep_atom_text_construct("<br>]]>"),
            ("html".into(), "&lt;br&gt;]]&gt;".into())
        );
        assert_eq!(
            prep_atom_text_construct("<a href=\"x\">y</a>"),
            (
                "xhtml".into(),
                "<div xmlns='http://www.w3.org/1999/xhtml'><a href=\"x\">y</a></div>".into()
            )
        );
        assert_eq!(prep_atom_text_construct("<a href=x>y</a>").0, "html");
        assert_eq!(prep_atom_text_construct("<p>a</p><p>b</p>").0, "xhtml");
        assert_eq!(prep_atom_text_construct("<img src='a' />").0, "xhtml");
    }

    /// Expected values from PHP 8.3 (`(int) $s`).
    #[test]
    fn int_cast() {
        for (s, want) in [
            ("12345", 12345),
            (" 42abc", 42),
            ("1.5e3", 1500),
            ("1e3x", 1000),
            (".5", 0),
            ("-7.9", -7),
            ("abc", 0),
            ("", 0),
            ("1e", 1),
            ("99999999999999999999", i64::MAX),
            ("1e30", i64::MAX),
            ("\n\t12", 12),
            ("+3", 3),
            ("5.", 5),
        ] {
            assert_eq!(php_int(s), want, "{s:?}");
        }
    }

    /// Expected values from wp-php (`get_the_generator( $type )`, WordPress 7.1.5).
    #[test]
    fn generator_types() {
        let ctx = Ctx::new(
            rf_core::testing::offline_app(),
            rf_core::http::Request::get("/"),
        );
        let cases = [
            (
                "html",
                "<meta name=\"generator\" content=\"WordPress 7.1.5\">",
            ),
            (
                "xhtml",
                "<meta name=\"generator\" content=\"WordPress 7.1.5\" />",
            ),
            (
                "atom",
                "<generator uri=\"https://wordpress.org/\" version=\"7.1.5\">WordPress</generator>",
            ),
            (
                "rss2",
                "<generator>https://wordpress.org/?v=7.1.5</generator>",
            ),
            (
                "rdf",
                "<admin:generatorAgent rdf:resource=\"https://wordpress.org/?v=7.1.5\" />",
            ),
            ("comment", "<!-- generator=\"WordPress/7.1.5\" -->"),
        ];
        for (t, want) in cases {
            assert_eq!(get_the_generator(&ctx, t).as_deref(), Some(want), "{t}");
        }
        let export = get_the_generator(&ctx, "export").unwrap();
        let created = export
            .strip_prefix("<!-- generator=\"WordPress/7.1.5\" created=\"")
            .and_then(|r| r.strip_suffix("\" -->"));
        assert!(
            created.is_some_and(|c| c.len() == 16 && c.as_bytes()[10] == b' '),
            "{export}"
        );
        assert_eq!(get_the_generator(&ctx, "nope"), None);
        // No type and no current filter: null.
        assert_eq!(get_the_generator(&ctx, ""), None);
    }
}
