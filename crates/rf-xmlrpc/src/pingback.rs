//! Incoming pingbacks: `wp_xmlrpc_server::pingback_ping()` and
//! `pingback_extensions_getPingbacks()`.

use crate::bridges;
use crate::compat::{self, sprintf, t};
use crate::http::{self, HttpArgs};
use crate::php;
use crate::server::{MethodResult, WpXmlrpcServer, arg, s};
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::{Ctx, Value};
use serde_json::json;

/// How long `pingback_ping()` sleeps before fetching the source (`sleep( 1 )` in PHP, to
/// slow down DDoS reflection). Tests may shorten it through the `RF_XMLRPC_PINGBACK_SLEEP_MS`
/// environment variable.
fn pingback_sleep() {
    let ms = std::env::var("RF_XMLRPC_PINGBACK_SLEEP_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1000);
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

fn bre(p: &str) -> regex::bytes::Regex {
    regex::bytes::Regex::new(p).expect("valid regex")
}

impl WpXmlrpcServer {
    /// `wp_xmlrpc_server::pingback_ping( $args )`.
    pub fn pingback_ping(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        if self.pingback_processed {
            return Ok(self.pingback_error(
                ctx,
                49,
                &t(ctx, "Only one pingback can be processed per request."),
            ));
        }
        self.pingback_processed = true;
        self.xmlrpc_call(ctx, "pingback.ping", &args);
        let from = s(&arg(&args, 0)).replace("&amp;", "&");
        let to = s(&arg(&args, 1))
            .replace("&amp;", "&")
            .replace('&', "&amp;");
        let from = apply_filters_str(ctx, "pingback_ping_source_uri", from, &[json!(to)]);
        if from.is_empty() || from == "0" {
            return Ok(self.pingback_error(ctx, 0, &t(ctx, "A valid URL was not provided.")));
        }
        let home = rf_core::options::get_option_str(ctx, "home");
        let mut needle = home;
        for p in ["http://www.", "http://", "https://www.", "https://"] {
            needle = needle.replace(p, "");
        }
        let pos = if needle.is_empty() {
            None
        } else {
            to.find(&needle)
        };
        if !matches!(pos, Some(p) if p > 0) {
            return Ok(self.pingback_error(ctx, 0, &t(ctx, "Is there no link to us?")));
        }
        let not_target = || {
            t(
                ctx,
                "The specified target URL cannot be used as a target. It either does not exist, or it is not a pingback-enabled resource.",
            )
        };
        let urltest = rf_formatting::url::parse_url(&to);
        let mut post_id: i64 = bridges::url_to_postid(ctx, &to) as i64;
        if post_id == 0 {
            static P_PATH: Lazy<regex::Regex> =
                Lazy::new(|| regex::Regex::new(r"p/[0-9]{1,}").expect("regex"));
            static P_QUERY: Lazy<regex::Regex> =
                Lazy::new(|| regex::Regex::new(r"p=[0-9]{1,}").expect("regex"));
            static POST_N: Lazy<regex::Regex> =
                Lazy::new(|| regex::Regex::new(r"post-[0-9]+").expect("regex"));
            let path = urltest.as_ref().and_then(|u| u.path.clone());
            let query = urltest.as_ref().and_then(|u| u.query.clone());
            let fragment = urltest.as_ref().and_then(|u| u.fragment.clone());
            if let Some(m) = path.as_deref().and_then(|p| P_PATH.find(p)) {
                post_id = php::int_cast_str(m.as_str().split('/').nth(1).unwrap_or(""));
            } else if let Some(m) = query.as_deref().and_then(|q| P_QUERY.find(q)) {
                post_id = php::int_cast_str(m.as_str().split('=').nth(1).unwrap_or(""));
            } else if let Some(frag) = fragment {
                if php::int_cast_str(&frag) != 0 {
                    post_id = php::int_cast_str(&frag);
                } else if POST_N.is_match(&frag) {
                    let digits: String = frag.chars().filter(|c| c.is_ascii_digit()).collect();
                    post_id = php::int_cast_str(&digits);
                } else {
                    let title: String = frag
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '.' })
                        .collect();
                    let sql = format!(
                        "SELECT ID FROM {} WHERE post_title RLIKE ?",
                        ctx.db().posts()
                    );
                    match ctx.db().get_var(&sql, (title,))? {
                        Some(id) if php::int_cast_str(&id) != 0 => post_id = php::int_cast_str(&id),
                        _ => return Ok(self.pingback_error(ctx, 0, "")),
                    }
                }
            } else {
                return Ok(self.pingback_error(ctx, 33, &not_target()));
            }
        }
        let post = if post_id > 0 {
            rf_models::posts::get_post(ctx, post_id as u64)?
        } else {
            None
        };
        let Some(post) = post else {
            return Ok(self.pingback_error(ctx, 33, &not_target()));
        };
        if bridges::url_to_postid(ctx, &from) as i64 == post_id {
            return Ok(self.pingback_error(
                ctx,
                0,
                &t(
                    ctx,
                    "The source URL and the target URL cannot both point to the same resource.",
                ),
            ));
        }
        if !rf_models::comments::pings_open(ctx, post.id)? {
            return Ok(self.pingback_error(ctx, 33, &not_target()));
        }
        let sql = format!(
            "SELECT * FROM {} WHERE comment_post_ID = ? AND comment_author_url = ?",
            ctx.db().comments()
        );
        if !ctx
            .db()
            .get_results(&sql, (post.id, from.clone()))?
            .is_empty()
        {
            return Ok(self.pingback_error(
                ctx,
                48,
                &t(ctx, "The pingback has already been registered."),
            ));
        }
        pingback_sleep();
        let remote_ip: String = ctx
            .req
            .remote_addr
            .chars()
            .filter(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | ',' | ' '))
            .collect();
        let ua = apply_filters_str(
            ctx,
            "http_headers_useragent",
            format!(
                "WordPress/{}; {}",
                http::WP_VERSION,
                compat::get_bloginfo(ctx, "url")
            ),
            &[json!(from)],
        );
        let hargs = HttpArgs {
            timeout: Some(10.0),
            redirection: Some(0),
            limit_response_size: Some(153_600),
            user_agent: Some(format!("{ua}; verifying pingback from {remote_ip}")),
            headers: vec![("X-Pingback-Forwarded-For".into(), remote_ip.clone())],
            ..HttpArgs::default()
        };
        let remote_source = match http::wp_safe_remote_get(ctx, &from, hargs) {
            Ok(r) => r.body,
            Err(_) => Vec::new(),
        };
        let original = php::bytes_value(remote_source.clone());
        if remote_source.is_empty() || remote_source == b"0" {
            return Ok(self.pingback_error(ctx, 16, &t(ctx, "The source URL does not exist.")));
        }
        let filtered = apply_filters(
            ctx,
            "pre_remote_source",
            php::bytes_value(remote_source),
            &[json!(to)],
        );
        let mut src: Vec<u8> =
            php::php_bytes(&filtered).unwrap_or_else(|| s(&filtered).into_bytes());
        src = replace_bytes(&src, b"<!DOC", b"<DOC");
        static WS: Lazy<regex::bytes::Regex> = Lazy::new(|| bre(r"(?-u)[\r\n\t ]+"));
        src = WS.replace_all(&src, &b" "[..]).into_owned();
        static BLOCKS: Lazy<regex::bytes::Regex> = Lazy::new(|| {
            bre(
                r"(?-u)</*(h1|h2|h3|h4|h5|h6|p|th|td|li|dt|dd|pre|caption|input|textarea|button|body)[^>]*>",
            )
        });
        src = BLOCKS.replace_all(&src, &b"\n\n"[..]).into_owned();
        static TITLE: Lazy<regex::bytes::Regex> =
            Lazy::new(|| bre(r"(?is-u)<title>([^<]*?)</title>"));
        let title = TITLE
            .captures(&src)
            .and_then(|c| c.get(1))
            .map(|m| m.as_bytes().to_vec())
            .unwrap_or_default();
        if title.is_empty() || title == b"0" {
            return Ok(self.pingback_error(
                ctx,
                32,
                &t(ctx, "A title on that page cannot be found."),
            ));
        }
        let title = String::from_utf8_lossy(&title).into_owned();
        // Remove all script and style tags including their content.
        src = remove_script_style(&src);
        let src = String::from_utf8_lossy(&src).into_owned();
        let src = compat::strip_tags_allow(&src, "<a>");
        let mut context: Option<(String, String)> = None;
        let mut excerpt = String::new();
        let target_re = regex::escape(&to);
        let link_re = regex::Regex::new(&format!(r"<a[^>]+?{target_re}[^>]*>([^>]+?)</a>")).ok();
        for para in src.split("\n\n") {
            if !para.contains(&to) {
                continue;
            }
            let Some(c) = link_re.as_ref().and_then(|r| r.captures(para)) else {
                continue;
            };
            let whole = c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default();
            let mut text = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
            static WPCTX: Lazy<regex::Regex> =
                Lazy::new(|| regex::Regex::new(r"</?wpcontext>").expect("regex"));
            let mut ex = WPCTX.replace_all(para, "").into_owned();
            if text.len() > 100 {
                let cut = String::from_utf8_lossy(&text.as_bytes()[..100]).into_owned();
                text = format!("{cut}&#8230;");
            }
            let marker = format!("<wpcontext>{text}</wpcontext>");
            ex = ex.replace(&whole, &marker);
            ex = compat::strip_tags_allow(&ex, "<wpcontext>");
            ex = php::php_trim(&ex).to_string();
            let pm = regex::bytes::Regex::new(&format!(
                r"(?s-u)^.*?\s(.{{0,100}}{}.{{0,100}})\s.*$",
                regex::escape(&marker)
            ))
            .ok();
            if let Some(re) = pm {
                let b = ex.as_bytes().to_vec();
                ex = String::from_utf8_lossy(&re.replace(&b, &b"$1"[..])).into_owned();
            }
            excerpt = compat::strip_tags_allow(&ex, "");
            context = Some((whole, text));
            break;
        }
        if context.is_none() {
            return Ok(self.pingback_error(
                ctx,
                17,
                &t(ctx, "The source URL does not contain a link to the target URL, and so cannot be used as a source."),
            ));
        }
        let from = from.replace('&', "&amp;");
        let content = format!(
            "[&#8230;] {} [&#8230;]",
            rf_formatting::escape::esc_html(ctx, &excerpt)
        );
        let commentdata = json!({
            "comment_post_ID": post_id,
            "comment_author": title,
            "comment_author_url": from,
            "comment_author_email": "",
            "comment_content": content,
            "comment_type": "pingback",
            "remote_source": String::from_utf8_lossy(&src.into_bytes()).into_owned(),
            "remote_source_original": original,
        });
        let comment_id = match rf_models::comments::wp_new_comment(ctx, &commentdata, false)? {
            Err(e) => return Ok(self.pingback_error(ctx, 0, e.get_error_message())),
            Ok(id) => id,
        };
        do_action(ctx, "pingback_post", &[json!(comment_id)]);
        Ok(json!(sprintf(
            &t(
                ctx,
                "Pingback from %1$s to %2$s registered. Keep the web talking! :-)"
            ),
            &[&from, &to]
        )))
    }

    /// `wp_xmlrpc_server::pingback_extensions_getPingbacks( $url )`.
    pub fn pingback_extensions_get_pingbacks(&mut self, ctx: &Ctx, url: Value) -> MethodResult {
        do_action(
            ctx,
            "xmlrpc_call",
            &[
                json!("pingback.extensions.getPingbacks"),
                url.clone(),
                Self::server_value(),
            ],
        );
        // `escape()` returns null for arrays.
        let url = if php::is_array(&url) {
            String::new()
        } else {
            s(&url)
        };
        let post_id = bridges::url_to_postid(ctx, &url);
        if post_id == 0 {
            return Ok(self.pingback_error(
                ctx,
                33,
                &t(ctx, "The specified target URL cannot be used as a target. It either does not exist, or it is not a pingback-enabled resource."),
            ));
        }
        if rf_models::posts::get_post(ctx, post_id)?.is_none() {
            return Ok(self.pingback_error(
                ctx,
                32,
                &t(ctx, "The specified target URL does not exist."),
            ));
        }
        let sql = format!(
            "SELECT comment_author_url, comment_content, comment_author_IP, comment_type FROM {} WHERE comment_post_ID = ?",
            ctx.db().comments()
        );
        let mut out = Vec::new();
        for r in ctx.db().get_results(&sql, (post_id,))? {
            if r.s("comment_type") == "pingback" {
                out.push(json!(r.s("comment_author_url")));
            }
        }
        Ok(Value::Array(out))
    }
}

fn replace_bytes(h: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(h.len());
    let mut i = 0;
    while i < h.len() {
        if h[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(h[i]);
            i += 1;
        }
    }
    out
}

/// `preg_replace( '@<(script|style)[^>]*?>.*?</\\1>@si', '', $s )` (back-reference emulated).
fn remove_script_style(src: &[u8]) -> Vec<u8> {
    static OPEN: Lazy<regex::bytes::Regex> = Lazy::new(|| bre(r"(?is-u)<(script|style)[^>]*?>"));
    let mut out = Vec::with_capacity(src.len());
    let mut pos = 0;
    while pos < src.len() {
        let Some(c) = OPEN.captures_at(src, pos) else {
            break;
        };
        let m = c.get(0).expect("match");
        let name = c.get(1).expect("group").as_bytes().to_ascii_lowercase();
        let close = [b"</".as_slice(), &name, b">"].concat();
        let rest = &src[m.end()..];
        let lower: Vec<u8> = rest.to_ascii_lowercase();
        match lower
            .windows(close.len())
            .position(|w| w == close.as_slice())
        {
            Some(p) => {
                out.extend_from_slice(&src[pos..m.start()]);
                pos = m.end() + p + close.len();
            }
            None => {
                // No closing tag: PCRE retries from the next position.
                out.extend_from_slice(&src[pos..m.start() + 1]);
                pos = m.start() + 1;
            }
        }
    }
    out.extend_from_slice(&src[pos.min(src.len())..]);
    out
}
