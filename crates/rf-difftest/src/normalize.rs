//! Normalization of volatile output so that two servers producing semantically identical
//! responses compare equal.
//!
//! Applied identically to both sides (after the per-side base URL is replaced):
//!
//! * **Base URLs / hosts**: `http://127.0.0.1:8083` (+ JSON-escaped, URL-encoded, double-encoded,
//!   https, bare `host:port`) → `{SITE}`/`{SITE_ENC}`/`{HOST}`…; `md5(siteurl)` (WordPress'
//!   `COOKIEHASH`) → `{COOKIEHASH}`. Aliases (`--php-alias`, `--rs-alias`) map extra origins.
//! * **Nonces**: 10-hex tokens after any `*nonce*` key (`_wpnonce=…`, `"nonce":"…"`,
//!   `data-nonce="…"`, `<input name="_wpnonce" value="…">`, `createNonceMiddleware("…")`, …).
//! * **Times derived from "now"**: unix timestamps (s / ms), ISO/MySQL datetimes, HTTP/RFC 2822
//!   dates and admin "F j, Y g:i a" / "Y/m/d at g:i a" strings that fall inside the request's
//!   time window → `{NOW_*}`.
//! * **Random values**: oEmbed `data-secret`/`#?secret=`, generated passwords (`data-pw`),
//!   `wp_generate_uuid4()` values outside the content.
//! * **Timing comments** (`<!-- N queries in X seconds -->`), optional `ver=` values.
//! * **Cookies** in `Set-Cookie`: values and expiry instants (→ past/future) are masked.
//! * User rules: `--normalize 'REGEX=>REPLACEMENT'`.

use md5::{Digest, Md5};
use once_cell::sync::Lazy;
use regex::{Captures, Regex};

#[derive(Debug, Clone)]
pub struct NormOptions {
    /// Replace every `ver=` query value.
    pub ignore_ver: bool,
    /// Seconds of slack around a request's [start, end] time for "now" detection.
    pub now_slack: i64,
    /// Mask nonces.
    pub nonces: bool,
    /// Extra response headers (lower-case) not compared (`--ignore-header`).
    pub ignore_headers: Vec<String>,
}

impl Default for NormOptions {
    fn default() -> Self {
        NormOptions {
            ignore_ver: false,
            now_slack: 300,
            nonces: true,
            ignore_headers: Vec::new(),
        }
    }
}

/// Literal replacements for one side.
#[derive(Debug, Clone, Default)]
struct SideRules {
    literals: Vec<(String, String)>,
}

impl SideRules {
    fn new(origins: &[String]) -> SideRules {
        let mut lits: Vec<(String, String)> = Vec::new();
        for o in origins {
            let o = o.trim_end_matches('/');
            let (scheme, hostport) = match o.split_once("://") {
                Some((s, h)) => (s, h),
                None => ("http", o),
            };
            let plain = format!("{scheme}://{hostport}");
            let other_scheme = if scheme == "https" { "http" } else { "https" };
            let alt = format!("{other_scheme}://{hostport}");
            for (u, tag) in [(plain.clone(), "{SITE}"), (alt.clone(), "{SITE_ALT}")] {
                lits.push((u.replace('/', "\\/"), tag.to_string()));
                lits.push((enc(&u), format!("{}_ENC}}", &tag[..tag.len() - 1])));
                lits.push((
                    enc(&u).to_ascii_lowercase(),
                    format!("{}_ENC}}", &tag[..tag.len() - 1]),
                ));
                lits.push((enc(&enc(&u)), format!("{}_ENC2}}", &tag[..tag.len() - 1])));
                lits.push((u.clone(), tag.to_string()));
            }
            let hash = hex_md5(&plain);
            lits.push((hash, "{COOKIEHASH}".into()));
            lits.push((enc(hostport), "{HOST}".into()));
            lits.push((hostport.to_string(), "{HOST}".into()));
        }
        // Longest first so that e.g. the escaped form wins over the bare host.
        lits.sort_by_key(|x| std::cmp::Reverse(x.0.len()));
        lits.dedup_by(|a, b| a.0 == b.0);
        SideRules { literals: lits }
    }

    fn apply(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (from, to) in &self.literals {
            if out.contains(from.as_str()) {
                out = out.replace(from.as_str(), to);
            }
        }
        out
    }
}

fn enc(s: &str) -> String {
    crate::http::urlencode(s)
}

pub fn hex_md5(s: &str) -> String {
    let mut h = Md5::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The normalizer for one comparison run (side 0 = PHP, side 1 = RustFolio).
#[derive(Debug, Clone)]
pub struct Normalizer {
    sides: [SideRules; 2],
    pub opts: NormOptions,
    custom: Vec<(Regex, String)>,
}

static NONCE_KV: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)(nonce[A-Za-z0-9_\-]*(?:\\?["'])?\s*(?:=>|=|:|,|%3D)\s*(?:\\?["']|&quot;|&#0?39;)?)[0-9a-f]{10}\b"#).unwrap()
});
static NONCE_INPUT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)(<input\b[^>]*?\b(?:name|id)=["'][^"']*nonce[^"']*["'][^>]*?\bvalue=["'])[0-9a-f]{10}\b"#).unwrap()
});
static NONCE_INPUT_REV: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"(?i)(<input\b[^>]*?\bvalue=["'])[0-9a-f]{10}(["'][^>]*?\b(?:name|id)=["'][^"']*nonce)"#,
    )
    .unwrap()
});
static NONCE_MIDDLEWARE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(createNonceMiddleware\(\s*["'])[0-9a-f]{10}\b"#).unwrap());
static ONLY_NONCE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^\s*[0-9a-f]{10}\s*$"#).unwrap());
static EMBED_SECRET: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"((?:data-secret=|secret=)(?:\\?["']|&quot;|&#0?34;)?)[A-Za-z0-9]{10}\b"#).unwrap()
});
/// `print_embed_sharing_dialog()`: `get_the_ID() . '-' . wp_rand()`.
static EMBED_SHARE_ID: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(wp-embed-share-(?:tab|description)-(?:wordpress|html)-\d+-)\d+"#).unwrap()
});
/// `uniqid()`: 8 hex digits of seconds + 5 of microseconds.
static UNIQID: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\b([0-9a-f]{8})[0-9a-f]{5}\b"#).unwrap());
/// Hidden inputs carrying a 10-hex value are nonce fields whatever their name (`_inline_edit`,
/// `_wp_unfiltered_html_comment`, …).
static HIDDEN_HEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(<input\b[^>]*?\btype=["']hidden["'][^>]*?\bvalue=["'])[0-9a-f]{10}(["'])"#)
        .unwrap()
});
static HIDDEN_HEX_REV: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(<input\b[^>]*?\bvalue=["'])[0-9a-f]{10}(["'][^>]*?\btype=["']hidden["'])"#)
        .unwrap()
});
/// `"nonces":{"update":"…"}`, `"nonce":{"sendToEditor":"…"}`.
static NONCE_OBJECT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)nonces?\\?["']?\s*:\s*\{[^{}]*\}"#).unwrap());
/// Any quoted 10-hex string with letters and digits (JS call arguments such as
/// `imageEdit.open( 6, "…" )`): in WordPress output these are nonces.
static QUOTED_HEX10: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(\\?["']|&quot;|&#0?39;|&#0?34;)([0-9a-f]{10})(\\?["']|&quot;|&#0?39;|&#0?34;)"#)
        .unwrap()
});
/// `imageEdit.open( 11, "…" )` / `imageEdit.save(…)`: the nonce argument may be all digits,
/// which [`QUOTED_HEX10`] deliberately leaves alone.
static IMGEDIT_NONCE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(imageEdit\.\w+\(\s*\d+\s*,\s*(?:\\?["']|&quot;|&#0?39;|&#0?34;))[0-9a-f]{10}\b"#)
        .unwrap()
});
static HEX10_QUOTED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(\\?["'])[0-9a-f]{10}(\\?["'])"#).unwrap());
/// `antispambot()` randomly entity-encodes e-mail characters.
static ENTITY_RUN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"[A-Za-z0-9._%+\-]*(?:&#0*\d{2,3};[A-Za-z0-9._%+\-]*)+"#).unwrap());
static NUM_ENTITY: Lazy<Regex> = Lazy::new(|| Regex::new(r#"&#0*(\d{2,3});"#).unwrap());
static EMAIL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"^[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+$"#).unwrap()
});
/// `wp-comments-post.php` redirect of a held comment: `moderation-hash=wp_hash(comment_date_gmt)`
/// of a comment created "now".
static MODERATION_HASH: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(moderation-hash=)[0-9a-f]{32}"#).unwrap());
/// `touch_time()` fields that carry the current time (Quick Edit, new posts).
static TOUCH_TIME: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(<input\b[^>]*\bname="(?:ss|mn|hidden_ss|hidden_mn|cur_ss|cur_mn|cur_hh|cur_jj|cur_mm|cur_aa)"[^>]*\bvalue=")\d+"#).unwrap()
});
/// Durations computed from "now" ("overdue by 43 seconds", "3 mins ago").
static SECONDS: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\b\d+ (seconds?|secs?)\b"#).unwrap());
/// Random strings: `options-writing.php` post-by-email suggestions.
static KBD_RANDOM: Lazy<Regex> = Lazy::new(|| Regex::new(r#"<kbd>[A-Za-z0-9]{8}</kbd>"#).unwrap());
/// Site Health debug data that depends on the PHP process.
/// Site Health info table rows `<th>Opcode cache …</th><td>…</td>` (hit rate, memory usage).
static OPCACHE_ROW: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(Opcode cache[^<]*</th>\s*<td>)[^<]*"#).unwrap());
static OPCACHE_LINE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(opcode_cache_[a-z_]+: )[^\n<]*"#).unwrap());
/// `wp_generate_uuid4()` values in uuid-named fields (customizer changesets …).
static UUID_FIELD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)(uuid\\?["']?\s*(?:=|:|%3D)\s*\\?["']?)[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"#).unwrap()
});
/// Database names of the comparison setup.
static DB_NAMES: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\brf_cmp_(?:php|rs|val)\b"#).unwrap());
static DATA_PW: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(data-pw=")[^"]*(")"#).unwrap());
static QUERY_COMMENT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"<!--\s*\d+ queries[^>]*?seconds\.?\s*-->"#).unwrap());
static VER: Lazy<Regex> = Lazy::new(|| Regex::new(r#"([?&;]ver=)[A-Za-z0-9._\-]+"#).unwrap());

static TS_SEC: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\b(1[0-9]{9})(?:\.\d+)?\b"#).unwrap());
static TS_MS: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\b(1[0-9]{12})\b"#).unwrap());
static ISO_DT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"\b(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2}):(\d{2})(\.\d+)?(Z|[+-]\d{2}:?\d{2})?"#,
    )
    .unwrap()
});
/// XML-RPC `dateTime.iso8601` (`20261208T08:46:50`).
static COMPACT_DT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"\b(\d{4})(\d{2})(\d{2})T(\d{2}):(\d{2}):(\d{2})(Z)?"#).unwrap());
static HTTP_DATE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]*, (\d{1,2})[ -](Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[ -](\d{2,4}) (\d{2}):(\d{2}):(\d{2})(?: (GMT|UTC|[+-]\d{4}))?"#).unwrap()
});
static HUMAN_DT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"\b(January|February|March|April|May|June|July|August|September|October|November|December) (\d{1,2}), (\d{4})(?:,| at|, at)? (\d{1,2}):(\d{2})(?::(\d{2}))? ?([ap]m|[AP]M)?"#).unwrap()
});
static SLASH_DT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"\b(\d{4})/(\d{2})/(\d{2})(?: at)? (\d{1,2}):(\d{2})(?::(\d{2}))? ?([ap]m|[AP]M)?"#,
    )
    .unwrap()
});

const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Naive (timezone-unknown) datetimes are compared with this extra tolerance.
const NAIVE_TZ_SLACK: i64 = 14 * 3600;

fn naive_ts(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
    chrono::NaiveDate::from_ymd_opt(y, mo, d)?
        .and_hms_opt(h, mi, s)
        .map(|dt| dt.and_utc().timestamp())
}

/// Parse an HTTP / cookie date (`Thu, 01 Jan 1970 00:00:01 GMT`, `Thu, 01-Jan-1970 …`, RFC 2822).
pub fn parse_http_date(s: &str) -> Option<i64> {
    let c = HTTP_DATE.captures(s.trim())?;
    let d: u32 = c[1].parse().ok()?;
    let mo = MONTHS_SHORT.iter().position(|m| *m == &c[2])? as u32 + 1;
    let mut y: i32 = c[3].parse().ok()?;
    if y < 100 {
        y += if y < 70 { 2000 } else { 1900 };
    }
    let mut ts = naive_ts(
        y,
        mo,
        d,
        c[4].parse().ok()?,
        c[5].parse().ok()?,
        c[6].parse().ok()?,
    )?;
    let z = c.get(7).map(|m| m.as_str()).unwrap_or("GMT");
    if z.starts_with('+') || z.starts_with('-') {
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let hh: i64 = z[1..3].parse().ok()?;
        let mm: i64 = z[3..5].parse().ok()?;
        ts -= sign * (hh * 3600 + mm * 60);
    }
    Some(ts)
}

/// A time window `[lo, hi]` (unix seconds) considered "now" for one request pair.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub lo: i64,
    pub hi: i64,
}

impl Window {
    pub fn new(start: i64, end: i64, slack: i64) -> Window {
        Window {
            lo: start.min(end) - slack,
            hi: start.max(end) + slack,
        }
    }
    fn contains(&self, t: i64) -> bool {
        t >= self.lo && t <= self.hi
    }
    /// Unix timestamps: "now" or derived from it (transient/cron expirations up to 8 days ahead,
    /// "last checked" values up to a day back).
    fn contains_ts(&self, t: i64) -> bool {
        t >= self.lo - 86_400 && t <= self.hi + 8 * 86_400
    }
    fn contains_naive(&self, t: i64) -> bool {
        t >= self.lo - NAIVE_TZ_SLACK && t <= self.hi + NAIVE_TZ_SLACK
    }
}

impl Normalizer {
    /// `php`/`rs`: each side's base URL followed by its aliases.
    pub fn new(php: &[String], rs: &[String], opts: NormOptions) -> Normalizer {
        Normalizer {
            sides: [SideRules::new(php), SideRules::new(rs)],
            opts,
            custom: Vec::new(),
        }
    }

    /// Add a user rule `REGEX=>REPLACEMENT` (applied last, to both sides).
    pub fn add_rule(&mut self, rule: &str) -> Result<(), String> {
        let (re, rep) = rule
            .split_once("=>")
            .ok_or_else(|| format!("rule must be REGEX=>REPLACEMENT: {rule}"))?;
        let re = Regex::new(re).map_err(|e| format!("bad regex in rule {rule}: {e}"))?;
        self.custom.push((re, rep.to_string()));
        Ok(())
    }

    /// Normalize a response body (any content type).
    pub fn body(&self, side: usize, text: &str, w: Window) -> String {
        let mut s = self.sides[side].apply(text);
        if self.opts.nonces {
            if ONLY_NONCE.is_match(&s) {
                return "{NONCE}".into();
            }
            s = mask_nonces(&s);
        }
        s = EMBED_SECRET.replace_all(&s, "${1}{SECRET}").into_owned();
        s = EMBED_SHARE_ID.replace_all(&s, "${1}{RAND}").into_owned();
        s = decode_spam_entities(&s);
        s = TOUCH_TIME.replace_all(&s, "${1}{T}").into_owned();
        s = MODERATION_HASH.replace_all(&s, "${1}{HASH}").into_owned();
        s = SECONDS.replace_all(&s, "{N} ${1}").into_owned();
        s = KBD_RANDOM.replace_all(&s, "<kbd>{RAND}</kbd>").into_owned();
        s = OPCACHE_LINE.replace_all(&s, "${1}{OPCACHE}").into_owned();
        s = OPCACHE_ROW.replace_all(&s, "${1}{OPCACHE}").into_owned();
        s = DB_NAMES.replace_all(&s, "{DB_NAME}").into_owned();
        s = UUID_FIELD.replace_all(&s, "${1}{UUID}").into_owned();
        s = DATA_PW.replace_all(&s, "${1}{PW}${2}").into_owned();
        s = QUERY_COMMENT
            .replace_all(&s, "<!-- {QUERIES} -->")
            .into_owned();
        if self.opts.ignore_ver {
            s = VER.replace_all(&s, "${1}{VER}").into_owned();
        }
        s = mask_times(&s, w);
        for (re, rep) in &self.custom {
            s = re.replace_all(&s, rep.as_str()).into_owned();
        }
        s
    }

    /// Normalize one header value.
    pub fn header(&self, side: usize, name: &str, value: &str, w: Window) -> String {
        match name {
            "set-cookie" => self.cookie(side, value, w),
            "x-wp-nonce" if self.opts.nonces => "{NONCE}".into(),
            // `time() + N` (10 minutes for moderation links, 10 days for JS, 1 year for
            // load-styles/load-scripts): keep the offset, rounded to minutes.
            "expires" => match parse_http_date(value) {
                Some(t) if t >= w.lo => {
                    let mid = (w.lo + w.hi) / 2;
                    format!("{{NOW+{}m}}", ((t - mid) as f64 / 60.0).round() as i64)
                }
                _ => self.body(side, value, w),
            },
            _ => self.body(side, value, w),
        }
    }

    /// `Set-Cookie`: keep name and attributes, mask the value and the expiry instant.
    fn cookie(&self, side: usize, value: &str, w: Window) -> String {
        let v = self.sides[side].apply(value);
        let mut parts = v.split(';').map(str::trim);
        let first = parts.next().unwrap_or("");
        let (name, val) = first.split_once('=').unwrap_or((first, ""));
        let masked =
            if val.is_empty() || val == " " || val == "+" || val == "%20" || val == "deleted" {
                val.to_string()
            } else if name == "wordpress_test_cookie" || name.starts_with("wp-settings") {
                mask_times(val, w)
            } else {
                "{V}".to_string()
            };
        let mut out = vec![format!("{name}={masked}")];
        for a in parts {
            let (k, av) = a.split_once('=').unwrap_or((a, ""));
            let kl = k.to_ascii_lowercase();
            if kl == "expires" {
                let t = parse_http_date(av);
                let rel = match t {
                    Some(t) if t < w.lo => "{PAST}",
                    Some(_) => "{FUTURE}",
                    None => "{?}",
                };
                out.push(format!("{k}={rel}"));
            } else if kl == "max-age" {
                let n: i64 = av.trim().parse().unwrap_or(0);
                out.push(format!(
                    "{k}={}",
                    if n <= 0 { "{PAST}" } else { "{FUTURE}" }
                ));
            } else {
                out.push(a.to_string());
            }
        }
        out.join("; ")
    }
}

fn mask_nonces(s: &str) -> String {
    let s = NONCE_OBJECT.replace_all(s, |c: &Captures| {
        HEX10_QUOTED
            .replace_all(&c[0], "${1}{NONCE}${2}")
            .into_owned()
    });
    let s = HIDDEN_HEX.replace_all(&s, "${1}{NONCE}${2}");
    let s = HIDDEN_HEX_REV.replace_all(&s, "${1}{NONCE}${2}");
    let s = NONCE_INPUT.replace_all(&s, "${1}{NONCE}");
    let s = NONCE_INPUT_REV.replace_all(&s, "${1}{NONCE}${2}");
    let s = NONCE_MIDDLEWARE.replace_all(&s, "${1}{NONCE}");
    let s = IMGEDIT_NONCE.replace_all(&s, "${1}{NONCE}");
    let s = NONCE_KV.replace_all(&s, "${1}{NONCE}");
    QUOTED_HEX10
        .replace_all(&s, |c: &Captures| {
            let h = &c[2];
            if h.bytes().any(|b| b.is_ascii_digit()) && h.bytes().any(|b| b.is_ascii_alphabetic()) {
                format!("{}{{NONCE}}{}", &c[1], &c[3])
            } else {
                c[0].to_string()
            }
        })
        .into_owned()
}

fn mask_times(s: &str, w: Window) -> String {
    let s = UNIQID.replace_all(s, |c: &Captures| {
        let t = i64::from_str_radix(&c[1], 16).unwrap_or(0);
        if w.contains(t) {
            "{UNIQID}".to_string()
        } else {
            c[0].to_string()
        }
    });
    let s = TS_MS.replace_all(&s, |c: &Captures| {
        let t: i64 = c[1].parse().unwrap_or(0) / 1000;
        if w.contains_ts(t) {
            "{NOW_TS_MS}".to_string()
        } else {
            c[0].to_string()
        }
    });
    let s = TS_SEC.replace_all(&s, |c: &Captures| {
        let t: i64 = c[1].parse().unwrap_or(0);
        if w.contains_ts(t) {
            "{NOW_TS}".to_string()
        } else {
            c[0].to_string()
        }
    });
    let s = HTTP_DATE.replace_all(&s, |c: &Captures| match parse_http_date(&c[0]) {
        Some(t) if w.contains(t) => "{NOW_HTTPDATE}".to_string(),
        _ => c[0].to_string(),
    });
    let s = ISO_DT.replace_all(&s, |c: &Captures| {
        let n = |i: usize| {
            c.get(i)
                .and_then(|m| m.as_str().parse::<u32>().ok())
                .unwrap_or(0)
        };
        let Some(mut t) = naive_ts(n(1) as i32, n(2), n(3), n(4), n(5), n(6)) else {
            return c[0].to_string();
        };
        let ok = match c.get(8).map(|m| m.as_str()) {
            Some("Z") => w.contains(t),
            Some(z) => {
                let digits: String = z[1..].chars().filter(|c| c.is_ascii_digit()).collect();
                let off = digits[..2].parse::<i64>().unwrap_or(0) * 3600
                    + digits[2..].parse::<i64>().unwrap_or(0) * 60;
                t -= if z.starts_with('-') { -off } else { off };
                w.contains(t)
            }
            None => w.contains_naive(t),
        };
        if ok {
            "{NOW_DT}".to_string()
        } else {
            c[0].to_string()
        }
    });
    let s = COMPACT_DT.replace_all(&s, |c: &Captures| {
        let n = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        match naive_ts(n(1) as i32, n(2), n(3), n(4), n(5), n(6)) {
            Some(t) if w.contains_naive(t) => "{NOW_DT}".to_string(),
            _ => c[0].to_string(),
        }
    });
    let s = HUMAN_DT.replace_all(&s, |c: &Captures| {
        let mo = MONTHS_LONG
            .iter()
            .position(|m| *m == &c[1])
            .map(|p| p as u32 + 1)
            .unwrap_or(1);
        match human_ts(c, c[3].parse().unwrap_or(0), mo, c[2].parse().unwrap_or(1)) {
            Some(t) if w.contains_naive(t) => "{NOW_HUMAN}".to_string(),
            _ => c[0].to_string(),
        }
    });
    let s = SLASH_DT.replace_all(&s, |c: &Captures| {
        match human_ts(
            c,
            c[1].parse().unwrap_or(0),
            c[2].parse().unwrap_or(1),
            c[3].parse().unwrap_or(1),
        ) {
            Some(t) if w.contains_naive(t) => "{NOW_HUMAN}".to_string(),
            _ => c[0].to_string(),
        }
    });
    s.into_owned()
}

/// Decode numeric entities of e-mail characters in runs that decode to an e-mail address
/// (`antispambot()` encodes a random subset of the characters). Other entity runs are left
/// alone so that real encoding differences stay visible.
fn decode_spam_entities(s: &str) -> String {
    if !s.contains("&#") {
        return s.to_string();
    }
    ENTITY_RUN
        .replace_all(s, |c: &Captures| {
            let decoded = NUM_ENTITY
                .replace_all(&c[0], |e: &Captures| {
                    let n: u32 = e[1].parse().unwrap_or(0);
                    match char::from_u32(n) {
                        Some(ch)
                            if ch.is_ascii_alphanumeric()
                                || matches!(ch, '@' | '.' | '-' | '_' | '+') =>
                        {
                            ch.to_string()
                        }
                        _ => e[0].to_string(),
                    }
                })
                .into_owned();
            if EMAIL.is_match(&decoded) {
                decoded
            } else {
                c[0].to_string()
            }
        })
        .into_owned()
}

/// Time of a human date match whose captures 4..=7 are hour, minute, second?, am/pm?.
fn human_ts(c: &Captures, y: i32, mo: u32, d: u32) -> Option<i64> {
    let mut h: u32 = c[4].parse().ok()?;
    let mi: u32 = c[5].parse().ok()?;
    let sec: u32 = c.get(6).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    if let Some(ap) = c.get(7) {
        let pm = ap.as_str().eq_ignore_ascii_case("pm");
        if h == 12 {
            h = 0;
        }
        if pm {
            h += 12;
        }
    }
    naive_ts(y, mo, d, h.min(23), mi.min(59), sec.min(59))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n() -> Normalizer {
        Normalizer::new(
            &["http://127.0.0.1:8083".into()],
            &["http://127.0.0.1:8091".into()],
            NormOptions::default(),
        )
    }
    fn w() -> Window {
        let now = chrono::Utc::now().timestamp();
        Window::new(now, now, 60)
    }

    #[test]
    fn urls() {
        let a = n().body(0, r#"<a href="http://127.0.0.1:8083/x">x</a> "http:\/\/127.0.0.1:8083\/y" redirect_to=http%3A%2F%2F127.0.0.1%3A8083%2F //127.0.0.1:8083/z"#, w());
        let b = n().body(1, r#"<a href="http://127.0.0.1:8091/x">x</a> "http:\/\/127.0.0.1:8091\/y" redirect_to=http%3A%2F%2F127.0.0.1%3A8091%2F //127.0.0.1:8091/z"#, w());
        assert_eq!(a, b);
        assert!(a.contains("{SITE}/x"));
        assert!(a.contains("{SITE_ENC}%2F"));
        let h = hex_md5("http://127.0.0.1:8083");
        assert_eq!(
            n().body(0, &format!("wordpress_logged_in_{h}"), w()),
            "wordpress_logged_in_{COOKIEHASH}"
        );
    }

    #[test]
    fn nonces() {
        let s = r#"<a href="x.php?action=trash&amp;_wpnonce=0123456789">t</a> <input type="hidden" id="_wpnonce" name="_wpnonce" value="abcdef0123" /> {"nonce":"aaaaaaaaaa","restNonce":"bbbbbbbbbb"} wp.apiFetch.createNonceMiddleware( "cccccccccc" ) data-nonce="dddddddddd" <input value="eeeeeeeeee" name="_ajax_nonce"/> 'heartbeatNonce': 'ffffffffff'"#;
        let out = n().body(0, s, w());
        assert!(!out.contains("0123456789"), "{out}");
        for x in [
            "abcdef0123",
            "aaaaaaaaaa",
            "bbbbbbbbbb",
            "cccccccccc",
            "dddddddddd",
            "eeeeeeeeee",
            "ffffffffff",
        ] {
            assert!(!out.contains(x), "{x} in {out}");
        }
        assert_eq!(n().body(0, "0123abcdef\n", w()), "{NONCE}");
        assert_eq!(
            n().body(
                0,
                "onclick='imageEdit.open( 11, \"5987960452\" )' x=\"1234567890\"",
                w()
            ),
            "onclick='imageEdit.open( 11, \"{NONCE}\" )' x=\"1234567890\""
        );
    }

    #[test]
    fn times() {
        let now = chrono::Utc::now();
        let s = format!(
            "{} {} {} {} {} {} {} old: 2024-01-02 09:00:00 1600000000 20240102T09:00:00",
            now.timestamp(),
            now.format("%Y-%m-%d %H:%M:%S"),
            now.format("%a, %d %b %Y %H:%M:%S GMT"),
            now.format("%a, %d %b %Y %H:%M:%S"),
            now.format("%A, %d-%b-%y %H:%M:%S UTC"),
            now.format("%Y%m%dT%H:%M:%S"),
            now.format("%B %-d, %Y %-I:%M %P")
        );
        let out = n().body(0, &s, w());
        assert_eq!(
            out,
            "{NOW_TS} {NOW_DT} {NOW_HTTPDATE} {NOW_HTTPDATE} {NOW_HTTPDATE} {NOW_DT} {NOW_HUMAN} old: 2024-01-02 09:00:00 1600000000 20240102T09:00:00"
        );
    }

    #[test]
    fn expires_header() {
        let now = chrono::Utc::now();
        let w = w();
        let a = (now + chrono::Duration::seconds(600))
            .format("%a, %d %b %Y %H:%M:%S")
            .to_string();
        let b = (now + chrono::Duration::seconds(601))
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        assert_eq!(n().header(0, "expires", &a, w), "{NOW+10m}");
        assert_eq!(n().header(1, "expires", &b, w), "{NOW+10m}");
        let old = "Wed, 11 Jan 1984 05:00:00 GMT";
        assert_eq!(n().header(0, "expires", old, w), old);
        assert_eq!(
            n().body(
                0,
                "<th scope=\"row\">Opcode cache hit rate</th>\n<td>99.99%</td>",
                w
            ),
            "<th scope=\"row\">Opcode cache hit rate</th>\n<td>{OPCACHE}</td>"
        );
    }

    #[test]
    fn cookies() {
        let w = w();
        let c = n().header(
            0,
            "set-cookie",
            "wordpress_logged_in_abc=admin%7C123%7Cxyz; path=/; HttpOnly",
            w,
        );
        assert_eq!(c, "wordpress_logged_in_abc={V}; path=/; HttpOnly");
        let c = n().header(
            0,
            "set-cookie",
            "wp-postpass_x=%20; expires=Mon, 08-Dec-2025 10:00:00 GMT; Max-Age=0; path=/",
            w,
        );
        assert_eq!(
            c,
            "wp-postpass_x=%20; expires={PAST}; Max-Age={PAST}; path=/"
        );
    }

    #[test]
    fn random_values() {
        let w = w();
        let now = chrono::Utc::now().timestamp();
        let uniq = format!("{:08x}{:05x}", now, 12345);
        let s = format!(
            r#"{{"changeset":{{"uuid":"dc0e8d5c-1f0a-4b7e-9d3c-0123456789ab"}}}} data-wp-key="{uniq}" <input type="hidden" id="_inline_edit" name="_inline_edit" value="0a1b2c3d4e" /> imageEdit.open( 6, "1a2b3c4d5e" ) <a href="mailto:a&#100;&#064;b.c">x</a> aria-controls="wp-embed-share-tab-html-1-1090458724" overdue by 43 seconds <input type="hidden" id="ss" name="ss" value="43" /> "nonces":{{"update":"abcdef0123"}} footnote 5a1b2c3d-0000-4000-8000-000000000001 &#038;"#
        );
        let out = n().body(0, &s, w);
        assert_eq!(
            out,
            r#"{"changeset":{"uuid":"{UUID}"}} data-wp-key="{UNIQID}" <input type="hidden" id="_inline_edit" name="_inline_edit" value="{NONCE}" /> imageEdit.open( 6, "{NONCE}" ) <a href="mailto:ad@b.c">x</a> aria-controls="wp-embed-share-tab-html-1-{RAND}" overdue by {N} seconds <input type="hidden" id="ss" name="ss" value="{T}" /> "nonces":{"update":"{NONCE}"} footnote 5a1b2c3d-0000-4000-8000-000000000001 &#038;"#
        );
    }

    #[test]
    fn entities_and_hashes() {
        let w = w();
        // Entity runs that are not e-mail addresses are not decoded.
        assert_eq!(n().body(0, "a&#45;b &#65;BC", w), "a&#45;b &#65;BC");
        assert_eq!(n().body(0, "x&#64;example&#46;org", w), "x@example.org");
        assert_eq!(
            n().body(
                0,
                "?unapproved=7&moderation-hash=0123456789abcdef0123456789abcdef#comment-7",
                w
            ),
            "?unapproved=7&moderation-hash={HASH}#comment-7"
        );
    }

    #[test]
    fn embed_secret_and_custom() {
        let mut nn = n();
        nn.add_rule("foo\\d+=>foo#").unwrap();
        let out = nn.body(
            0,
            r#"<iframe src="x/embed/#?secret=AbCdEf1234" data-secret="AbCdEf1234"></iframe> foo12"#,
            w(),
        );
        assert_eq!(
            out,
            r#"<iframe src="x/embed/#?secret={SECRET}" data-secret="{SECRET}"></iframe> foo#"#
        );
    }
}
