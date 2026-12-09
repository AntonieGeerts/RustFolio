//! The parts of WordPress' formatting API that install/upgrade need. rf-schema is a
//! wave-1 crate and may only depend on rf-core, so these are self-contained ports of
//! `strip_tags()`, `wp_strip_all_tags()`, `remove_accents()`, `utf8_uri_encode()`,
//! `sanitize_user()`, `sanitize_title()`, `sanitize_title_with_dashes()`, `esc_url()` /
//! `sanitize_url()` (with `wp_kses_bad_protocol()` and `wp_kses_normalize_entities()`),
//! `sanitize_email()`, `is_email()` and `sanitize_option()`.

use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{absint, to_php_string, value_intval};
use rf_core::{Ctx, Value, json};
use unicode_normalization::UnicodeNormalization;

/// PHP `trim()` with the default character list (` \t\n\r\0\x0B`).
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(PHP_TRIM_CHARS)
}

const PHP_TRIM_CHARS: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// PHP `ltrim()` with the default character list.
pub fn php_ltrim(s: &str) -> &str {
    s.trim_start_matches(PHP_TRIM_CHARS)
}

/// PHP `strip_tags()` (no allowed tags): removes tags (quote-aware), comments and `<!…>`
/// declarations; a `<` followed by whitespace or at the end is kept.
pub fn strip_tags(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    // 0 = text, 1 = in tag, 4 = in <!-- comment -->
    let mut state = 0u8;
    let mut depth = 0i32;
    let mut in_q: u8 = 0;
    while i < b.len() {
        let c = b[i];
        match state {
            0 => {
                if c == b'<' {
                    let next = b.get(i + 1).copied();
                    if next.is_none_or(|n| n.is_ascii_whitespace()) {
                        out.push(c);
                    } else if b[i..].starts_with(b"<!--") {
                        state = 4;
                        i += 4;
                        continue;
                    } else {
                        state = 1;
                        in_q = 0;
                        depth = 0;
                    }
                } else if c == b'>' && depth > 0 {
                    depth -= 1;
                } else {
                    out.push(c);
                }
            }
            1 => {
                if in_q != 0 {
                    if c == in_q {
                        in_q = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    in_q = c;
                } else if c == b'<' {
                    depth += 1;
                } else if c == b'>' {
                    if depth > 0 {
                        depth -= 1;
                    } else {
                        state = 0;
                    }
                }
            }
            _ => {
                if b[i..].starts_with(b"-->") {
                    state = 0;
                    i += 3;
                    continue;
                }
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `preg_replace( '@<(script|style)[^>]*?>.*?</\\1>@si', '', $text )`.
fn strip_script_style(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &lower[i..];
        let tag = if rest.starts_with("<script") {
            Some("script")
        } else if rest.starts_with("<style") {
            Some("style")
        } else {
            None
        };
        if let Some(tag) = tag
            && let Some(gt) = rest.find('>')
        {
            let close = format!("</{tag}>");
            if let Some(end) = rest[gt..].find(&close) {
                i += gt + end + close.len();
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `wp_strip_all_tags( $text )` (without `$remove_breaks`).
pub fn wp_strip_all_tags(s: &str) -> String {
    php_trim(&strip_tags(&strip_script_style(s))).to_string()
}

/// `$allowedentitynames` (wp-includes/kses.php).
const ALLOWED_ENTITY_NAMES: &str = "nbsp,iexcl,cent,pound,curren,yen,brvbar,sect,uml,copy,ordf,laquo,not,shy,reg,macr,deg,plusmn,acute,micro,para,middot,cedil,ordm,raquo,iquest,Agrave,Aacute,Acirc,Atilde,Auml,Aring,AElig,Ccedil,Egrave,Eacute,Ecirc,Euml,Igrave,Iacute,Icirc,Iuml,ETH,Ntilde,Ograve,Oacute,Ocirc,Otilde,Ouml,times,Oslash,Ugrave,Uacute,Ucirc,Uuml,Yacute,THORN,szlig,agrave,aacute,acirc,atilde,auml,aring,aelig,ccedil,egrave,eacute,ecirc,euml,igrave,iacute,icirc,iuml,eth,ntilde,ograve,oacute,ocirc,otilde,ouml,divide,oslash,ugrave,uacute,ucirc,uuml,yacute,thorn,yuml,quot,amp,lt,gt,apos,OElig,oelig,Scaron,scaron,Yuml,circ,tilde,ensp,emsp,thinsp,zwnj,zwj,lrm,rlm,ndash,mdash,lsquo,rsquo,sbquo,ldquo,rdquo,bdquo,dagger,Dagger,permil,lsaquo,rsaquo,euro,fnof,Alpha,Beta,Gamma,Delta,Epsilon,Zeta,Eta,Theta,Iota,Kappa,Lambda,Mu,Nu,Xi,Omicron,Pi,Rho,Sigma,Tau,Upsilon,Phi,Chi,Psi,Omega,alpha,beta,gamma,delta,epsilon,zeta,eta,theta,iota,kappa,lambda,mu,nu,xi,omicron,pi,rho,sigmaf,sigma,tau,upsilon,phi,chi,psi,omega,thetasym,upsih,piv,bull,hellip,prime,Prime,oline,frasl,weierp,image,real,trade,alefsym,larr,uarr,rarr,darr,harr,crarr,lArr,uArr,rArr,dArr,hArr,forall,part,exist,empty,nabla,isin,notin,ni,prod,sum,minus,lowast,radic,prop,infin,ang,and,or,cap,cup,int,sim,cong,asymp,ne,equiv,le,ge,sub,sup,nsub,sube,supe,oplus,otimes,perp,sdot,lceil,rceil,lfloor,rfloor,lang,rang,loz,spades,clubs,hearts,diams,sup1,sup2,sup3,frac14,frac12,frac34,there4";

fn allowed_entity(name: &str) -> bool {
    static SET: Lazy<std::collections::HashSet<&'static str>> =
        Lazy::new(|| ALLOWED_ENTITY_NAMES.split(',').collect());
    SET.contains(name)
}

/// `valid_unicode( $i )`.
fn valid_unicode(i: u64) -> bool {
    i == 0x9
        || i == 0xA
        || i == 0xD
        || (0x20..=0xD7FF).contains(&i)
        || (0xE000..=0xFFFD).contains(&i)
        || (0x10000..=0x10FFFF).contains(&i)
}

/// `wp_kses_normalize_entities( $content )` (HTML context): every `&` becomes `&amp;`
/// unless it starts an allowed named entity or a valid numeric entity (which are
/// normalized: `&#0065;` → `&#065;`, `&#x0041;` → `&#x41;`).
pub fn kses_normalize_entities(s: &str) -> String {
    static NAMED: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"&amp;([A-Za-z]{2,8}[0-9]{0,2});").unwrap());
    static DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;#(0*[1-9][0-9]{0,6});").unwrap());
    static HEX: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"&amp;#[Xx](0*[1-9A-Fa-f][0-9A-Fa-f]{0,5});").unwrap());
    let c = s.replace('&', "&amp;");
    let c = NAMED.replace_all(&c, |m: &regex::Captures| {
        let n = &m[1];
        if allowed_entity(n) {
            format!("&{n};")
        } else {
            format!("&amp;{n};")
        }
    });
    let c = DEC.replace_all(&c, |m: &regex::Captures| {
        let n = &m[1];
        if valid_unicode(n.parse::<u64>().unwrap_or(0)) {
            let t = n.trim_start_matches('0');
            format!("&#{t:0>3};")
        } else {
            format!("&amp;#{n};")
        }
    });
    let c = HEX.replace_all(&c, |m: &regex::Captures| {
        let h = &m[1];
        if valid_unicode(u64::from_str_radix(h, 16).unwrap_or(0)) {
            format!("&#x{};", h.trim_start_matches('0'))
        } else {
            format!("&amp;#x{h};")
        }
    });
    c.into_owned()
}

/// `get_locale()` — `WPLANG` (option, else constant), default `en_US`; `locale` filter.
pub fn get_locale(ctx: &Ctx) -> String {
    let mut locale = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
    if let Value::String(db) = rf_core::options::get_option(ctx, "WPLANG") {
        locale = db;
    }
    if locale.is_empty() {
        locale = "en_US".to_string();
    }
    apply_filters_str(ctx, "locale", locale, &[])
}

/// `remove_accents( $text, $locale )` — transliterates accented Latin characters (after
/// NFC normalization) with WordPress' table and its de/da_DK/ca/sr_RS/bs_BA overrides.
/// An empty `locale` means `get_locale()`.
pub fn remove_accents(ctx: &Ctx, text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let locale = if locale.is_empty() {
        get_locale(ctx)
    } else {
        locale.to_string()
    };
    remove_accents_locale(text, &locale)
}

/// [`remove_accents`] for an explicit locale.
pub fn remove_accents_locale(text: &str, locale: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let normalized: String = text.nfc().collect();
    let normalized = if locale == "ca" {
        normalized.replace("l·l", "ll")
    } else {
        normalized
    };
    let mut out = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        let over: Option<&str> = if locale.starts_with("de") {
            match c {
                'Ä' => Some("Ae"),
                'ä' => Some("ae"),
                'Ö' => Some("Oe"),
                'ö' => Some("oe"),
                'Ü' => Some("Ue"),
                'ü' => Some("ue"),
                'ẞ' => Some("SS"),
                'ß' => Some("ss"),
                _ => None,
            }
        } else if locale == "da_DK" {
            match c {
                'Æ' => Some("Ae"),
                'æ' => Some("ae"),
                'Ø' => Some("Oe"),
                'ø' => Some("oe"),
                'Å' => Some("Aa"),
                'å' => Some("aa"),
                _ => None,
            }
        } else if locale == "sr_RS" || locale == "bs_BA" {
            match c {
                'Đ' => Some("DJ"),
                'đ' => Some("dj"),
                _ => None,
            }
        } else {
            None
        };
        match over.or_else(|| crate::accents::accent_replacement(c)) {
            Some(r) => out.push_str(r),
            None => out.push(c),
        }
    }
    out
}

/// `utf8_uri_encode( $utf8_string, $length )` — percent-encodes non-ASCII bytes
/// (lowercase hex), stopping before `length` encoded bytes would be exceeded (0 = no limit).
pub fn utf8_uri_encode(s: &str, length: usize) -> String {
    let mut unicode = String::new();
    let mut values: Vec<u8> = Vec::new();
    let mut num_octets = 1usize;
    let mut unicode_length = 0usize;
    for &value in s.as_bytes() {
        if value < 128 {
            if length > 0 && unicode_length + 1 > length {
                break;
            }
            unicode.push(value as char);
            unicode_length += 1;
        } else {
            if values.is_empty() {
                num_octets = if value < 224 {
                    2
                } else if value < 240 {
                    3
                } else {
                    4
                };
            }
            values.push(value);
            if length > 0 && unicode_length + num_octets * 3 > length {
                break;
            }
            if values.len() == num_octets {
                for v in &values {
                    unicode.push_str(&format!("%{v:x}"));
                }
                unicode_length += num_octets * 3;
                values.clear();
                num_octets = 1;
            }
        }
    }
    unicode
}

/// PHP's (non-Unicode) `\s` class.
static PHP_WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\t\n\x0B\x0C\r ]+").unwrap());

/// `sanitize_user( $username, $strict )` — applies the `sanitize_user` filter.
pub fn sanitize_user(ctx: &Ctx, username: &str, strict: bool) -> String {
    static OCTETS: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
    static ENTITIES: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)&.+?;").unwrap());
    static STRICT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^a-z0-9 _.\-@]").unwrap());
    let mut u = wp_strip_all_tags(username);
    u = remove_accents(ctx, &u, "");
    u = OCTETS.replace_all(&u, "").into_owned();
    u = ENTITIES.replace_all(&u, "").into_owned();
    if strict {
        u = STRICT.replace_all(&u, "").into_owned();
    }
    let u = PHP_WS.replace_all(php_trim(&u), " ").into_owned();
    apply_filters_str(ctx, "sanitize_user", u, &[json!(username), json!(strict)])
}

const STRIP_SAVE: &[&str] = &[
    "%c2%ad",
    "%c2%a1",
    "%c2%bf",
    "%c2%ab",
    "%c2%bb",
    "%e2%80%b9",
    "%e2%80%ba",
    "%e2%80%98",
    "%e2%80%99",
    "%e2%80%9c",
    "%e2%80%9d",
    "%e2%80%9a",
    "%e2%80%9b",
    "%e2%80%9e",
    "%e2%80%9f",
    "%e2%80%a2",
    "%c2%a9",
    "%c2%ae",
    "%c2%b0",
    "%e2%80%a6",
    "%e2%84%a2",
    "%c2%b4",
    "%cb%8a",
    "%cc%81",
    "%cd%81",
    "%cc%80",
    "%cc%84",
    "%cc%8c",
    "%e2%80%8b",
    "%e2%80%8c",
    "%e2%80%8d",
    "%e2%80%8e",
    "%e2%80%8f",
    "%e2%80%aa",
    "%e2%80%ab",
    "%e2%80%ac",
    "%e2%80%ad",
    "%e2%80%ae",
    "%ef%bb%bf",
    "%ef%bf%bc",
];
const DASH_SAVE: &[&str] = &[
    "%e2%80%80",
    "%e2%80%81",
    "%e2%80%82",
    "%e2%80%83",
    "%e2%80%84",
    "%e2%80%85",
    "%e2%80%86",
    "%e2%80%87",
    "%e2%80%88",
    "%e2%80%89",
    "%e2%80%8a",
    "%e2%80%a8",
    "%e2%80%a9",
    "%e2%80%af",
];

/// `sanitize_title_with_dashes( $title, '', $context )` (`context` is `display`, `save` or
/// `query`).
pub fn sanitize_title_with_dashes(title: &str, context: &str) -> String {
    static OCTET: Lazy<Regex> = Lazy::new(|| Regex::new(r"%([a-fA-F0-9][a-fA-F0-9])").unwrap());
    static OCTET_MARK: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"---([a-fA-F0-9][a-fA-F0-9])---").unwrap());
    static ENTITY: Lazy<Regex> = Lazy::new(|| Regex::new(r"&.+?;").unwrap());
    static DASHES: Lazy<Regex> = Lazy::new(|| Regex::new(r"-+").unwrap());
    let mut t = strip_tags(title);
    t = OCTET.replace_all(&t, "---$1---").into_owned();
    t = t.replace('%', "");
    t = OCTET_MARK.replace_all(&t, "%$1").into_owned();
    // Rust strings are always valid UTF-8 (wp_is_valid_utf8()).
    t = utf8_uri_encode(&t.to_lowercase(), 200).to_ascii_lowercase();
    if context == "save" {
        for s in ["%c2%a0", "%e2%80%91", "%e2%80%93", "%e2%80%94"] {
            t = t.replace(s, "-");
        }
        for s in [
            "&nbsp;", "&#8209;", "&#160;", "&ndash;", "&#8211;", "&mdash;", "&#8212;",
        ] {
            t = t.replace(s, "-");
        }
        t = t.replace('/', "-");
        for s in STRIP_SAVE {
            t = t.replace(s, "");
        }
        for s in DASH_SAVE {
            t = t.replace(s, "-");
        }
        t = t.replace("%c3%97", "x");
    }
    t = ENTITY.replace_all(&t, "").into_owned();
    t = t.replace('.', "-");
    t = t
        .chars()
        .filter(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '%' | ' ' | '_' | '-')
        })
        .collect();
    t = PHP_WS.replace_all(&t, "-").into_owned();
    t = DASHES.replace_all(&t, "-").into_owned();
    t.trim_matches('-').to_string()
}

/// Make sure WordPress' default `sanitize_title` callback (`sanitize_title_with_dashes`,
/// default-filters.php) is hooked for this request — rf-models/rf-formatting register it
/// at boot under that id; when they are not part of the app, rf-schema adds it.
fn ensure_sanitize_title_default(ctx: &Ctx) {
    let has = ctx
        .hooks
        .borrow()
        .has_filter("sanitize_title", Some("sanitize_title_with_dashes"))
        .is_some();
    if !has {
        rf_core::hooks::add_filter(
            ctx,
            "sanitize_title",
            "sanitize_title_with_dashes",
            10,
            |_, v, args| {
                let context = args
                    .get(1)
                    .map(to_php_string)
                    .unwrap_or_else(|| "display".into());
                json!(sanitize_title_with_dashes(&to_php_string(&v), &context))
            },
        );
    }
}

/// `sanitize_title( $title, $fallback_title, $context )`.
pub fn sanitize_title_ctx(ctx: &Ctx, title: &str, fallback: &str, context: &str) -> String {
    let t = if context == "save" {
        remove_accents(ctx, title, "")
    } else {
        title.to_string()
    };
    ensure_sanitize_title_default(ctx);
    let v = apply_filters(
        ctx,
        "sanitize_title",
        Value::String(t),
        &[json!(title), json!(context)],
    );
    let t = match v {
        Value::Bool(false) | Value::Null => String::new(),
        other => to_php_string(&other),
    };
    if t.is_empty() {
        fallback.to_string()
    } else {
        t
    }
}

/// `sanitize_title( $title )` (`save` context, no fallback).
pub fn sanitize_title(ctx: &Ctx, title: &str) -> String {
    sanitize_title_ctx(ctx, title, "", "save")
}

fn php_trim_chars<'a>(s: &'a str, extra: &str) -> &'a str {
    s.trim_matches(|c: char| {
        matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B') || extra.contains(c)
    })
}

/// `is_email( $email )` — returns the email when valid (the `is_email` filter may alter it).
pub fn is_email(ctx: &Ctx, email: &str) -> Option<String> {
    static LOCAL: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^[a-zA-Z0-9!#$%&'*+/=?^_`{|}~\.-]+$").unwrap());
    static PERIODS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\.{2,}").unwrap());
    static SUB: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+$").unwrap());
    let fail = |ctx: &Ctx, why: &str| -> Option<String> {
        let v = apply_filters(
            ctx,
            "is_email",
            Value::Bool(false),
            &[json!(email), json!(why)],
        );
        match v {
            Value::String(s) if !s.is_empty() => Some(s),
            _ => None,
        }
    };
    if email.len() < 6 {
        return fail(ctx, "email_too_short");
    }
    if email.get(1..).is_none_or(|r| !r.contains('@')) {
        return fail(ctx, "email_no_at");
    }
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    if !LOCAL.is_match(local) {
        return fail(ctx, "local_invalid_chars");
    }
    if PERIODS.is_match(domain) {
        return fail(ctx, "domain_period_sequence");
    }
    if php_trim_chars(domain, ".") != domain {
        return fail(ctx, "domain_period_limits");
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return fail(ctx, "domain_no_periods");
    }
    for sub in subs {
        if php_trim_chars(sub, "-") != sub {
            return fail(ctx, "sub_hyphen_limits");
        }
        if !SUB.is_match(sub) {
            return fail(ctx, "sub_invalid_chars");
        }
    }
    let v = apply_filters(ctx, "is_email", json!(email), &[json!(email), Value::Null]);
    match v {
        Value::String(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// `sanitize_email( $email )` — applies the `sanitize_email` filter.
pub fn sanitize_email(ctx: &Ctx, email: &str) -> String {
    static LOCAL_BAD: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"[^a-zA-Z0-9!#$%&'*+/=?^_`{|}~\.-]").unwrap());
    static PERIODS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\.{2,}").unwrap());
    static SUB_BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^a-z0-9-]+").unwrap());
    let out = |ctx: &Ctx, v: String, why: Option<&str>| -> String {
        apply_filters_str(ctx, "sanitize_email", v, &[json!(email), json!(why)])
    };
    if email.len() < 6 {
        return out(ctx, String::new(), Some("email_too_short"));
    }
    if email.get(1..).is_none_or(|r| !r.contains('@')) {
        return out(ctx, String::new(), Some("email_no_at"));
    }
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    let local = LOCAL_BAD.replace_all(local, "").into_owned();
    if local.is_empty() {
        return out(ctx, String::new(), Some("local_invalid_chars"));
    }
    let domain = PERIODS.replace_all(domain, "").into_owned();
    if domain.is_empty() {
        return out(ctx, String::new(), Some("domain_period_sequence"));
    }
    let domain = php_trim_chars(&domain, ".").to_string();
    if domain.is_empty() {
        return out(ctx, String::new(), Some("domain_period_limits"));
    }
    let subs: Vec<&str> = domain.split('.').collect();
    if subs.len() < 2 {
        return out(ctx, String::new(), Some("domain_no_periods"));
    }
    let mut new_subs = Vec::new();
    for sub in subs {
        let sub = php_trim_chars(sub, "-");
        let sub = SUB_BAD.replace_all(sub, "").into_owned();
        if !sub.is_empty() {
            new_subs.push(sub);
        }
    }
    if new_subs.len() < 2 {
        return out(ctx, String::new(), Some("domain_no_valid_subs"));
    }
    out(ctx, format!("{local}@{}", new_subs.join(".")), None)
}

/// `wp_allowed_protocols()` (with the `kses_allowed_protocols` filter).
pub fn wp_allowed_protocols(ctx: &Ctx) -> Vec<String> {
    let base = [
        "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp",
        "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
    ];
    let v = apply_filters(ctx, "kses_allowed_protocols", json!(base), &[]);
    let mut out: Vec<String> = Vec::new();
    match v {
        Value::Array(a) => a.iter().map(to_php_string).for_each(|p| {
            if !out.contains(&p) {
                out.push(p)
            }
        }),
        Value::Object(m) => m.values().map(to_php_string).for_each(|p| {
            if !out.contains(&p) {
                out.push(p)
            }
        }),
        other => out.push(to_php_string(&other)),
    }
    out
}

/// `wp_kses_no_null( $content )` (with `slash_zero => remove`).
pub fn wp_kses_no_null(s: &str) -> String {
    static CONTROL: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F]").unwrap());
    static SLASH_ZERO: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\+0+").unwrap());
    let s = CONTROL.replace_all(s, "");
    SLASH_ZERO.replace_all(&s, "").into_owned()
}

/// `wp_kses_decode_entities( $content )` — decodes numeric entities.
fn wp_kses_decode_entities(s: &str) -> String {
    static DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#([0-9]+);").unwrap());
    static HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"&#[Xx]([0-9A-Fa-f]+);").unwrap());
    let chr = |n: Option<u32>| {
        n.and_then(char::from_u32)
            .map(String::from)
            .unwrap_or_default()
    };
    let s = DEC.replace_all(s, |m: &regex::Captures| chr(m[1].parse::<u32>().ok()));
    HEX.replace_all(&s, |m: &regex::Captures| {
        chr(u32::from_str_radix(&m[1], 16).ok())
    })
    .into_owned()
}

/// `wp_kses_bad_protocol_once2( $scheme, $allowed_protocols )`.
fn wp_kses_bad_protocol_once2(scheme: &str, allowed: &[String]) -> String {
    let scheme = wp_kses_decode_entities(scheme);
    let scheme: String = scheme
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'))
        .collect();
    let scheme = wp_kses_no_null(&scheme).to_ascii_lowercase();
    if allowed.iter().any(|p| p.to_ascii_lowercase() == scheme) {
        format!("{scheme}:")
    } else {
        String::new()
    }
}

/// `wp_kses_bad_protocol_once( $content, $allowed_protocols, $count )`.
fn wp_kses_bad_protocol_once(content: &str, allowed: &[String], count: u32) -> String {
    static SPLIT: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i):|&#0*58;|&#x0*3a;|&colon;").unwrap());
    // preg_replace( '/(&#0*58(?![;0-9])|&#x0*3a(?![;a-f0-9]))/i', '$1;', $content )
    let content = fix_colon_entities(content);
    let Some(m) = SPLIT.find(&content) else {
        return content;
    };
    let (first, rest) = (&content[..m.start()], &content[m.end()..]);
    if first.contains("/?") {
        return content;
    }
    let mut rest = php_trim(rest).to_string();
    let protocol = wp_kses_bad_protocol_once2(first, allowed);
    if protocol == "feed:" {
        if count > 2 {
            return String::new();
        }
        rest = wp_kses_bad_protocol_once(&rest, allowed, count + 1);
        if rest.is_empty() || rest == "0" {
            return rest;
        }
    }
    format!("{protocol}{rest}")
}

/// Adds the missing `;` to `&#58` / `&#x3a` (decimal: not followed by `;` or a digit; hex:
/// not followed by `;` or a hex digit).
fn fix_colon_entities(s: &str) -> String {
    static DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#0*58").unwrap());
    static HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&#x0*3a").unwrap());
    let mut out = String::with_capacity(s.len() + 4);
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let m = HEX
            .find(rest)
            .filter(|m| m.start() == 0)
            .map(|m| (m.end(), true))
            .or_else(|| {
                DEC.find(rest)
                    .filter(|m| m.start() == 0)
                    .map(|m| (m.end(), false))
            });
        if let Some((end, hex)) = m {
            out.push_str(&rest[..end]);
            let next = rest[end..].chars().next();
            let ok = match next {
                Some(';') => true,
                Some(c) if hex => c.is_ascii_hexdigit(),
                Some(c) => c.is_ascii_digit(),
                None => false,
            };
            if !ok {
                out.push(';');
            }
            i += end;
            continue;
        }
        let ch = rest.chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `wp_kses_bad_protocol( $content, $allowed_protocols )`.
pub fn wp_kses_bad_protocol(content: &str, allowed: &[String]) -> String {
    let mut content = wp_kses_no_null(content);
    if (content.starts_with("https://") && allowed.iter().any(|p| p == "https"))
        || (content.starts_with("http://") && allowed.iter().any(|p| p == "http"))
    {
        return content;
    }
    let mut iterations = 0;
    loop {
        let original = content.clone();
        content = wp_kses_bad_protocol_once(&content, allowed, 1);
        iterations += 1;
        if original == content {
            return content;
        }
        if iterations >= 6 {
            return String::new();
        }
    }
}

/// The parts of `wp_parse_url()` `esc_url()` uses to rebuild the URL front.
fn url_front(url: &str) -> String {
    let (scheme, rest) = match url.find("://") {
        Some(p)
            if p > 0
                && url[..p]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            (Some(&url[..p]), &url[p + 3..])
        }
        _ => {
            if let Some(r) = url.strip_prefix("//") {
                (None, r)
            } else {
                return if url.starts_with('/') {
                    "//".to_string()
                } else {
                    String::new()
                };
            }
        }
    };
    let mut front = String::new();
    match scheme {
        Some(s) => {
            front.push_str(s);
            front.push_str("://");
        }
        None => front.push_str("//"),
    }
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(p) => (Some(&authority[..p]), &authority[p + 1..]),
        None => (None, authority),
    };
    if let Some(ui) = userinfo {
        front.push_str(ui);
        front.push('@');
    }
    front.push_str(hostport);
    front
}

fn esc_url_ctx(ctx: &Ctx, url: &str, context: &str) -> String {
    static BAD: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)[^a-z0-9\-~+_.?#=!&;,/:%@$|*'()\[\]\x{80}-\x{10FFFF}]").unwrap()
    });
    static PHP_FILE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").unwrap());
    let original = url;
    if url.is_empty() {
        return String::new();
    }
    let mut u = php_ltrim(url).replace(' ', "%20");
    u = BAD.replace_all(&u, "").into_owned();
    if u.is_empty() {
        return u;
    }
    if !u.to_ascii_lowercase().starts_with("mailto:") {
        loop {
            let before = u.len();
            for s in ["%0d", "%0a", "%0D", "%0A"] {
                u = u.replace(s, "");
            }
            if u.len() == before {
                break;
            }
        }
    }
    u = u.replace(";//", "://");
    if !u.contains(':') && !u.starts_with(['/', '#', '?']) && !PHP_FILE.is_match(&u) {
        u = format!("http://{u}");
    }
    if context == "display" {
        u = kses_normalize_entities(&u)
            .replace("&amp;", "&#038;")
            .replace('\'', "&#039;");
    }
    if u.contains(['[', ']']) {
        let front = url_front(&u);
        let end_dirty = if front.is_empty() {
            u.clone()
        } else {
            u.replace(&front, "")
        };
        let end_clean = end_dirty.replace('[', "%5B").replace(']', "%5D");
        if !end_dirty.is_empty() {
            u = u.replace(&end_dirty, &end_clean);
        }
    }
    let good = if u.starts_with('/') {
        u
    } else {
        let good = wp_kses_bad_protocol(&u, &wp_allowed_protocols(ctx));
        if good.to_lowercase() != u.to_lowercase() {
            return String::new();
        }
        good
    };
    apply_filters_str(ctx, "clean_url", good, &[json!(original), json!(context)])
}

/// `esc_url( $url )` (display context: `&` → `&#038;`, `'` → `&#039;`). Applies `clean_url`.
pub fn esc_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(ctx, url, "display")
}

/// `sanitize_url( $url )` (`esc_url( $url, null, 'db' )`). Applies `clean_url`.
pub fn sanitize_url(ctx: &Ctx, url: &str) -> String {
    esc_url_ctx(ctx, url, "db")
}

/// `WP_LANG_DIR` as `wp_set_lang_dir()` defines it: the constant, else
/// `wp-content/languages` when it is a directory or `wp-includes/languages` is not,
/// else `wp-includes/languages`.
pub fn wp_lang_dir(ctx: &Ctx) -> std::path::PathBuf {
    let cfg = ctx.cfg();
    if let Some(d) = cfg.constant("WP_LANG_DIR") {
        return std::path::PathBuf::from(d);
    }
    let content = cfg.content_dir().join("languages");
    let inc = cfg.includes_dir().join("languages");
    if content.is_dir() || !inc.is_dir() { content } else { inc }
}

/// `glob( "$dir/*$suffix" )` (sorted, no dot files).
fn glob_suffix(dir: &str, suffix: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(if dir.is_empty() { "/" } else { dir }) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.ends_with(suffix) && !n.starts_with('.'))
        .map(|n| format!("{dir}/{n}"))
        .collect();
    out.sort();
    out
}

fn value_strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `WP_Textdomain_Registry::get_language_files_from_path( $path )`: the `*.mo` files, then
/// the `*.l10n.php` files of a directory (filter `pre_get_language_files_from_path`; cached
/// in the `translation_files` object-cache group under `md5( $path )`, shared with rf-l10n).
pub fn get_language_files_from_path(ctx: &Ctx, path: &str) -> Vec<String> {
    let path = format!("{}/", path.trim_end_matches('/'));
    let pre = rf_core::hooks::apply_filters(
        ctx,
        "pre_get_language_files_from_path",
        Value::Null,
        &[json!(path)],
    );
    if !pre.is_null() {
        return value_strings(&pre);
    }
    let cache_key = rf_core::util::md5_hex(path.as_bytes());
    if let Some(v) = ctx.cache.borrow_mut().get(&cache_key, "translation_files") {
        return value_strings(&v);
    }
    let dir = path.trim_end_matches('/');
    let mut files = glob_suffix(dir, ".mo");
    files.extend(glob_suffix(dir, ".l10n.php"));
    ctx.cache
        .borrow_mut()
        .set(&cache_key, json!(files), "translation_files");
    files
}

/// PHP `basename( $path, $suffix )`.
fn php_basename<'a>(path: &'a str, suffix: &str) -> &'a str {
    let base = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    match base.strip_suffix(suffix) {
        Some(b) if !b.is_empty() && !suffix.is_empty() => b,
        _ => base,
    }
}

/// `get_available_languages()` — the languages installed in `WP_LANG_DIR` (`*.mo` and
/// `*.l10n.php` translation files, excluding `continents-cities-*`, `ms-*` and `admin-*`),
/// filter `get_available_languages`.
pub fn get_available_languages(ctx: &Ctx) -> Vec<String> {
    get_available_languages_in(ctx, None)
}

/// `get_available_languages( $dir )`: like [`get_available_languages`] for `dir` (`None` =
/// `WP_LANG_DIR`); `.mo` files first, then languages only present as `.l10n.php`
/// (`array_unique()` of both lists).
pub fn get_available_languages_in(ctx: &Ctx, dir: Option<&str>) -> Vec<String> {
    let path = match dir {
        Some(d) => d.to_string(),
        None => wp_lang_dir(ctx).to_string_lossy().trim_end_matches('/').to_string(),
    };
    let mut langs: Vec<String> = Vec::new();
    for file in get_language_files_from_path(ctx, &path) {
        let base = php_basename(&file, ".mo");
        let base = php_basename(base, ".l10n.php");
        if base.starts_with("continents-cities")
            || base.starts_with("ms-")
            || base.starts_with("admin-")
            || langs.iter().any(|l| l == base)
        {
            continue;
        }
        langs.push(base.to_string());
    }
    let dir_arg = dir.map(|d| json!(d)).unwrap_or(Value::Null);
    value_strings(&rf_core::hooks::apply_filters(
        ctx,
        "get_available_languages",
        json!(langs),
        &[dir_arg],
    ))
}

/// `sanitize_option( $option, $value )`.
///
/// The canonical implementation is the app's registered [`rf_core::options::OptionSanitizer`]
/// (the binary installs rf-formatting's `sanitize_option`, which also records settings
/// errors); when one is registered this delegates to it through
/// [`rf_core::options::sanitize_option`]. Without one (e.g. rf-schema used standalone),
/// this crate's own port runs: [`sanitize_option_fallback`] followed by the
/// `sanitize_option_{$option}` filter.
pub fn sanitize_option(ctx: &Ctx, option: &str, value: Value) -> Value {
    if ctx.reg::<rf_core::options::OptionSanitizer>().is_some() {
        return rf_core::options::sanitize_option(ctx, option, value);
    }
    let original = value.clone();
    let new_value = sanitize_option_fallback(ctx, option, value);
    apply_filters(
        ctx,
        &format!("sanitize_option_{option}"),
        new_value,
        &[json!(option), original],
    )
}

/// This crate's port of the `sanitize_option()` switch for the options WordPress' install
/// and upgrade routines write (all branches except the multisite-only ones), **without**
/// the final `sanitize_option_{$option}` filter. Invalid values fall back to the current
/// option value, like WordPress (the settings error itself is not recorded). Only used when
/// no [`rf_core::options::OptionSanitizer`] is registered.
pub fn sanitize_option_fallback(ctx: &Ctx, option: &str, value: Value) -> Value {
    let mut error = false;
    let s = || to_php_string(&value);
    let new_value: Value = match option {
        "admin_email" | "new_admin_email" => {
            let e = sanitize_email(ctx, &s());
            if is_email(ctx, &e).is_none() {
                error = true;
            }
            Value::String(e)
        }
        "thumbnail_size_w"
        | "thumbnail_size_h"
        | "medium_size_w"
        | "medium_size_h"
        | "medium_large_size_w"
        | "medium_large_size_h"
        | "large_size_w"
        | "large_size_h"
        | "mailserver_port"
        | "comment_max_links"
        | "page_on_front"
        | "page_for_posts"
        | "rss_excerpt_length"
        | "default_category"
        | "default_email_category"
        | "default_link_category"
        | "close_comments_days_old"
        | "comments_per_page"
        | "thread_comments_depth"
        | "users_can_register"
        | "start_of_week"
        | "site_icon"
        | "fileupload_maxk" => {
            json!(absint(&value))
        }
        "posts_per_page" | "posts_per_rss" => {
            let mut v = value_intval(&value);
            if v == 0 {
                v = 1;
            }
            if v < -1 {
                v = v.abs();
            }
            json!(v)
        }
        "default_ping_status" | "default_comment_status" => {
            // `'0' === (string) $value || '' === $value`
            if s() == "0" || value == json!("") {
                json!("closed")
            } else {
                value.clone()
            }
        }
        "blogdescription" | "blogname" => Value::String(rf_core::escape::esc_html(&s())),
        "blog_charset" => match &value {
            Value::String(v) => Value::String(
                v.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect(),
            ),
            _ => json!(""),
        },
        "blog_public" => {
            if value.is_null() {
                json!(1)
            } else {
                json!(value_intval(&value))
            }
        }
        "date_format" | "time_format" | "mailserver_url" | "mailserver_login"
        | "mailserver_pass" | "upload_path" => {
            Value::String(kses_normalize_entities(&strip_tags(&s())))
        }
        "ping_sites" => {
            let v: Vec<String> = s()
                .split('\n')
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty() && l != "0")
                .map(|l| sanitize_url(ctx, &l))
                .filter(|l| !l.is_empty() && l != "0")
                .collect();
            Value::String(v.join("\n"))
        }
        "gmt_offset" => {
            if rf_core::php::is_numeric(&s()) || value.is_number() {
                Value::String(
                    s().chars()
                        .filter(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '-'))
                        .collect(),
                )
            } else {
                json!("")
            }
        }
        "siteurl" | "home" => {
            let v = s();
            if Regex::new(r"(?i)http(s?)://(.+)").unwrap().is_match(&v) {
                Value::String(sanitize_url(ctx, &v))
            } else {
                error = true;
                value.clone()
            }
        }
        "WPLANG" => {
            let v = s();
            let mut allowed = get_available_languages(ctx);
            if let Some(c) = ctx.cfg().constant("WPLANG")
                && !c.is_empty()
                && c != "en_US"
            {
                allowed.push(c.to_string());
            }
            if !allowed.contains(&v) && rf_core::php::truthy(&value) {
                rf_core::options::get_option(ctx, option)
            } else {
                value.clone()
            }
        }
        "timezone_string" => {
            let v = s();
            if rf_core::php::truthy(&value) && v.parse::<chrono_tz::Tz>().is_err() {
                error = true;
            }
            value.clone()
        }
        "permalink_structure" | "category_base" | "tag_base" => {
            let v = sanitize_url(ctx, &s()).replace("http://", "");
            if option == "permalink_structure"
                && !v.is_empty()
                && !Regex::new(r"%[^/%]+%").unwrap().is_match(&v)
            {
                error = true;
            }
            Value::String(v)
        }
        "show_on_front" => {
            if s() != "page" || !value.is_string() {
                json!("posts")
            } else {
                value.clone()
            }
        }
        "default_role" => {
            let roles =
                rf_core::options::get_option(ctx, &format!("{}user_roles", ctx.db().prefix));
            let exists = |r: &str| roles.get(r).is_some();
            if !exists(&s()) && exists("subscriber") {
                json!("subscriber")
            } else {
                value.clone()
            }
        }
        "moderation_keys" | "disallowed_keys" => {
            let mut seen: Vec<String> = Vec::new();
            for l in s().split('\n') {
                let l = l.trim().to_string();
                if l.is_empty() || l == "0" || seen.contains(&l) {
                    continue;
                }
                seen.push(l);
            }
            Value::String(seen.join("\n"))
        }
        _ => value.clone(),
    };
    if error {
        rf_core::options::get_option(ctx, option)
    } else {
        new_value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(
            sanitize_title_with_dashes("Uncategorized", "save"),
            "uncategorized"
        );
        assert_eq!(
            sanitize_title_with_dashes("hello-world", "save"),
            "hello-world"
        );
        assert_eq!(
            sanitize_title_with_dashes("John.Doe @ Home", "save"),
            "john-doe-home"
        );
        assert_eq!(sanitize_title_with_dashes("a%20b", "save"), "a%20b");
    }

    #[test]
    fn entities() {
        assert_eq!(
            kses_normalize_entities("a & b &amp; &#039; &bogus"),
            "a &amp; b &amp; &#039; &amp;bogus"
        );
    }
}
