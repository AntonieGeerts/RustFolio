//! `wp-mail.php` (post by e-mail) with a port of the bundled `POP3` class
//! (`wp-includes/class-pop3.php`).

use crate::util::{__, echo, sprintf};
use rf_core::hooks::{apply_filters_bool, apply_filters_str, do_action};
use rf_core::options::{get_option, get_option_str, get_transient, set_transient};
use rf_core::php::truthy;
use rf_core::{Ctx, Response, RfError, RfResult, Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

/// The POP3 socket: plain TCP, or TLS for `ssl://` / `tls://` server names (PHP's
/// `fsockopen()` transports).
enum Pop3Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Pop3Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Pop3Stream::Plain(s) => s.read(buf),
            Pop3Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Pop3Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Pop3Stream::Plain(s) => s.write(buf),
            Pop3Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Pop3Stream::Plain(s) => s.flush(),
            Pop3Stream::Tls(s) => s.flush(),
        }
    }
}

/// `fsockopen()`'s `$errstr` for a failed name lookup.
fn getaddrinfo_error(host: &str, e: &std::io::Error) -> String {
    // Rust: "failed to lookup address information: Name or service not known".
    let msg = e.to_string();
    let reason = msg.split_once(": ").map(|(_, r)| r.to_string()).unwrap_or(msg);
    format!("php_network_getaddresses: getaddrinfo for {host} failed: {reason}")
}

/// `fsockopen()`'s `($errno, $errstr)` for a failed connect: the OS error number and its
/// `strerror()` text (Rust appends " (os error N)", PHP does not).
fn connect_error(e: &std::io::Error) -> (i32, String) {
    match e.raw_os_error() {
        Some(n) => {
            let msg = std::io::Error::from_raw_os_error(n).to_string();
            let msg = match msg.rfind(" (os error ") {
                Some(i) => msg[..i].to_string(),
                None => msg,
            };
            (n, msg)
        }
        None if e.kind() == std::io::ErrorKind::TimedOut => (110, "Connection timed out".into()),
        None => (0, e.to_string()),
    }
}

/// Split PHP's `fsockopen()` transport prefix: `("ssl://pop.example.com")` →
/// `(true, "pop.example.com")`. `tcp://` and no prefix are plain TCP.
pub fn split_transport(server: &str) -> (bool, &str) {
    let lower = server.to_ascii_lowercase();
    for (prefix, tls) in [("ssl://", true), ("tls://", true), ("tcp://", false)] {
        if lower.starts_with(prefix) {
            return (tls, &server[prefix.len()..]);
        }
    }
    (false, server)
}

fn tls_wrap(host: &str, tcp: TcpStream) -> Result<Pop3Stream, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // An explicit provider: several are compiled into the workspace, so the process default
    // is ambiguous. (`ring::default_provider` is deprecated only for lacking post-quantum
    // key exchange, irrelevant for POP3.)
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let mut stream = rustls::StreamOwned::new(conn, tcp);
    // Complete the handshake now so certificate errors surface as connect errors.
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock).map_err(|e| e.to_string())?;
    }
    Ok(Pop3Stream::Tls(Box::new(stream)))
}

/// `POP3::$BUFFER` — `fgets()` reads at most `BUFFER - 1` bytes per call.
const BUFFER: usize = 512;

/// The bundled `POP3` client. Like `fsockopen()`, a `ssl://` or `tls://` prefix on the server
/// name selects an implicit-TLS connection (e.g. `ssl://pop.example.com` on port 995).
pub struct Pop3 {
    reader: Option<BufReader<Pop3Stream>>,
    /// `$pop3->ERROR`.
    pub error: String,
    /// `$pop3->BANNER`.
    pub banner: String,
    /// `$pop3->TIMEOUT` (seconds).
    pub timeout: u64,
}

impl Default for Pop3 {
    fn default() -> Self {
        Pop3 { reader: None, error: String::new(), banner: String::new(), timeout: 60 }
    }
}

fn strip_clf(s: &str) -> String {
    s.replace(['\r', '\n'], "")
}

fn is_ok(reply: &str) -> bool {
    !reply.is_empty() && reply.to_lowercase().contains("+ok")
}

impl Pop3 {
    /// `new POP3()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// `fgets( $fp, BUFFER )` (raw bytes).
    fn fgets_bytes(&mut self) -> Option<Vec<u8>> {
        let r = self.reader.as_mut()?;
        let mut buf: Vec<u8> = vec![];
        while let Ok(avail) = r.fill_buf() {
            if avail.is_empty() {
                break;
            }
            let room = BUFFER - 1 - buf.len();
            let take = avail.iter().take(room).position(|b| *b == b'\n').map(|p| p + 1).unwrap_or(avail.len().min(room));
            buf.extend_from_slice(&avail[..take]);
            r.consume(take);
            if buf.last() == Some(&b'\n') || buf.len() >= BUFFER - 1 {
                break;
            }
        }
        if buf.is_empty() {
            return None;
        }
        Some(buf)
    }

    /// `fgets( $fp, BUFFER )` as text (protocol replies).
    fn fgets(&mut self) -> Option<String> {
        self.fgets_bytes().map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    fn write(&mut self, s: &str) {
        if let Some(r) = self.reader.as_mut() {
            let _ = r.get_mut().write_all(s.as_bytes());
        }
    }

    /// `connect( $server, $port )`.
    pub fn connect(&mut self, server: &str, port: u16) -> bool {
        let port = if port == 0 { 110 } else { port };
        if server.is_empty() {
            self.error = "POP3 connect: No server specified".into();
            return false;
        }
        let (use_tls, host) = split_transport(server);
        let addr = format!("{host}:{port}");
        let stream = std::net::ToSocketAddrs::to_socket_addrs(&addr)
            .map_err(|e| (0, getaddrinfo_error(host, &e)))
            .and_then(|it| {
                // Like PHP's php_network_connect_socket_to_host: try every resolved
                // address in order (e.g. "localhost" → ::1 then 127.0.0.1) and
                // report the last error if none accepts.
                let mut last = None;
                for a in it {
                    match TcpStream::connect_timeout(&a, Duration::from_secs(self.timeout)) {
                        Ok(s) => return Ok(s),
                        Err(e) => last = Some(connect_error(&e)),
                    }
                }
                Err(last.unwrap_or_else(|| {
                    (0, format!("php_network_getaddresses: getaddrinfo for {host} failed: Name or service not known"))
                }))
            });
        let stream = match stream {
            Ok(s) => s,
            Err((errno, errstr)) => {
                self.error = format!("POP3 connect: Error [{errno}] [{errstr}]");
                return false;
            }
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(self.timeout)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(self.timeout)));
        let stream = if use_tls {
            match tls_wrap(host, stream) {
                Ok(s) => s,
                Err(e) => {
                    self.error = format!("POP3 connect: Error [0] [{e}]");
                    return false;
                }
            }
        } else {
            Pop3Stream::Plain(stream)
        };
        self.reader = Some(BufReader::new(stream));
        let reply = strip_clf(&self.fgets().unwrap_or_default());
        if !is_ok(&reply) {
            self.error = format!("POP3 connect: Error [{reply}]");
            self.reader = None;
            return false;
        }
        self.banner = parse_banner(&reply);
        true
    }

    /// `send_cmd( $cmd )`.
    pub fn send_cmd(&mut self, cmd: &str) -> Option<String> {
        if self.reader.is_none() {
            self.error = "POP3 send_cmd: No connection to server".into();
            return None;
        }
        if cmd.is_empty() {
            self.error = "POP3 send_cmd: Empty command string".into();
            return Some(String::new());
        }
        self.write(&format!("{cmd}\r\n"));
        Some(strip_clf(&self.fgets().unwrap_or_default()))
    }

    /// `user( $user )`.
    pub fn user(&mut self, user: &str) -> bool {
        if user.is_empty() || user == "0" {
            self.error = "POP3 user: no login ID submitted".into();
            return false;
        }
        if self.reader.is_none() {
            self.error = "POP3 user: connection not established".into();
            return false;
        }
        let reply = self.send_cmd(&format!("USER {user}")).unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 user: Error [{reply}]");
            return false;
        }
        true
    }

    /// `pass( $pass )`: the message count, or `None` (PHP `false`).
    pub fn pass(&mut self, pass: &str) -> Option<i64> {
        if pass.is_empty() || pass == "0" {
            self.error = "POP3 pass: No password submitted".into();
            return None;
        }
        if self.reader.is_none() {
            self.error = "POP3 pass: connection not established".into();
            return None;
        }
        let reply = self.send_cmd(&format!("PASS {pass}")).unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 pass: Authentication failed [{reply}]");
            self.quit();
            return None;
        }
        Some(self.last())
    }

    /// `last( 'count' )`: -1 on error.
    pub fn last(&mut self) -> i64 {
        if self.reader.is_none() {
            self.error = "POP3 last: No connection to server".into();
            return -1;
        }
        let reply = self.send_cmd("STAT").unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 last: Error [{reply}]");
            return -1;
        }
        reply.split_whitespace().nth(1).map(rf_core::php::intval).unwrap_or(0)
    }

    /// `get( $msgNum )`: the message lines (with their line endings), `None` on error.
    pub fn get(&mut self, num: i64) -> Option<Vec<String>> {
        self.get_bytes(num).map(|lines| lines.iter().map(|l| String::from_utf8_lossy(l).into_owned()).collect())
    }

    /// `get( $msgNum )` keeping the raw bytes of each line (PHP strings are byte strings;
    /// the message body is converted from its charset later).
    pub fn get_bytes(&mut self, num: i64) -> Option<Vec<Vec<u8>>> {
        if self.reader.is_none() {
            self.error = "POP3 get: No connection to server".into();
            return None;
        }
        let reply = self.send_cmd(&format!("RETR {num}")).unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 get: Error [{reply}]");
            return None;
        }
        let mut lines: Vec<Vec<u8>> = vec![];
        let mut line = self.fgets_bytes().unwrap_or_default();
        while !line.starts_with(b".\r\n") {
            if line.first() == Some(&b'.') {
                line.remove(0);
            }
            lines.push(line);
            line = self.fgets_bytes().unwrap_or_default();
            if line.is_empty() || line == b"0" {
                break;
            }
        }
        Some(lines)
    }

    /// `delete( $msgNum )`.
    pub fn delete(&mut self, num: i64) -> bool {
        if self.reader.is_none() {
            self.error = "POP3 delete: No connection to server".into();
            return false;
        }
        if num == 0 {
            self.error = "POP3 delete: No msg number submitted".into();
            return false;
        }
        let reply = self.send_cmd(&format!("DELE {num}")).unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 delete: Command failed [{reply}]");
            return false;
        }
        true
    }

    /// `reset()` (also quits).
    pub fn reset(&mut self) -> bool {
        if self.reader.is_none() {
            self.error = "POP3 reset: No connection to server".into();
            return false;
        }
        let reply = self.send_cmd("RSET").unwrap_or_default();
        if !is_ok(&reply) {
            self.error = format!("POP3 reset: Error [{reply}]");
            tracing::error!("POP3 reset: ERROR [{reply}]");
        }
        self.quit();
        true
    }

    /// `quit()`.
    pub fn quit(&mut self) -> bool {
        if self.reader.is_none() {
            self.error = "POP3 quit: connection does not exist".into();
            return false;
        }
        self.write("QUIT\r\n");
        let _ = self.fgets();
        self.reader = None;
        true
    }
}

/// `POP3::parse_banner()`: the `<...>` part of the greeting.
fn parse_banner(server_text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in server_text.chars() {
        if c == '<' {
            inside = true;
        }
        if inside {
            out.push(c);
        }
        if c == '>' {
            inside = false;
        }
    }
    strip_clf(&out)
}

/// PHP `strip_tags( $s, $allowed )` with an allow-list like `'<img><p><br>'`.
fn strip_tags_allowed(s: &str, allowed: &[&str]) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            if s[i..].starts_with("<!--") {
                match s[i + 4..].find("-->") {
                    Some(e) => i = i + 4 + e + 3,
                    None => i = b.len(),
                }
                continue;
            }
            let end = s[i..].find('>').map(|e| i + e + 1).unwrap_or(b.len());
            let tag = &s[i..end];
            let name: String = tag
                .trim_start_matches('<')
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_lowercase();
            if !name.is_empty() && allowed.contains(&name.as_str()) {
                out.push_str(tag);
            }
            i = end;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// PHP `quoted_printable_decode()`.
/// PHP `quoted_printable_decode()` (bytes in, bytes out).
fn quoted_printable_decode(b: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(b'?');
                out.push(h);
                i += 3;
                continue;
            }
            // Soft line break: '=' followed by optional whitespace and a newline.
            let mut j = i + 1;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if j < b.len() && b[j] == b'\r' && j + 1 < b.len() && b[j + 1] == b'\n' {
                i = j + 2;
                continue;
            }
            if j < b.len() && (b[j] == b'\n' || b[j] == b'\r') {
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Bytes as a "binary string": one `char` (U+0000–U+00FF) per byte.
fn bin_from_bytes(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Inverse of [`bin_from_bytes`].
fn bin_to_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| (c as u32).min(0xFF) as u8).collect()
}

/// PHP `trim()` on bytes.
fn php_trim_bytes(b: &[u8]) -> &[u8] {
    let ws = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0B);
    let start = b.iter().position(|c| !ws(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !ws(c)).map(|p| p + 1).unwrap_or(start);
    &b[start..end.max(start)]
}

/// PHP `iconv( $charset, 'UTF-8', $bytes )`: `None` for an unknown charset or an illegal
/// sequence (PHP's `false`). Charset names are matched like glibc (case, quotes and
/// punctuation ignored); UTF-8, US-ASCII and ISO-8859-1 are exact, other charsets use the
/// WHATWG decoders of `encoding_rs`.
pub fn iconv_to_utf8(charset: &str, bytes: &[u8]) -> Option<String> {
    let norm: String = charset.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    match norm.as_str() {
        "utf8" => String::from_utf8(bytes.to_vec()).ok(),
        "usascii" | "ascii" | "ansix341968" | "us" => bytes.is_ascii().then(|| String::from_utf8_lossy(bytes).into_owned()),
        "iso88591" | "latin1" | "l1" | "iso885911987" | "cp819" | "ibm819" => Some(bin_from_bytes(bytes)),
        _ => {
            let label = charset.trim().trim_matches(|c| c == '"' || c == '\'');
            let enc = encoding_rs::Encoding::for_label(label.as_bytes())?;
            enc.decode_without_bom_handling_and_without_replacement(bytes).map(|c| c.into_owned())
        }
    }
}

/// Parses one RFC 2047 encoded word at the start of `s`: `None` when `s` does not have the
/// `=?charset?X?text?=` shape, `Some((len, None))` when it cannot be decoded.
fn parse_encoded_word(s: &[u8]) -> Option<(usize, Option<String>)> {
    let rest = s.strip_prefix(b"=?")?;
    let q1 = rest.iter().position(|&c| c == b'?')?;
    let charset = std::str::from_utf8(&rest[..q1]).ok()?;
    let enc = *rest.get(q1 + 1)?;
    if rest.get(q1 + 2) != Some(&b'?') || !matches!(enc, b'B' | b'b' | b'Q' | b'q') {
        return None;
    }
    let text_start = q1 + 3;
    let end = rest[text_start..].windows(2).position(|w| w == b"?=")?;
    let text = &rest[text_start..text_start + end];
    let len = 2 + text_start + end + 2;
    let decoded: Option<Vec<u8>> = if enc.eq_ignore_ascii_case(&b'b') {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(text).ok()
    } else {
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        let mut ok = true;
        while i < text.len() {
            match text[i] {
                b'_' => out.push(b' '),
                b'=' => {
                    let h = text.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                    match h {
                        Some(v) => {
                            out.push(v);
                            i += 2;
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                c => out.push(c),
            }
            i += 1;
        }
        ok.then_some(out)
    };
    let charset = charset.split('*').next().unwrap_or(charset);
    Some((len, decoded.and_then(|b| iconv_to_utf8(charset, &b))))
}

/// PHP `iconv_mime_decode( $s, ICONV_MIME_DECODE_CONTINUE_ON_ERROR, 'UTF-8' )` for one
/// header value: encoded words are decoded (whitespace between two of them is dropped),
/// undecodable words are kept verbatim and raw 8-bit bytes are skipped.
pub fn iconv_mime_decode(input: &[u8]) -> String {
    let mut out = String::new();
    let mut pending_ws = String::new();
    let mut after_word = false;
    let mut i = 0;
    while i < input.len() {
        let c = input[i];
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            pending_ws.push(c as char);
            i += 1;
            continue;
        }
        if input[i..].starts_with(b"=?")
            && let Some((len, decoded)) = parse_encoded_word(&input[i..]) {
                if !after_word {
                    out.push_str(&pending_ws);
                }
                pending_ws.clear();
                match decoded {
                    Some(text) => out.push_str(&text),
                    None => out.push_str(&String::from_utf8_lossy(&input[i..i + len])),
                }
                after_word = true;
                i += len;
                continue;
            }
        out.push_str(&pending_ws);
        pending_ws.clear();
        if c.is_ascii() {
            out.push(c as char);
        }
        after_word = false;
        i += 1;
    }
    out.push_str(&pending_ws);
    out
}

/// `xmlrpc_getposttitle( $content )` (`$post_default_title` is empty).
fn xmlrpc_getposttitle(content: &str) -> String {
    let re = regex::Regex::new(r"(?is)<title>(.+?)</title>").expect("regex");
    re.captures(content).map(|c| c[1].to_string()).unwrap_or_default()
}

/// The `wp-mail.php` handler.
pub fn wp_mail_php(ctx: &Ctx) -> RfResult<Response> {
    let r = wp_mail_inner(ctx).map(|_| Response::new(200));
    crate::util::respond(ctx, r)
}

fn die(ctx: &Ctx, msg: String, title: &str, status: u16) -> RfError {
    rf_auth::wp_die(ctx, msg, title, rf_auth::DieArgs::status(status))
}

fn wp_mail_inner(ctx: &Ctx) -> RfResult<()> {
    if !apply_filters_bool(ctx, "enable_post_by_email_configuration", true, &[]) {
        return Err(die(ctx, __(ctx, "This action has been disabled by the administrator."), "", 403));
    }
    let mailserver_url = get_option_str(ctx, "mailserver_url");
    if mailserver_url.is_empty() || mailserver_url == "0" || mailserver_url == "mail.example.com" {
        return Err(die(ctx, __(ctx, "This action has been disabled by the administrator."), "", 403));
    }
    do_action(ctx, "wp-mail.php", &[]);
    let interval = ctx.cfg().constant("WP_MAIL_INTERVAL").map(rf_core::php::intval).unwrap_or(5 * 60);
    if truthy(&get_transient(ctx, "mailserver_last_checked")) {
        let now = ctx.time();
        return Err(die(
            ctx,
            sprintf(
                &__(ctx, "Email checks are rate limited to once every %s."),
                &[&rf_formatting::text::human_time_diff(ctx, now - interval, Some(now))],
            ),
            &__(ctx, "Slow down, no need to check for new mails so often!"),
            429,
        ));
    }
    set_transient(ctx, "mailserver_last_checked", json!(true), interval)?;
    let gmt_offset: f64 = get_option_str(ctx, "gmt_offset").trim().parse().unwrap_or(0.0);
    let time_difference = (gmt_offset * 3600.0) as i64;
    let phone_delim = "::";

    let mut pop3 = Pop3::new();
    let port = rf_core::php::intval(&get_option_str(ctx, "mailserver_port")).clamp(0, 65535) as u16;
    if !pop3.connect(&mailserver_url, port) || !pop3.user(&get_option_str(ctx, "mailserver_login")) {
        return Err(die(ctx, crate::util::esc_html(ctx, &pop3.error), "", 500));
    }
    let count = match pop3.pass(&get_option_str(ctx, "mailserver_pass")) {
        Some(c) => c,
        None => return Err(die(ctx, crate::util::esc_html(ctx, &pop3.error), "", 500)),
    };
    if count == 0 {
        pop3.quit();
        return Err(die(ctx, __(ctx, "There does not seem to be any new mail."), "", 500));
    }
    ctx.set_current_user_id(0);
    let ct_re = regex::Regex::new(r"(?i)Content-Type: ").expect("regex");
    let cte_re = regex::Regex::new(r"(?i)Content-Transfer-Encoding: ").expect("regex");
    let subj_re = regex::Regex::new(r"(?i)Subject: ").expect("regex");
    let date_re = regex::Regex::new(r"(?i)Date: ").expect("regex");
    let from_re = regex::Regex::new(r"^(From|Reply-To): ").expect("regex");
    let email_re = regex::Regex::new(r"(?i)[a-z0-9_.-]+@[a-z0-9_.-]+").expect("regex");
    let date_comment_re = regex::Regex::new(r"\s*\(.+\)\s*$").expect("regex");
    let qp_re = regex::Regex::new(r"(?i)Content-Transfer-Encoding: quoted-printable").expect("regex");
    let mut subject = String::new();
    for i in 1..=count {
        let message = pop3.get_bytes(i).unwrap_or_default();
        let mut bodysignal = false;
        let mut boundary = String::new();
        let mut charset = String::new();
        // The body as a binary string (one char per byte) until it is converted from its
        // charset, so byte-level operations match PHP.
        let mut content = String::new();
        let mut content_type = String::new();
        let mut content_transfer_encoding = String::new();
        let mut post_author: u64 = 1;
        let mut author_found = false;
        let mut post_date = Value::Null;
        let mut post_date_gmt = Value::Null;
        for raw in &message {
            if raw.len() < 3 {
                bodysignal = true;
            }
            if bodysignal {
                content.push_str(&bin_from_bytes(raw));
                continue;
            }
            let line_owned = String::from_utf8_lossy(raw).into_owned();
            let line = &line_owned;
            if ct_re.is_match(line) {
                let t = crate::util::php_trim(line);
                let t = t.get(14..).unwrap_or("");
                let parts: Vec<&str> = t.split(';').collect();
                if parts.get(1).is_some_and(|p| !p.is_empty() && *p != "0") {
                    let cs: Vec<&str> = parts[1].split('=').collect();
                    charset = cs.get(1).filter(|c| !c.is_empty() && **c != "0").map(|c| crate::util::php_trim(c).to_string()).unwrap_or_default();
                }
                content_type = parts[0].to_string();
            }
            if cte_re.is_match(line) {
                let t = crate::util::php_trim(line);
                let t = t.get(27..).unwrap_or("");
                content_transfer_encoding = t.split(';').next().unwrap_or("").to_string();
            }
            if content_type == "multipart/alternative" && line.contains("boundary=\"") && boundary.is_empty() {
                boundary = crate::util::php_trim(line).split('"').nth(1).unwrap_or("").to_string();
            }
            if subj_re.is_match(line) {
                let t = php_trim_bytes(raw);
                let t = t.get(9..).unwrap_or(&[]);
                // iconv_mime_decode( $subject, ICONV_MIME_DECODE_CONTINUE_ON_ERROR, blog_charset ).
                let t = iconv_mime_decode(t);
                subject = t.split(phone_delim).next().unwrap_or("").to_string();
            }
            // Set the author using the email address (From or Reply-To, the last used).
            if !author_found && from_re.is_match(line) {
                // A plain `email@host` not followed by a `<` later on the line.
                let author = email_re
                    .find_iter(line)
                    .find(|m| !line[m.end()..].contains('<'))
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_else(|| crate::util::php_trim(line).to_string());
                let author = rf_formatting::sanitize::sanitize_email(ctx, &author);
                if rf_formatting::sanitize::is_email(ctx, &author).is_some()
                    && let Some(u) = rf_auth::users::get_user_by(ctx, "email", &author)? {
                        post_author = u.id;
                        author_found = true;
                    }
            }
            if date_re.is_match(line) {
                let ddate = crate::util::php_trim(line).replace("Date: ", "");
                let ddate = date_comment_re.replace(&ddate, "").to_string();
                let ts = chrono::DateTime::parse_from_rfc2822(&ddate).map(|d| d.timestamp()).unwrap_or(0);
                let fmt = |t: i64| {
                    chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
                };
                post_date = json!(fmt(ts + time_difference));
                post_date_gmt = json!(fmt(ts));
            }
        }
        let post_status = if author_found {
            let user = rf_models::users::get_userdata(ctx, post_author)?.unwrap_or_default();
            if rf_models::capabilities::user_can_obj(ctx, &user, "publish_posts", &[]) { "publish" } else { "pending" }
        } else {
            "pending"
        };
        subject = crate::util::php_trim(&subject).to_string();
        if content_type == "multipart/alternative" {
            let parts: Vec<&str> = content.split(&format!("--{boundary}")).collect();
            let mut c = parts.get(2).copied().unwrap_or("").to_string();
            if let Some(m) = qp_re.find(&c) {
                let delim = m.as_str().to_string();
                c = c.split(&delim).nth(1).unwrap_or("").to_string();
            }
            content = strip_tags_allowed(&c, &["img", "p", "br", "i", "b", "u", "em", "strong", "strike", "font", "span", "div"]);
        }
        content = crate::util::php_trim(&content).to_string();
        if rf_core::hooks::has_filter(ctx, "wp_mail_original_content") {
            let text = String::from_utf8_lossy(&bin_to_bytes(&content)).into_owned();
            let text = apply_filters_str(ctx, "wp_mail_original_content", &text, &[]);
            content = bin_from_bytes(text.as_bytes());
        }
        let mut bytes = bin_to_bytes(&content);
        if content_transfer_encoding.to_lowercase().contains("quoted-printable") {
            bytes = quoted_printable_decode(&bytes);
        }
        // iconv( $charset, blog_charset ): `false` (unknown charset, illegal sequence)
        // becomes an empty body like in PHP.
        let mut content = if charset.is_empty() || charset == "0" {
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            iconv_to_utf8(&charset, &bytes).unwrap_or_default()
        };
        let parts: Vec<&str> = content.split(phone_delim).collect();
        content = match parts.get(1) {
            Some(p) if !p.is_empty() && *p != "0" => p.to_string(),
            _ => parts[0].to_string(),
        };
        content = crate::util::php_trim(&content).to_string();
        let post_content = apply_filters_str(ctx, "phone_content", &content, &[]);
        let mut post_title = xmlrpc_getposttitle(&content);
        if crate::util::php_trim(&post_title).is_empty() {
            post_title = subject.clone();
        }
        let post_category = json!([get_option(ctx, "default_email_category")]);
        let post_data = json!({
            "post_content": post_content,
            "post_title": post_title,
            "post_date": post_date,
            "post_date_gmt": post_date_gmt,
            "post_author": post_author,
            "post_category": post_category,
            "post_status": post_status,
        });
        let post_id = match rf_models::posts::insert::wp_insert_post(ctx, &post_data, true)? {
            Ok(id) => id,
            Err(e) => {
                echo(ctx, &format!("\n{}", e.get_error_message()));
                0
            }
        };
        if post_id == 0 {
            continue;
        }
        do_action(ctx, "publish_phone", &[json!(post_id)]);
        echo(ctx, &format!("\n<p><strong>{}</strong> {}</p>", __(ctx, "Author:"), crate::util::esc_html(ctx, &post_author.to_string())));
        echo(ctx, &format!("\n<p><strong>{}</strong> {}</p>", __(ctx, "Posted title:"), crate::util::esc_html(ctx, &post_title)));
        if !pop3.delete(i) {
            echo(
                ctx,
                &format!("<p>{}</p>", sprintf(&__(ctx, "Oops: %s"), &[&crate::util::esc_html(ctx, &pop3.error)])),
            );
            pop3.reset();
            return Err(rf_auth::redirect::exit());
        }
        echo(
            ctx,
            &format!("<p>{}</p>", sprintf(&__(ctx, "Mission complete. Message %s deleted."), &[&format!("<strong>{i}</strong>")])),
        );
    }
    pop3.quit();
    Ok(())
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn transports() {
        assert_eq!(split_transport("ssl://pop.example.com"), (true, "pop.example.com"));
        assert_eq!(split_transport("TLS://pop.example.com"), (true, "pop.example.com"));
        assert_eq!(split_transport("tcp://pop.example.com"), (false, "pop.example.com"));
        assert_eq!(split_transport("mail.example.com"), (false, "mail.example.com"));
    }

    #[test]
    fn mime_decode_like_php_iconv() {
        // Expected values from PHP 8 `iconv_mime_decode( $s, 2, 'UTF-8' )`.
        assert_eq!(iconv_mime_decode(b"=?utf-8?Q?a?= =?utf-8?Q?b?=  c =?utf-8?B?ZA==?="), "ab  c d");
        assert_eq!(iconv_mime_decode(b"Caf\xc3\xa9 x"), "Caf x");
        assert_eq!(iconv_mime_decode(b"=?utf-8?Q?a_b?= =?bogus?Q?x?= y"), "a b=?bogus?Q?x?= y");
        assert_eq!(iconv_mime_decode(b"=?utf-8?q?bad=ZZ?= z"), "=?utf-8?q?bad=ZZ?= z");
        assert_eq!(iconv_mime_decode(b"=?iso-8859-1?q?caf=e9?="), "caf\u{e9}");
        assert_eq!(iconv_mime_decode(b"Hello::x"), "Hello::x");
    }

    #[test]
    fn iconv_like_php() {
        assert_eq!(iconv_to_utf8("\"UTF-8\"", b"abc").as_deref(), Some("abc"));
        assert_eq!(iconv_to_utf8("iso-8859-1", b"Caf\xe9").as_deref(), Some("Caf\u{e9}"));
        assert_eq!(iconv_to_utf8("utf-8", b"Caf\xe9"), None);
        assert_eq!(iconv_to_utf8("us-ascii", b"Caf\xe9"), None);
        assert_eq!(iconv_to_utf8("windows-1252", b"\x80").as_deref(), Some("\u{20ac}"));
        assert_eq!(iconv_to_utf8("UTF8", b"ab").as_deref(), Some("ab"));
        assert_eq!(iconv_to_utf8("latin1", b"ab").as_deref(), Some("ab"));
        assert_eq!(iconv_to_utf8("bogus-charset", b"ab"), None);
    }

    #[test]
    fn tls_handshake_failure_is_a_connect_error() {
        // A plain-text "server" that greets without TLS.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let _ = s.write_all(b"+OK POP3 ready\r\n");
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let mut pop3 = Pop3::new();
        pop3.timeout = 5;
        assert!(!pop3.connect("ssl://localhost", port));
        assert!(pop3.error.starts_with("POP3 connect: Error [0] ["), "{}", pop3.error);
    }
}
