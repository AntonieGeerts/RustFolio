//! The outgoing side of pings (wp-includes/comment.php, functions.php,
//! class-wp-http-ixr-client.php): `pingback()`, `discover_pingback_server_uri()`,
//! `do_all_pings()` and its default callbacks, `do_trackbacks()`, `trackback()`,
//! `generic_ping()` / `weblog_ping()`, `do_enclose()` and the ping-related default filters.
//!
//! Every network failure is tolerated the way WordPress tolerates it (the request returns
//! a `WP_Error` and the ping is skipped), so all of this works offline.

use crate::bridges;
use crate::compat;
use crate::http::{self, HttpArgs};
use crate::ixr::{self, ClientResult, IxrError};
use crate::php;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, remove_filter};
use rf_core::{Ctx, RfResult, Value};
use serde_json::json;

/// `WP_HTTP_IXR_Client`.
#[derive(Debug, Clone)]
pub struct WpHttpIxrClient {
    pub scheme: String,
    pub server: String,
    pub port: Option<u16>,
    pub path: String,
    pub useragent: String,
    /// `timeout` in seconds (`None` = `false`, the HTTP API default).
    pub timeout: Option<f64>,
    /// Custom headers (`$client->headers`).
    pub headers: Vec<(String, String)>,
    /// `$client->error` after a failed query.
    pub error: Option<IxrError>,
    /// The response's first param after a successful query (`getResponse()`).
    pub response: Value,
}

impl WpHttpIxrClient {
    /// `new WP_HTTP_IXR_Client( $server, $path, $port, $timeout )`.
    pub fn new(
        server: &str,
        path: Option<&str>,
        port: Option<u16>,
        timeout: f64,
    ) -> WpHttpIxrClient {
        let (scheme, host, port, path) = match path {
            None => {
                let bits = rf_formatting::url::parse_url(server);
                let scheme = bits
                    .as_ref()
                    .and_then(|b| b.scheme.clone())
                    .unwrap_or_default();
                let host = bits
                    .as_ref()
                    .and_then(|b| b.host.clone())
                    .unwrap_or_default();
                let p = bits.as_ref().and_then(|b| b.port).or(port);
                let mut path = bits
                    .as_ref()
                    .and_then(|b| b.path.clone())
                    .unwrap_or_else(|| "/".into());
                if path.is_empty() {
                    path = "/".into();
                }
                if let Some(q) = bits
                    .as_ref()
                    .and_then(|b| b.query.clone())
                    .filter(|q| !q.is_empty())
                {
                    path = format!("{path}?{q}");
                }
                (scheme, host, p, path)
            }
            Some(p) => ("http".to_string(), server.to_string(), port, p.to_string()),
        };
        WpHttpIxrClient {
            scheme,
            server: host,
            port,
            path,
            useragent: "The Incutio XML-RPC PHP Library".into(),
            timeout: Some(timeout),
            headers: Vec::new(),
            error: None,
            response: Value::Null,
        }
    }

    /// `WP_HTTP_IXR_Client::query( $method, ...$args )`.
    pub fn query(&mut self, ctx: &Ctx, method: &str, args: &[Value]) -> bool {
        let xml = ixr::ixr_request_xml(method, args);
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        let url = format!("{}://{}{}{}", self.scheme, self.server, port, self.path);
        let mut headers = serde_json::Map::new();
        headers.insert("Content-Type".into(), json!("text/xml"));
        for (k, v) in &self.headers {
            headers.insert(k.clone(), json!(v));
        }
        let headers = apply_filters(
            ctx,
            "wp_http_ixr_client_headers",
            Value::Object(headers),
            &[],
        );
        let mut hargs = HttpArgs {
            user_agent: Some(self.useragent.clone()),
            headers: php::entries(&headers)
                .into_iter()
                .map(|(k, v)| (k, php::to_str(&v)))
                .collect(),
            body: Some(xml.into_bytes()),
            ..HttpArgs::default()
        };
        if let Some(t) = self.timeout {
            hargs.timeout = Some(t);
        }
        match http::wp_safe_remote_post(ctx, &url, hargs) {
            Err(e) => {
                self.error = Some(IxrError::new(
                    -32300,
                    &format!(
                        "transport error: {} {}",
                        e.get_error_code(),
                        e.get_error_message()
                    ),
                ));
                false
            }
            Ok(r) if r.code != 200 => {
                self.error = Some(IxrError::new(
                    -32301,
                    &format!(
                        "transport error - HTTP status code was not 200 ({})",
                        r.code
                    ),
                ));
                false
            }
            Ok(r) => match ixr::client_parse_response(Some(ctx), &r.body) {
                ClientResult::Err(e) => {
                    self.error = Some(e);
                    false
                }
                ClientResult::Ok(v) => {
                    self.response = v;
                    true
                }
            },
        }
    }
}

/// `discover_pingback_server_uri( $url )`.
pub fn discover_pingback_server_uri(ctx: &Ctx, url: &str) -> Option<String> {
    let parsed = rf_formatting::url::parse_url(url)?;
    parsed.host.as_ref()?;
    let uploads = rf_models::attachments::wp_get_upload_dir(ctx);
    if url.starts_with(&uploads.baseurl) {
        return None;
    }
    let args = || HttpArgs {
        timeout: Some(2.0),
        httpversion: Some("1.0".into()),
        ..HttpArgs::default()
    };
    let head = http::wp_safe_remote_head(ctx, url, args()).ok()?;
    let xp = head.header("X-Pingback");
    if !xp.is_empty() {
        return Some(xp);
    }
    static MEDIA: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?is)(image|audio|video|model)/").expect("regex")
    });
    if MEDIA.is_match(&head.header("Content-Type")) {
        return None;
    }
    let get = http::wp_safe_remote_get(ctx, url, args()).ok()?;
    let contents = get.body;
    let find = |needle: &[u8], from: usize| -> Option<usize> {
        if from > contents.len() {
            return None;
        }
        contents[from..]
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|p| p + from)
    };
    let dq = find(b"rel=\"pingback\"", 0).filter(|p| *p > 0);
    let sq = find(b"rel='pingback'", 0).filter(|p| *p > 0);
    if dq.is_some() || sq.is_some() {
        let (quote, offset) = if let Some(d) = dq {
            (b'"', d)
        } else {
            (b'\'', sq.unwrap_or(0))
        };
        let href_pos = find(b"href=", offset).map(|p| p as i64).unwrap_or(0);
        let start = (href_pos + 6) as usize;
        let end = if start <= contents.len() {
            contents[start..]
                .iter()
                .position(|c| *c == quote)
                .map(|p| (p + start) as i64)
        } else {
            None
        };
        let end = end.unwrap_or(0);
        let len = end - start as i64;
        if len > 0 {
            return Some(String::from_utf8_lossy(&contents[start..end as usize]).into_owned());
        }
    }
    None
}

/// `pingback( $content, $post )`: pings every linked URL that advertises a pingback
/// server. Returns `$ping_status` (URL → whether the ping was registered).
pub fn pingback(ctx: &Ctx, content: Option<&str>, post_id: u64) -> RfResult<Vec<(String, bool)>> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(Vec::new());
    };
    let mut pung = rf_models::posts::insert::get_pung(ctx, post.id)?.unwrap_or_default();
    let content = match content.filter(|c| !c.is_empty() && *c != "0") {
        Some(c) => c.to_string(),
        None => post.post_content.clone(),
    };
    let mut post_links: Vec<String> = Vec::new();
    for link in compat::wp_extract_urls(&content) {
        if !pung.contains(&link)
            && bridges::url_to_postid(ctx, &link) != post.id
            && !compat::is_local_attachment(ctx, &link)
            && let Some(test) = rf_formatting::url::parse_url(&link)
            && (test.query.is_some()
                || test
                    .path
                    .as_deref()
                    .is_some_and(|p| p != "/" && !p.is_empty()))
        {
            post_links.push(link);
        }
    }
    let mut seen = Vec::new();
    post_links.retain(|l| {
        if seen.contains(l) {
            false
        } else {
            seen.push(l.clone());
            true
        }
    });
    // `do_action_ref_array( 'pre_ping', array( &$post_links, &$pung, $post->ID ) )`: the
    // callbacks' changes come back through the `rf_pre_ping` filter as {links, pung}.
    do_action(
        ctx,
        "pre_ping",
        &[json!(post_links), json!(pung), json!(post.id)],
    );
    let changed = apply_filters(
        ctx,
        "rf_pre_ping",
        json!({"links": post_links, "pung": pung}),
        &[json!(post.id)],
    );
    let post_links: Vec<String> = php::values(&php::index(&changed, "links"))
        .iter()
        .map(php::to_str)
        .collect();
    pung = php::values(&php::index(&changed, "pung"))
        .iter()
        .map(php::to_str)
        .collect();
    let _ = pung;
    let mut status = Vec::new();
    for to in post_links {
        let Some(server) = discover_pingback_server_uri(ctx, &to) else {
            continue;
        };
        let from = bridges::get_permalink(ctx, &post);
        let mut client = WpHttpIxrClient::new(&server, None, None, 15.0);
        client.timeout = Some(3.0);
        let base = client.useragent.clone();
        client.useragent = apply_filters_str(
            ctx,
            "pingback_useragent",
            format!("{base} -- WordPress/{}", http::WP_VERSION),
            &[json!(base), json!(server), json!(to), json!(from)],
        );
        let ok = client.query(ctx, "pingback.ping", &[json!(from), json!(to)]);
        if ok || client.error.as_ref().is_some_and(|e| e.code == 48) {
            rf_models::posts::insert::add_ping(ctx, post.id, &[&to])?;
        }
        status.push((to, ok));
    }
    Ok(status)
}

/// The IDs of the posts carrying a `_pingme` / `_encloseme` / `_trackbackme` flag.
fn flagged_posts(ctx: &Ctx, meta_key: &str) -> RfResult<Vec<u64>> {
    let types = rf_models::post_types::get_post_types(ctx, &json!({}), "and");
    let posts = rf_models::posts::query::get_posts(
        ctx,
        &json!({"post_type": types, "suppress_filters": false, "nopaging": true, "meta_key": meta_key, "fields": "ids"}),
    )?;
    Ok(posts.into_iter().map(|p| p.id).collect())
}

/// `do_all_pings()`.
pub fn do_all_pings(ctx: &Ctx) {
    do_action(ctx, "do_all_pings", &[]);
}

/// `do_all_pingbacks()`.
pub fn do_all_pingbacks(ctx: &Ctx) -> RfResult<()> {
    for id in flagged_posts(ctx, "_pingme")? {
        rf_models::meta::delete_post_meta(ctx, id, "_pingme", &json!(""))?;
        pingback(ctx, None, id)?;
    }
    Ok(())
}

/// `do_all_enclosures()`.
pub fn do_all_enclosures(ctx: &Ctx) -> RfResult<()> {
    for id in flagged_posts(ctx, "_encloseme")? {
        rf_models::meta::delete_post_meta(ctx, id, "_encloseme", &json!(""))?;
        do_enclose(ctx, None, id)?;
    }
    Ok(())
}

/// `do_all_trackbacks()`.
pub fn do_all_trackbacks(ctx: &Ctx) -> RfResult<()> {
    for id in flagged_posts(ctx, "_trackbackme")? {
        rf_models::meta::delete_post_meta(ctx, id, "_trackbackme", &json!(""))?;
        do_trackbacks(ctx, id)?;
    }
    Ok(())
}

/// `do_trackbacks( $post )`.
pub fn do_trackbacks(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(false);
    };
    let to_ping = rf_models::posts::insert::get_to_ping(ctx, post.id)?.unwrap_or_default();
    let mut pinged = rf_models::posts::insert::get_pung(ctx, post.id)?.unwrap_or_default();
    if to_ping.is_empty() {
        ctx.db().update(
            &ctx.db().posts(),
            &[("to_ping", rf_core::db::DbValue::from(""))],
            &[("ID", rf_core::db::DbValue::from(post.id))],
        )?;
        return Ok(true);
    }
    let excerpt = if post.post_excerpt.is_empty() || post.post_excerpt == "0" {
        rf_core::hooks::apply_filters_str(ctx, "the_content", post.post_content.clone(), &[])
    } else {
        rf_core::hooks::apply_filters_str(ctx, "the_excerpt", post.post_excerpt.clone(), &[])
    };
    let excerpt = excerpt.replace("]]>", "]]&gt;");
    let excerpt = rf_formatting::text::wp_html_excerpt(&excerpt, 252, Some("&#8230;"));
    let title = rf_core::hooks::apply_filters_str(
        ctx,
        "the_title",
        post.post_title.clone(),
        &[json!(post.id)],
    );
    let title = rf_formatting::phpfn::strip_tags(&title);
    for tb in to_ping {
        let tb = php::php_trim(&tb).to_string();
        if !pinged.contains(&tb) {
            trackback(ctx, &tb, &title, &excerpt, post.id)?;
            pinged.push(tb);
        } else {
            let sql = format!(
                "UPDATE {} SET to_ping = TRIM(REPLACE(to_ping, ?, '')) WHERE ID = ?",
                ctx.db().posts()
            );
            ctx.db().query(&sql, (tb, post.id))?;
        }
    }
    Ok(true)
}

/// `trackback_url_list( $tb_list, $post_id )` (post.php): send a trackback to each URL of
/// the comma-separated list. The 252-byte excerpt cut is moved back to a UTF-8 character
/// boundary (PHP's `substr()` may split a multibyte character).
pub fn trackback_url_list(ctx: &Ctx, tb_list: &str, post_id: u64) -> RfResult<()> {
    if tb_list.is_empty() || tb_list == "0" {
        return Ok(());
    }
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(());
    };
    let source = if post.post_excerpt.is_empty() || post.post_excerpt == "0" {
        &post.post_content
    } else {
        &post.post_excerpt
    };
    let mut excerpt = crate::compat::strip_tags_allow(source, "");
    if excerpt.len() > 255 {
        let mut cut = 252;
        while !excerpt.is_char_boundary(cut) {
            cut -= 1;
        }
        excerpt.truncate(cut);
        excerpt.push_str("&hellip;");
    }
    for tb_url in tb_list.split(',') {
        let title = php::wp_unslash(&post.post_title);
        trackback(ctx, php::php_trim(tb_url), &title, &excerpt, post_id)?;
    }
    Ok(())
}

/// `trackback( $trackback_url, $title, $excerpt, $post_id )`. `None` = PHP `null`.
pub fn trackback(
    ctx: &Ctx,
    url: &str,
    title: &str,
    excerpt: &str,
    post_id: u64,
) -> RfResult<Option<u64>> {
    if url.is_empty() || url == "0" {
        return Ok(None);
    }
    let permalink = bridges::get_permalink_id(ctx, post_id).unwrap_or_default();
    let blogname = rf_core::options::get_option_str(ctx, "blogname");
    let body = rf_core::util::build_query(
        &json!({"title": title, "url": permalink, "blog_name": blogname, "excerpt": excerpt}),
    );
    let args = HttpArgs {
        timeout: Some(10.0),
        body: Some(body.into_bytes()),
        form_body: true,
        ..HttpArgs::default()
    };
    if http::wp_safe_remote_post(ctx, url, args).is_err() {
        return Ok(None);
    }
    let posts = ctx.db().posts();
    ctx.db().query(
        &format!("UPDATE {posts} SET pinged = CONCAT(pinged, '\\n', ?) WHERE ID = ?"),
        (url.to_string(), post_id),
    )?;
    Ok(Some(ctx.db().query(
        &format!("UPDATE {posts} SET to_ping = TRIM(REPLACE(to_ping, ?, '')) WHERE ID = ?"),
        (url.to_string(), post_id),
    )?))
}

/// `generic_ping( $post_id )`: pings every service of the `ping_sites` option.
pub fn generic_ping(ctx: &Ctx, post_id: u64) -> u64 {
    let services = php::to_str(&rf_core::options::get_option(ctx, "ping_sites"));
    for service in services.split('\n') {
        let service = php::php_trim(service);
        if !service.is_empty() {
            weblog_ping(ctx, service, "");
        }
    }
    post_id
}

/// `weblog_ping( $server, $path )`.
pub fn weblog_ping(ctx: &Ctx, server: &str, path: &str) {
    let path_opt = if php::php_trim(path).is_empty() || path == "/" {
        None
    } else {
        Some(path)
    };
    let mut client = WpHttpIxrClient::new(server, path_opt, None, 15.0);
    client.timeout = Some(3.0);
    client
        .useragent
        .push_str(&format!(" -- WordPress/{}", http::WP_VERSION));
    let home = rf_core::util::trailingslashit(&rf_core::links::home_url(ctx, ""));
    let blogname = rf_core::options::get_option(ctx, "blogname");
    let rss = compat::get_bloginfo(ctx, "rss2_url");
    if !client.query(
        ctx,
        "weblogUpdates.extendedPing",
        &[blogname.clone(), json!(home), json!(rss)],
    ) {
        client.query(ctx, "weblogUpdates.ping", &[blogname, json!(home)]);
    }
}

/// `do_enclose( $content, $post )`: adds/removes the `enclosure` meta of audio/video links.
pub fn do_enclose(ctx: &Ctx, content: Option<&str>, post_id: u64) -> RfResult<bool> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(false);
    };
    let content = content
        .map(str::to_string)
        .unwrap_or_else(|| post.post_content.clone());
    let pung = rf_models::posts::insert::get_enclosed(ctx, post.id)?;
    let links = compat::wp_extract_urls(&content);
    let pm = ctx.db().postmeta();
    for link in &pung {
        if !links.contains(link) {
            let sql = format!(
                "SELECT meta_id FROM {pm} WHERE post_id = ? AND meta_key = 'enclosure' AND meta_value LIKE ?"
            );
            for mid in ctx
                .db()
                .get_col(&sql, (post.id, format!("{}%", esc_like(link))))?
            {
                rf_models::meta::delete_metadata_by_mid(
                    ctx,
                    "post",
                    php::int_cast_str(&mid).max(0) as u64,
                )?;
            }
        }
    }
    let mut post_links = Vec::new();
    for link in links {
        if pung.contains(&link) {
            continue;
        }
        let Some(test) = rf_formatting::url::parse_url(&link) else {
            continue;
        };
        if test.query.is_some()
            || test
                .path
                .as_deref()
                .is_some_and(|p| p != "/" && !p.is_empty())
        {
            post_links.push(link);
        }
    }
    let filtered = apply_filters(ctx, "enclosure_links", json!(post_links), &[json!(post.id)]);
    for url in php::values(&filtered).iter().map(php::to_str) {
        let url = url.split('#').next().unwrap_or("").to_string();
        if url.is_empty() {
            continue;
        }
        let sql = format!(
            "SELECT post_id FROM {pm} WHERE post_id = ? AND meta_key = 'enclosure' AND meta_value LIKE ?"
        );
        if ctx
            .db()
            .get_var(&sql, (post.id, format!("{}%", esc_like(&url))))?
            .is_some_and(|v| !v.is_empty() && v != "0")
        {
            continue;
        }
        let Some(headers) = http::wp_get_http_headers(ctx, &url) else {
            continue;
        };
        let header = |n: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.clone())
        };
        let len = php::int_cast_str(&header("Content-Length").unwrap_or_default());
        let mut ty = header("Content-Type").unwrap_or_default();
        // PHP writes `$mime` (the loop variable) rather than `$type`; mirror it.
        let mut mime = String::new();
        if let Some(path) = rf_formatting::url::parse_url(&url)
            .and_then(|p| p.path)
            .filter(|p| !p.is_empty())
        {
            let ext = std::path::Path::new(&path)
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !ext.is_empty() {
                for (exts, m) in rf_models::posts::counts::wp_get_mime_types(ctx) {
                    mime = m.clone();
                    let re = regex::RegexBuilder::new(&format!("^({exts})$"))
                        .case_insensitive(true)
                        .build();
                    if re.is_ok_and(|r| r.is_match(&ext)) {
                        ty = m;
                        break;
                    }
                }
            }
        }
        let major = ty.find('/').map(|p| &ty[..p]).unwrap_or("");
        if major == "video" || major == "audio" {
            rf_models::meta::add_post_meta(
                ctx,
                post.id,
                "enclosure",
                json!(format!("{url}\n{len}\n{mime}\n")),
                false,
            )?;
        }
    }
    Ok(true)
}

/// `$wpdb->esc_like()`.
fn esc_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('_', "\\_")
        .replace('%', "\\%")
}

/// `privacy_ping_filter( $sites )` (`option_ping_sites`).
pub fn privacy_ping_filter(ctx: &Ctx, sites: Value) -> Value {
    if php::to_str(&rf_core::options::get_option(ctx, "blog_public")) != "0" {
        sites
    } else {
        json!("")
    }
}

/// `pingback_ping_source_uri( $source_uri )`.
pub fn pingback_ping_source_uri(ctx: &Ctx, source_uri: &str) -> String {
    http::wp_http_validate_url(ctx, source_uri).unwrap_or_default()
}

/// `xmlrpc_pingback_error( $ixr_error )`: hides every error but "already registered" (48).
pub fn xmlrpc_pingback_error(v: Value) -> Value {
    if php::class_of(&v) == Some("IXR_Error") && v.get("code") == Some(&json!(48)) {
        return v;
    }
    IxrError::new(0, "").to_value()
}

/// `wp_should_disable_pings_for_environment()`.
pub fn wp_should_disable_pings_for_environment(ctx: &Ctx) -> bool {
    let env = rf_auth::request::wp_get_environment_type(ctx);
    rf_core::hooks::apply_filters_bool(
        ctx,
        "wp_should_disable_pings_for_environment",
        env != "production",
        &[json!(env)],
    )
}

/// `wp_maybe_disable_outgoing_pings_for_environment()` (`do_all_pings` @1).
pub fn wp_maybe_disable_outgoing_pings_for_environment(ctx: &Ctx) {
    if wp_should_disable_pings_for_environment(ctx) {
        remove_filter(ctx, "do_all_pings", "do_all_pingbacks", None);
        remove_filter(ctx, "do_all_pings", "do_all_trackbacks", None);
        remove_filter(ctx, "do_all_pings", "generic_ping", None);
    }
}

/// `wp_maybe_disable_xmlrpc_pingback_for_environment( $methods )` (`xmlrpc_methods`).
pub fn wp_maybe_disable_xmlrpc_pingback_for_environment(ctx: &Ctx, mut methods: Value) -> Value {
    if wp_should_disable_pings_for_environment(ctx) {
        php::unset(&mut methods, "pingback.ping");
    }
    methods
}
