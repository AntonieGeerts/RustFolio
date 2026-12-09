//! `wp_mail()` (wp-includes/pluggable.php) with a PHPMailer-compatible message builder and
//! configurable transports.
//!
//! Semantics follow WordPress 7.1.5: filters `wp_mail`, `pre_wp_mail`, `wp_mail_from`,
//! `wp_mail_from_name`, `wp_mail_content_type`, `wp_mail_charset`, `wp_mail_embed_args`;
//! actions `phpmailer_init` (receives the mailer state as an object whose changes are
//! applied), `wp_mail_succeeded`, `wp_mail_failed` (a `WP_Error` value). Header parsing
//! handles `From`, `Content-Type` (charset / boundary), `Cc`, `Bcc`, `Reply-To` and custom
//! headers exactly like core.
//!
//! # Transports
//! Chosen at send time:
//! 1. a [`MailTransport`] registry function, if installed (tests, custom integrations);
//! 2. SMTP when `phpmailer_init` set `Mailer = 'smtp'` or the `RUSTFOLIO_SMTP_HOST` constant
//!    is defined (`RUSTFOLIO_SMTP_PORT` (25), `RUSTFOLIO_SMTP_USER`, `RUSTFOLIO_SMTP_PASS`,
//!    `RUSTFOLIO_SMTP_SECURE` = `''|'tls'|'ssl'`);
//! 3. the sendmail binary (`RUSTFOLIO_SENDMAIL` constant, PHPMailer's `Sendmail` property,
//!    or `/usr/sbin/sendmail`, `/usr/bin/sendmail`, `/usr/lib/sendmail`) like PHP's
//!    `mail()`;
//! 4. otherwise the message is appended to `rustfolio-mail.log` above the web root (or the
//!    `RUSTFOLIO_MAIL_LOG` path, see [`mail_log_path`]) and the send fails
//!    with PHPMailer's "Could not instantiate mail function." (`wp_mail_failed` fires), the
//!    same outcome as PHP's `mail()` on a host without sendmail.
//!
//! [`install_mailer`] makes this `wp_mail()` the implementation behind rf-auth's
//! `Mailer` registry (used by `retrieve_password()`).

use crate::util::{__, get_bloginfo, network_home_url};
use base64::Engine as _;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, do_action_ref};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

/// A fully prepared message (the PHPMailer state at `send()` time).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutgoingMail {
    pub from: String,
    pub from_name: String,
    /// Envelope sender (`Sender`).
    pub sender: String,
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    pub bcc: Vec<(String, String)>,
    pub reply_to: Vec<(String, String)>,
    pub subject: String,
    pub body: String,
    pub alt_body: String,
    pub content_type: String,
    pub charset: String,
    /// `(name, value)` custom headers.
    pub headers: Vec<(String, String)>,
    /// `(path, name)` attachments.
    pub attachments: Vec<(String, String)>,
    /// Embedded images: `(path, cid, name, type)`.
    pub embeds: Vec<(String, String, String, String)>,
    /// `Mailer`: `mail`, `smtp` or `sendmail`.
    pub mailer: String,
    pub smtp: SmtpSettings,
    /// `Sendmail` (path to the binary).
    pub sendmail: String,
    /// The RFC 5322 message as built for sending.
    pub raw: String,
}

/// PHPMailer SMTP settings (`Host`, `Port`, `SMTPAuth`, `Username`, `Password`, `SMTPSecure`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub auth: bool,
    pub username: String,
    pub password: String,
    pub secure: String,
}

/// A custom transport: `Ok(())` = sent; `Err(message)` = failure message for `wp_mail_failed`.
pub type TransportFn = Arc<dyn Fn(&Ctx, &OutgoingMail) -> Result<(), String> + Send + Sync>;

/// Boot registry: an optional transport overriding SMTP/sendmail/log delivery.
#[derive(Default, Clone)]
pub struct MailTransport {
    pub send: Option<TransportFn>,
}

impl MailTransport {
    /// Install a transport.
    pub fn set(&mut self, f: impl Fn(&Ctx, &OutgoingMail) -> Result<(), String> + Send + Sync + 'static) {
        self.send = Some(Arc::new(f));
    }
}

/// Install this crate's `wp_mail()` into rf-auth's [`rf_auth::reset::Mailer`] registry.
pub fn install_mailer(b: &mut rf_core::AppBuilder) {
    b.registry::<rf_auth::reset::Mailer>().set(|ctx, m| {
        let headers = Value::Array(m.headers.iter().map(|h| json!(h)).collect());
        let attachments = Value::Array(m.attachments.iter().map(|h| json!(h)).collect());
        wp_mail(ctx, &json!(m.to), &m.subject, &m.message, &headers, &attachments)
    });
}

/// `wp_mail( $to, $subject, $message )` with no headers/attachments.
pub fn wp_mail_simple(ctx: &Ctx, to: &str, subject: &str, message: &str, headers: &str) -> bool {
    wp_mail(ctx, &json!(to), subject, message, &json!(headers), &json!([]))
}

fn explode_lines(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        other => to_php_string(other).replace("\r\n", "\n").split('\n').map(|s| json!(s)).collect(),
    }
}

fn split_list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        other => to_php_string(other).split(',').map(str::to_string).collect(),
    }
}

/// PHP `trim()` default character set.
fn ptrim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `wp_mail( $to, $subject, $message, $headers, $attachments )`. `to` / `headers` /
/// `attachments` accept PHP's `string|array` forms. Returns whether the message was sent.
pub fn wp_mail(ctx: &Ctx, to: &Value, subject: &str, message: &str, headers: &Value, attachments: &Value) -> bool {
    wp_mail_embeds(ctx, to, subject, message, headers, attachments, &json!([]))
}

/// `wp_mail()` with the 7.0 `$embeds` argument.
pub fn wp_mail_embeds(
    ctx: &Ctx,
    to: &Value,
    subject: &str,
    message: &str,
    headers: &Value,
    attachments: &Value,
    embeds: &Value,
) -> bool {
    let atts = json!({
        "to": to, "subject": subject, "message": message,
        "headers": headers, "attachments": attachments, "embeds": embeds,
    });
    let atts = apply_filters(ctx, "wp_mail", atts, &[]);
    let pre = apply_filters(ctx, "pre_wp_mail", Value::Null, std::slice::from_ref(&atts));
    if !pre.is_null() {
        return truthy(&pre);
    }
    let get = |k: &str, d: &Value| match atts.get(k) {
        Some(v) if !v.is_null() => v.clone(),
        _ => d.clone(),
    };
    let to_v = get("to", to);
    let to_list: Vec<String> = split_list(&to_v);
    let subject = to_php_string(&get("subject", &json!(subject)));
    let message = to_php_string(&get("message", &json!(message)));
    let headers_v = get("headers", headers);
    let attachments_v = get("attachments", attachments);
    let attachments_list: Vec<(String, Value)> = match &attachments_v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        other => explode_lines(other).into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
    };
    let embeds_v = get("embeds", embeds);
    let embeds_list: Vec<(String, Value)> = match &embeds_v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        other => explode_lines(other).into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
    };

    // Headers.
    let mut cc: Vec<String> = Vec::new();
    let mut bcc: Vec<String> = Vec::new();
    let mut reply_to: Vec<String> = Vec::new();
    let mut custom: Map<String, Value> = Map::new();
    let mut from_name: Option<String> = None;
    let mut from_email: Option<String> = None;
    let mut content_type: Option<String> = None;
    let mut charset: Option<String> = None;
    if truthy(&headers_v) {
        let temp: Vec<String> = match &headers_v {
            Value::Array(a) => a.iter().map(to_php_string).collect(),
            Value::Object(m) => m.values().map(to_php_string).collect(),
            other => to_php_string(other).replace("\r\n", "\n").split('\n').map(str::to_string).collect(),
        };
        for header in temp {
            if !header.contains(':') {
                // `boundary=` lines only matter for raw multipart bodies.
                continue;
            }
            let (name, content) = ptrim(&header).split_once(':').unwrap_or(("", ""));
            let name = ptrim(name).to_string();
            let content = ptrim(content).to_string();
            match name.to_lowercase().as_str() {
                "from" => {
                    if let Some(bracket) = content.find('<') {
                        if bracket > 0 {
                            from_name = Some(ptrim(&content[..bracket].replace('"', "")).to_string());
                        }
                        from_email = Some(ptrim(&content[bracket + 1..].replace('>', "")).to_string());
                    } else if !ptrim(&content).is_empty() {
                        from_email = Some(ptrim(&content).to_string());
                    }
                }
                "content-type" => {
                    if content.contains(';') {
                        let mut parts = content.split(';');
                        let ty = parts.next().unwrap_or("");
                        let charset_content = parts.next().unwrap_or("");
                        let mut ct = ptrim(ty).to_string();
                        if charset_content.to_lowercase().contains("charset=") {
                            charset = Some(ptrim(&charset_content.replace("charset=", "").replace('"', "")).to_string());
                        } else if charset_content.to_lowercase().contains("boundary=") {
                            let boundary = ptrim(
                                &charset_content.replace("BOUNDARY=", "").replace("boundary=", "").replace('"', ""),
                            )
                            .to_string();
                            charset = Some(String::new());
                            if let Some(rest) = ct.strip_prefix("multipart/") {
                                let sub: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
                                if !sub.is_empty() {
                                    ct = format!("multipart/{}; boundary=\"{boundary}\"", sub.to_lowercase());
                                }
                            }
                        }
                        content_type = Some(ct);
                    } else if !ptrim(&content).is_empty() {
                        content_type = Some(ptrim(&content).to_string());
                    }
                }
                "cc" => cc.extend(content.split(',').map(str::to_string)),
                "bcc" => bcc.extend(content.split(',').map(str::to_string)),
                "reply-to" => reply_to.extend(content.split(',').map(str::to_string)),
                _ => {
                    custom.insert(ptrim(&name).to_string(), json!(ptrim(&content)));
                }
            }
        }
    }
    let headers_parsed = if truthy(&headers_v) { Value::Object(custom.clone()) } else { json!([]) };

    let mut mail = OutgoingMail { mailer: "mail".into(), ..Default::default() };
    let from_name = from_name.unwrap_or_else(|| "WordPress".to_string());
    let from_email = from_email.unwrap_or_else(|| {
        let mut e = String::from("wordpress@");
        if let Some(host) = rf_formatting::url::wp_parse_url(&network_home_url(ctx, "")).and_then(|p| p.host) {
            e.push_str(host.strip_prefix("www.").unwrap_or(&host));
        }
        e
    });
    let from_email = apply_filters_str(ctx, "wp_mail_from", from_email, &[]);
    let from_name = apply_filters_str(ctx, "wp_mail_from_name", from_name, &[]);
    let fail = |msg: String, code: i64, extra: Value| {
        let mut data = match extra {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        data.insert("phpmailer_exception_code".into(), json!(code));
        let err = rf_core::WpError::with_data("wp_mail_failed", msg, Value::Object(data));
        do_action(ctx, "wp_mail_failed", &[rf_auth::users::wp_error_to_value(&err)]);
        false
    };
    let error_data = json!({"to": to_list, "subject": subject, "message": message, "headers": headers_parsed, "attachments": attachments_v});
    // setFrom()
    {
        let address = ptrim(&from_email).to_string();
        let valid = address.rfind('@').is_some() && rf_formatting::sanitize::is_email(ctx, &address).is_some();
        if !valid {
            return fail(format!("{} (From): {address}", __(ctx, "Invalid address: ")), 0, error_data);
        }
        mail.from = address.clone();
        mail.from_name = ptrim(&from_name.replace(['\r', '\n'], "")).to_string();
        mail.sender = address;
    }
    mail.subject = subject.clone();
    mail.body = message.clone();

    // PHPMailer::addAnAddress(): to/cc/bcc share one `all_recipients` set (an address is
    // added once, to the first list naming it); Reply-To has its own.
    let add = |list: &mut Vec<(String, String)>, seen: &mut Vec<String>, address: &str| {
        let mut name = String::new();
        let mut address = address.to_string();
        if let Some(lt) = address.find('<') {
            // preg_match( '/(.*)<(.+)>/' ): greedy name up to the last '<' followed by '...>'.
            let last_lt = address.rfind('<').unwrap_or(lt);
            if let Some(gt) = address[last_lt + 1..].rfind('>')
                && gt > 0 {
                    name = address[..last_lt].to_string();
                    address = address[last_lt + 1..last_lt + 1 + gt].to_string();
                }
        }
        let address = ptrim(&address).to_string();
        let name = ptrim(&name.replace(['\r', '\n'], "")).to_string();
        if address.rfind('@').is_none() || rf_formatting::sanitize::is_email(ctx, &address).is_none() {
            return;
        }
        let key = address.to_lowercase();
        if seen.contains(&key) {
            return;
        }
        seen.push(key);
        list.push((address, name));
    };
    let mut all_recipients: Vec<String> = Vec::new();
    for a in &to_list {
        add(&mut mail.to, &mut all_recipients, a);
    }
    for a in &cc {
        add(&mut mail.cc, &mut all_recipients, a);
    }
    for a in &bcc {
        add(&mut mail.bcc, &mut all_recipients, a);
    }
    let mut reply_to_seen: Vec<String> = Vec::new();
    for a in &reply_to {
        add(&mut mail.reply_to, &mut reply_to_seen, a);
    }

    let content_type = content_type.unwrap_or_else(|| "text/plain".to_string());
    mail.content_type = apply_filters_str(ctx, "wp_mail_content_type", content_type, &[]);
    let charset = charset.unwrap_or_else(|| get_bloginfo(ctx, "charset", false));
    mail.charset = apply_filters_str(ctx, "wp_mail_charset", charset, &[]);

    for (name, content) in &custom {
        if name == "MIME-Version" || name == "X-Mailer" {
            continue;
        }
        let value = to_php_string(content);
        let n = name.trim();
        let v = value.trim();
        if n.is_empty() || format!("{n}{v}").contains(['\r', '\n']) {
            continue;
        }
        mail.headers.push((n.to_string(), v.to_string()));
    }

    for (filename, attachment) in &attachments_list {
        let path = to_php_string(attachment);
        let name = if filename.parse::<i64>().is_ok() { String::new() } else { filename.clone() };
        if path.is_empty() || !std::path::Path::new(&path).is_file() {
            continue;
        }
        let name = if name.is_empty() {
            std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            name
        };
        mail.attachments.push((path, name));
    }
    for (key, embed) in &embeds_list {
        let path = to_php_string(embed);
        let base = std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let args = apply_filters(
            ctx,
            "wp_mail_embed_args",
            json!({"path": path, "cid": key, "name": base, "encoding": "base64", "type": "", "disposition": "inline"}),
            &[],
        );
        let g = |k: &str| args.get(k).map(to_php_string).unwrap_or_default();
        if g("path").is_empty() || !std::path::Path::new(&g("path")).is_file() {
            continue;
        }
        mail.embeds.push((g("path"), g("cid"), g("name"), g("type")));
    }

    // Configured transport defaults (before phpmailer_init so plugins can override).
    let cfg = ctx.cfg();
    if let Some(host) = cfg.constant("RUSTFOLIO_SMTP_HOST") {
        mail.mailer = "smtp".into();
        mail.smtp.host = host.to_string();
        mail.smtp.port = cfg.constant("RUSTFOLIO_SMTP_PORT").and_then(|p| p.parse().ok()).unwrap_or(25);
        mail.smtp.username = cfg.constant("RUSTFOLIO_SMTP_USER").unwrap_or("").to_string();
        mail.smtp.password = cfg.constant("RUSTFOLIO_SMTP_PASS").unwrap_or("").to_string();
        mail.smtp.auth = !mail.smtp.username.is_empty();
        mail.smtp.secure = cfg.constant("RUSTFOLIO_SMTP_SECURE").unwrap_or("").to_string();
    }
    mail.sendmail = cfg.constant("RUSTFOLIO_SENDMAIL").unwrap_or("/usr/sbin/sendmail").to_string();

    // phpmailer_init: expose the mailer state, apply changes.
    let state = mailer_state(&mail);
    let state = do_action_ref(ctx, "phpmailer_init", state, &[]);
    apply_mailer_state(&mut mail, &state);

    let mail_data = json!({"to": to_list, "subject": subject, "message": message, "headers": headers_parsed, "attachments": attachments_v, "embeds": embeds_v});
    match send(ctx, &mut mail) {
        Ok(()) => {
            do_action(ctx, "wp_mail_succeeded", &[mail_data]);
            true
        }
        Err((msg, code)) => fail(msg, code, mail_data),
    }
}

fn pairs_value(list: &[(String, String)]) -> Value {
    Value::Array(list.iter().map(|(a, n)| json!([a, n])).collect())
}

fn pairs_from(v: Option<&Value>) -> Option<Vec<(String, String)>> {
    let a = v?.as_array()?;
    Some(
        a.iter()
            .map(|p| match p {
                Value::Array(x) => (
                    x.first().map(to_php_string).unwrap_or_default(),
                    x.get(1).map(to_php_string).unwrap_or_default(),
                ),
                other => (to_php_string(other), String::new()),
            })
            .collect(),
    )
}

/// The `PHPMailer` object passed to `phpmailer_init`, as a value (property names as in PHP).
pub fn mailer_state(m: &OutgoingMail) -> Value {
    json!({
        "From": m.from, "FromName": m.from_name, "Sender": m.sender,
        "Subject": m.subject, "Body": m.body, "AltBody": m.alt_body,
        "ContentType": m.content_type, "CharSet": m.charset, "Encoding": "8bit",
        "Mailer": m.mailer, "Sendmail": m.sendmail,
        "Host": m.smtp.host, "Port": m.smtp.port, "SMTPAuth": m.smtp.auth,
        "Username": m.smtp.username, "Password": m.smtp.password, "SMTPSecure": m.smtp.secure,
        "to": pairs_value(&m.to), "cc": pairs_value(&m.cc), "bcc": pairs_value(&m.bcc),
        "ReplyTo": pairs_value(&m.reply_to),
        "CustomHeader": pairs_value(&m.headers),
    })
}

fn apply_mailer_state(m: &mut OutgoingMail, v: &Value) {
    let s = |k: &str| v.get(k).map(to_php_string);
    if let Some(x) = s("From") {
        m.from = x;
    }
    if let Some(x) = s("FromName") {
        m.from_name = x;
    }
    if let Some(x) = s("Sender") {
        m.sender = x;
    }
    if let Some(x) = s("Subject") {
        m.subject = x;
    }
    if let Some(x) = s("Body") {
        m.body = x;
    }
    if let Some(x) = s("AltBody") {
        m.alt_body = x;
    }
    if let Some(x) = s("ContentType") {
        m.content_type = x;
    }
    if let Some(x) = s("CharSet") {
        m.charset = x;
    }
    if let Some(x) = s("Mailer") {
        m.mailer = x;
    }
    if let Some(x) = s("Sendmail") {
        m.sendmail = x;
    }
    if let Some(x) = s("Host") {
        m.smtp.host = x;
    }
    if let Some(p) = v.get("Port") {
        m.smtp.port = rf_core::php::value_intval(p).clamp(0, 65535) as u16;
    }
    if let Some(a) = v.get("SMTPAuth") {
        m.smtp.auth = truthy(a);
    }
    if let Some(x) = s("Username") {
        m.smtp.username = x;
    }
    if let Some(x) = s("Password") {
        m.smtp.password = x;
    }
    if let Some(x) = s("SMTPSecure") {
        m.smtp.secure = x;
    }
    if let Some(x) = pairs_from(v.get("to")) {
        m.to = x;
    }
    if let Some(x) = pairs_from(v.get("cc")) {
        m.cc = x;
    }
    if let Some(x) = pairs_from(v.get("bcc")) {
        m.bcc = x;
    }
    if let Some(x) = pairs_from(v.get("ReplyTo")) {
        m.reply_to = x;
    }
    if let Some(x) = pairs_from(v.get("CustomHeader")) {
        m.headers = x;
    }
}

/// PHPMailer `send()`: validation, MIME build, transport. `Err((message, code))`.
fn send(ctx: &Ctx, m: &mut OutgoingMail) -> Result<(), (String, i64)> {
    if m.to.len() + m.cc.len() + m.bcc.len() < 1 {
        return Err((__(ctx, "You must provide at least one recipient email address."), 2));
    }
    if m.body.is_empty() {
        return Err((__(ctx, "Message body empty"), 2));
    }
    m.subject = m.subject.trim().to_string();
    m.raw = build_message(ctx, m);
    if let Some(t) = ctx.reg::<MailTransport>().and_then(|t| t.send.clone()) {
        return t(ctx, m).map_err(|e| (e, 2));
    }
    match m.mailer.as_str() {
        "smtp" => send_smtp(m).map_err(|e| (e, 2)),
        _ => {
            let candidates = [m.sendmail.as_str(), "/usr/sbin/sendmail", "/usr/bin/sendmail", "/usr/lib/sendmail"];
            let bin = candidates.iter().find(|p| !p.is_empty() && std::path::Path::new(p.split_whitespace().next().unwrap_or("")).is_file());
            match bin {
                Some(b) => send_sendmail(m, b.split_whitespace().next().unwrap_or(b)).map_err(|e| (e, 2)),
                None => {
                    log_to_file(ctx, m);
                    Err((__(ctx, "Could not instantiate mail function."), 2))
                }
            }
        }
    }
}

fn envelope(m: &OutgoingMail) -> Result<lettre::address::Envelope, String> {
    let from = if m.sender.is_empty() { &m.from } else { &m.sender };
    let from: Option<lettre::Address> = from.parse().ok();
    let to: Vec<lettre::Address> =
        m.to.iter().chain(m.cc.iter()).chain(m.bcc.iter()).filter_map(|(a, _)| a.parse().ok()).collect();
    lettre::address::Envelope::new(from, to).map_err(|e| e.to_string())
}

fn send_smtp(m: &OutgoingMail) -> Result<(), String> {
    use lettre::Transport;
    use lettre::transport::smtp::SmtpTransport;
    use lettre::transport::smtp::authentication::Credentials;
    let env = envelope(m)?;
    let port = if m.smtp.port == 0 { 25 } else { m.smtp.port };
    let builder = match m.smtp.secure.as_str() {
        "ssl" => SmtpTransport::relay(&m.smtp.host).map_err(|e| e.to_string())?.port(port),
        "tls" => SmtpTransport::starttls_relay(&m.smtp.host).map_err(|e| e.to_string())?.port(port),
        _ => SmtpTransport::builder_dangerous(&m.smtp.host).port(port),
    };
    let builder = if m.smtp.auth {
        builder.credentials(Credentials::new(m.smtp.username.clone(), m.smtp.password.clone()))
    } else {
        builder
    };
    let t = builder.timeout(Some(std::time::Duration::from_secs(300))).build();
    t.send_raw(&env, m.raw.as_bytes()).map(|_| ()).map_err(|e| format!("SMTP Error: {e}"))
}

fn send_sendmail(m: &OutgoingMail, bin: &str) -> Result<(), String> {
    use lettre::Transport;
    let env = envelope(m)?;
    let t = lettre::SendmailTransport::new_with_command(bin);
    t.send_raw(&env, m.raw.as_bytes()).map_err(|e| format!("Could not execute: {bin} ({e})"))
}

/// Where undeliverable messages are logged: the `RUSTFOLIO_MAIL_LOG` constant (absolute
/// path, or relative to `wp-content/`), default `rustfolio-mail.log` in the directory
/// *above* the web root (next to where WordPress also accepts `wp-config.php`).
///
/// The log contains password-reset links, so by default it is kept out of the web root
/// (a front web server that serves `wp-content/` statically would expose it) and created
/// with mode 0600 (roadmap quick win 14, security audit F10). A web root without a parent
/// directory falls back to `wp-content/rustfolio-mail.log`.
pub fn mail_log_path(ctx: &Ctx) -> std::path::PathBuf {
    match ctx.cfg().constant("RUSTFOLIO_MAIL_LOG").filter(|p| !p.is_empty()) {
        Some(p) => ctx.cfg().content_dir().join(p),
        None => default_mail_log_path(&ctx.cfg().web_root, &ctx.cfg().content_dir()),
    }
}

/// The default of [`mail_log_path`]: `<web root>/../rustfolio-mail.log`.
pub fn default_mail_log_path(web_root: &std::path::Path, content_dir: &std::path::Path) -> std::path::PathBuf {
    let root = web_root.canonicalize().unwrap_or_else(|_| web_root.to_path_buf());
    match root.parent() {
        Some(parent) if parent != root => parent.join("rustfolio-mail.log"),
        _ => content_dir.join("rustfolio-mail.log"),
    }
}

/// Append an undeliverable message to [`mail_log_path`].
fn log_to_file(ctx: &Ctx, m: &OutgoingMail) {
    use std::io::Write as _;
    let path = mail_log_path(ctx);
    let entry = format!("==== {} ====\n{}\n\n", chrono::Utc::now().to_rfc2822(), m.raw);
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(&path) {
        Ok(mut f) => {
            let _ = f.write_all(entry.as_bytes());
        }
        Err(e) => tracing::warn!("wp_mail: cannot write {}: {e}", path.display()),
    }
}

// ---------------------------------------------------------------------------------------
// MIME building (PHPMailer createHeader()/createBody() equivalent).
// ---------------------------------------------------------------------------------------

/// PHPMailer `has8bitChars()`.
fn has_8bit(s: &str) -> bool {
    s.bytes().any(|b| b >= 0x80)
}

/// PHPMailer `encodeHeader( $str, 'phrase' | 'text' )`.
pub fn encode_header(s: &str, phrase: bool, charset: &str) -> String {
    if !has_8bit(s) {
        if phrase {
            let special = s.bytes().any(|b| !(b.is_ascii_alphanumeric() || b"!#$%&'*+/=?^_`{|}~ -".contains(&b)));
            if !special {
                return s.to_string();
            }
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '\\' | '"' => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if (c as u32) < 32 || c as u32 == 127 => {
                        out.push_str(&format!("\\{:03o}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
            return out;
        }
        return s.to_string();
    }
    // Base64 encoded-words, max 75 chars each (split on char boundaries).
    let prefix = format!("=?{charset}?B?");
    let max_raw = ((75 - prefix.len() - 2) / 4) * 3;
    let mut words = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if cur.len() + c.len_utf8() > max_raw {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
        .iter()
        .map(|w| format!("{prefix}{}?=", base64::engine::general_purpose::STANDARD.encode(w.as_bytes())))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

fn addr_format(a: &(String, String), charset: &str) -> String {
    if a.1.is_empty() {
        a.0.clone()
    } else {
        format!("{} <{}>", encode_header(&a.1, true, charset), a.0)
    }
}

fn addr_list(list: &[(String, String)], charset: &str) -> String {
    list.iter().map(|a| addr_format(a, charset)).collect::<Vec<_>>().join(", ")
}

fn needs_qp(body: &str) -> bool {
    body.split('\n').any(|l| l.len() > 998)
}

/// Quoted-printable encoding (RFC 2045, soft line breaks at 76).
pub fn quoted_printable(s: &str) -> String {
    let mut out = String::new();
    for (i, line) in s.replace("\r\n", "\n").split('\n').enumerate() {
        if i > 0 {
            out.push_str("\r\n");
        }
        let mut cur = 0usize;
        let bytes = line.as_bytes();
        for (j, &b) in bytes.iter().enumerate() {
            let last = j + 1 == bytes.len();
            let enc = if (b == b' ' || b == b'\t') && last {
                format!("={b:02X}")
            } else if b == b'=' || !(32..=126).contains(&b) && b != b'\t' {
                format!("={b:02X}")
            } else {
                (b as char).to_string()
            };
            if cur + enc.len() > 75 {
                out.push_str("=\r\n");
                cur = 0;
            }
            out.push_str(&enc);
            cur += enc.len();
        }
    }
    out
}

fn b64_wrapped(data: &[u8]) -> String {
    let s = base64::engine::general_purpose::STANDARD.encode(data);
    let mut out = String::new();
    for (i, ch) in s.as_bytes().chunks(76).enumerate() {
        if i > 0 {
            out.push_str("\r\n");
        }
        out.push_str(std::str::from_utf8(ch).unwrap_or(""));
    }
    out
}

fn boundary(n: u32) -> String {
    use rand::Rng;
    let r: u64 = rand::thread_rng().r#gen();
    format!("b{n}_{r:016x}")
}

fn text_part(content_type: &str, charset: &str, body: &str) -> (String, String) {
    let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
    if needs_qp(&body) {
        (format!("Content-Type: {content_type}; charset={charset}\r\nContent-Transfer-Encoding: quoted-printable"), quoted_printable(&body))
    } else {
        (format!("Content-Type: {content_type}; charset={charset}\r\nContent-Transfer-Encoding: 8bit"), body)
    }
}

/// Build the RFC 5322 message (headers + body, CRLF line endings).
pub fn build_message(ctx: &Ctx, m: &OutgoingMail) -> String {
    let cs = if m.charset.is_empty() { "UTF-8" } else { m.charset.as_str() };
    let mut h: Vec<String> = Vec::new();
    h.push(format!("Date: {}", chrono::Local::now().format("%a, %d %b %Y %H:%M:%S %z")));
    if !m.to.is_empty() {
        h.push(format!("To: {}", addr_list(&m.to, cs)));
    } else if m.cc.is_empty() {
        h.push("To: undisclosed-recipients:;".into());
    }
    h.push(format!("From: {}", addr_format(&(m.from.clone(), m.from_name.clone()), cs)));
    if !m.cc.is_empty() {
        h.push(format!("Cc: {}", addr_list(&m.cc, cs)));
    }
    if !m.reply_to.is_empty() {
        h.push(format!("Reply-To: {}", addr_list(&m.reply_to, cs)));
    }
    h.push(format!("Subject: {}", encode_header(&m.subject, false, cs)));
    let host = rf_formatting::url::wp_parse_url(&rf_core::links::home_url(ctx, ""))
        .and_then(|p| p.host)
        .unwrap_or_else(|| "localhost.localdomain".into());
    let uniq: u64 = rand::Rng::r#gen(&mut rand::thread_rng());
    h.push(format!("Message-ID: <{uniq:016x}@{host}>"));
    if rf_auth::branding::enabled(ctx) {
        h.push(format!("X-Mailer: {} ({})", rf_auth::branding::product_version(), rf_auth::branding::PROJECT_URL));
    } else {
        h.push("X-Mailer: PHPMailer 7.1.1 (https://github.com/PHPMailer/PHPMailer)".into());
    }
    for (n, v) in &m.headers {
        h.push(format!("{n}: {}", encode_header(v, false, cs)));
    }
    h.push("MIME-Version: 1.0".into());

    let is_html = m.content_type == "text/html";
    let has_alt = !m.alt_body.is_empty();
    let main_body: (String, String) = if has_alt {
        let b = boundary(1);
        let (h1, b1) = text_part("text/plain", cs, &m.alt_body);
        let (h2, b2) = text_part(if is_html { "text/html" } else { &m.content_type }, cs, &m.body);
        (
            format!("Content-Type: multipart/alternative;\r\n boundary=\"{b}\""),
            format!("--{b}\r\n{h1}\r\n\r\n{b1}\r\n\r\n--{b}\r\n{h2}\r\n\r\n{b2}\r\n\r\n--{b}--\r\n"),
        )
    } else if m.content_type.starts_with("multipart/") {
        (format!("Content-Type: {}", m.content_type), m.body.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        text_part(&m.content_type, cs, &m.body)
    };
    let with_embeds = if m.embeds.is_empty() {
        main_body
    } else {
        let b = boundary(2);
        let mut body = format!("--{b}\r\n{}\r\n\r\n{}\r\n", main_body.0, main_body.1);
        for (path, cid, name, ty) in &m.embeds {
            let data = std::fs::read(path).unwrap_or_default();
            let ty = if ty.is_empty() { mime_for(path) } else { ty.clone() };
            body.push_str(&format!(
                "--{b}\r\nContent-Type: {ty}; name=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <{cid}>\r\nContent-Disposition: inline; filename=\"{name}\"\r\n\r\n{}\r\n\r\n",
                b64_wrapped(&data)
            ));
        }
        body.push_str(&format!("--{b}--\r\n"));
        (format!("Content-Type: multipart/related;\r\n boundary=\"{b}\""), body)
    };
    let full = if m.attachments.is_empty() {
        with_embeds
    } else {
        let b = boundary(3);
        let mut body = format!("--{b}\r\n{}\r\n\r\n{}\r\n", with_embeds.0, with_embeds.1);
        for (path, name) in &m.attachments {
            let data = std::fs::read(path).unwrap_or_default();
            let ty = mime_for(path);
            let ename = encode_header(name, false, cs);
            body.push_str(&format!(
                "--{b}\r\nContent-Type: {ty}; name=\"{ename}\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"{ename}\"\r\n\r\n{}\r\n\r\n",
                b64_wrapped(&data)
            ));
        }
        body.push_str(&format!("--{b}--\r\n"));
        (format!("Content-Type: multipart/mixed;\r\n boundary=\"{b}\""), body)
    };
    h.push(full.0);
    format!("{}\r\n\r\n{}", h.join("\r\n"), full.1)
}

fn mime_for(path: &str) -> String {
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Per-request record of the messages handed to a transport (most recent last). Useful
/// for diagnostics and tests.
#[derive(Default, Debug)]
pub struct SentMail(pub Vec<OutgoingMail>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_encoding() {
        assert_eq!(encode_header("WordPress", true, "UTF-8"), "WordPress");
        assert_eq!(encode_header("Doe, John", true, "UTF-8"), "\"Doe, John\"");
        assert_eq!(encode_header("Héllo", false, "UTF-8"), "=?UTF-8?B?SMOpbGxv?=");
    }

    #[test]
    fn mail_log_outside_web_root() {
        let tmp = std::env::temp_dir().join(format!("rf-mail-log-{}", std::process::id()));
        let web = tmp.join("web");
        std::fs::create_dir_all(web.join("wp-content")).unwrap();
        let p = default_mail_log_path(&web, &web.join("wp-content"));
        assert_eq!(p, tmp.canonicalize().unwrap().join("rustfolio-mail.log"));
        assert!(!p.starts_with(web.canonicalize().unwrap()));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn qp() {
        assert_eq!(quoted_printable("a=b é"), "a=3Db =C3=A9");
    }
}
