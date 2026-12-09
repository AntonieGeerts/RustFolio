//! The IXR library (`wp-includes/IXR/*`): `IXR_Value`, `IXR_Date`, `IXR_Base64`,
//! `IXR_Error`, `IXR_Message` (request/response parsing, with quick-xml standing in for
//! PHP's expat-based `xml_parse()`), `IXR_Request`, the generic `IXR_Server` /
//! `IXR_IntrospectionServer` dispatch helpers and `IXR_Client` response handling.
//!
//! Values are PHP-like [`Value`]s; see [`crate::php`] for the marker objects used for
//! dates, base64 values and binary strings.

use crate::php::{
    self, class_of, float_to_int, htmlspecialchars, int_cast_str, php_is_numeric, php_trim,
};
use base64::Engine;
use indexmap::IndexMap;
use quick_xml::events::Event;
use rf_core::hooks::apply_filters;
use rf_core::php::float_to_string;
use rf_core::{Ctx, Value};
use serde_json::{Map, json};

// ---------------------------------------------------------------------------------------
// IXR_Date
// ---------------------------------------------------------------------------------------

/// `IXR_Date`: the components are kept as strings exactly like the PHP object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IxrDate {
    pub year: String,
    pub month: String,
    pub day: String,
    pub hour: String,
    pub minute: String,
    pub second: String,
    pub timezone: String,
}

fn substr(s: &str, start: usize, len: Option<usize>) -> String {
    let b = s.as_bytes();
    if start >= b.len() {
        return String::new();
    }
    let end = match len {
        Some(l) => (start + l).min(b.len()),
        None => b.len(),
    };
    String::from_utf8_lossy(&b[start..end]).into_owned()
}

impl IxrDate {
    /// `get_object_vars()` / `(array)` of the object: its public properties in declaration
    /// order (`year`, `month`, `day`, `hour`, `minute`, `second`, `timezone`).
    pub fn object_vars(&self) -> Vec<Value> {
        [
            &self.year,
            &self.month,
            &self.day,
            &self.hour,
            &self.minute,
            &self.second,
            &self.timezone,
        ]
        .into_iter()
        .map(|v| Value::from(v.as_str()))
        .collect()
    }

    /// `new IXR_Date( $time )`: a numeric value is a unix timestamp, anything else an
    /// ISO 8601 string (`YYYYMMDDTHH:MM:SS[tz]`).
    pub fn new(time: &str) -> IxrDate {
        if php_is_numeric(time) {
            let ts = if time.contains(['.', 'e', 'E']) {
                float_to_int(rf_core::php::floatval(time.trim()))
            } else {
                int_cast_str(time)
            };
            IxrDate::from_timestamp(ts)
        } else {
            IxrDate::parse_iso(time)
        }
    }

    /// `IXR_Date::parseTimestamp()` (UTC, like `gmdate()`).
    pub fn from_timestamp(ts: i64) -> IxrDate {
        let dt = chrono::DateTime::from_timestamp(ts, 0).unwrap_or_default();
        IxrDate {
            year: dt.format("%Y").to_string(),
            month: dt.format("%m").to_string(),
            day: dt.format("%d").to_string(),
            hour: dt.format("%H").to_string(),
            minute: dt.format("%M").to_string(),
            second: dt.format("%S").to_string(),
            timezone: String::new(),
        }
    }

    /// `IXR_Date::parseIso()`.
    pub fn parse_iso(iso: &str) -> IxrDate {
        IxrDate {
            year: substr(iso, 0, Some(4)),
            month: substr(iso, 4, Some(2)),
            day: substr(iso, 6, Some(2)),
            hour: substr(iso, 9, Some(2)),
            minute: substr(iso, 12, Some(2)),
            second: substr(iso, 15, Some(2)),
            timezone: substr(iso, 17, None),
        }
    }

    /// `IXR_Date::getIso()`.
    pub fn get_iso(&self) -> String {
        format!(
            "{}{}{}T{}:{}:{}{}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.timezone
        )
    }

    /// `IXR_Date::getXml()`.
    pub fn get_xml(&self) -> String {
        format!("<dateTime.iso8601>{}</dateTime.iso8601>", self.get_iso())
    }

    /// `IXR_Date::getTimestamp()` (`mktime()` in UTC, the time zone WordPress sets).
    pub fn get_timestamp(&self) -> i64 {
        let n = |s: &str| int_cast_str(s);
        rf_l10n::mktime(
            n(&self.hour),
            n(&self.minute),
            n(&self.second),
            n(&self.month),
            n(&self.day),
            n(&self.year),
        )
    }

    /// The marker value (`{"__class":"IXR_Date", ...}`).
    pub fn to_value(&self) -> Value {
        json!({
            "__class": "IXR_Date",
            "year": self.year, "month": self.month, "day": self.day,
            "hour": self.hour, "minute": self.minute, "second": self.second,
            "timezone": self.timezone,
        })
    }

    /// Parse a marker value (`$x instanceof IXR_Date`).
    pub fn from_value(v: &Value) -> Option<IxrDate> {
        if class_of(v) != Some("IXR_Date") {
            return None;
        }
        let s = |k: &str| v.get(k).map(php::to_str).unwrap_or_default();
        Some(IxrDate {
            year: s("year"),
            month: s("month"),
            day: s("day"),
            hour: s("hour"),
            minute: s("minute"),
            second: s("second"),
            timezone: s("timezone"),
        })
    }
}

/// `$x instanceof IXR_Date`.
pub fn is_ixr_date(v: &Value) -> bool {
    class_of(v) == Some("IXR_Date")
}

// ---------------------------------------------------------------------------------------
// IXR_Base64
// ---------------------------------------------------------------------------------------

/// `new IXR_Base64( $data )` as a marker value.
pub fn ixr_base64(data: &[u8]) -> Value {
    json!({"__class": "IXR_Base64", "data": php::bytes_value(data.to_vec())})
}

/// PHP's (non-strict) `base64_decode()`: characters outside the alphabet are skipped.
pub fn php_base64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &c in s.as_bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// IXR_Error
// ---------------------------------------------------------------------------------------

/// `IXR_Error`. The message is stored HTML-escaped, as the PHP constructor does.
#[derive(Debug, Clone, PartialEq)]
pub struct IxrError {
    pub code: i64,
    pub message: String,
}

impl IxrError {
    /// `new IXR_Error( $code, $message )` (applies `htmlspecialchars()` to the message).
    pub fn new(code: i64, message: &str) -> IxrError {
        IxrError {
            code,
            message: htmlspecialchars(message),
        }
    }

    /// `IXR_Error::getXml()`.
    pub fn get_xml(&self) -> String {
        format!(
            "<methodResponse>\n  <fault>\n    <value>\n      <struct>\n        <member>\n          <name>faultCode</name>\n          <value><int>{}</int></value>\n        </member>\n        <member>\n          <name>faultString</name>\n          <value><string>{}</string></value>\n        </member>\n      </struct>\n    </value>\n  </fault>\n</methodResponse>\n",
            self.code, self.message
        )
    }

    /// Hook value (`{"__class":"IXR_Error","code":..,"message":..}`).
    pub fn to_value(&self) -> Value {
        json!({"__class": "IXR_Error", "code": self.code, "message": self.message})
    }

    /// Parse a hook value (`null` / anything else → `None`). The message is taken as is
    /// (it is already escaped in an `IXR_Error`).
    pub fn from_value(v: &Value) -> Option<IxrError> {
        if class_of(v) != Some("IXR_Error") {
            return None;
        }
        Some(IxrError {
            code: v.get("code").map(php::int_cast).unwrap_or(0),
            message: v.get("message").map(php::to_str).unwrap_or_default(),
        })
    }
}

// ---------------------------------------------------------------------------------------
// IXR_Value
// ---------------------------------------------------------------------------------------

/// `IXR_Value::isStruct()`: keys must be `0..n-1` in order to be an array.
fn is_struct(m: &Map<String, Value>) -> bool {
    m.keys().enumerate().any(|(i, k)| *k != i.to_string())
}

/// `( new IXR_Value( $data ) )->getXml()`.
pub fn value_xml(v: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, v);
    out
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Bool(b) => {
            out.push_str(if *b {
                "<boolean>1</boolean>"
            } else {
                "<boolean>0</boolean>"
            });
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&format!("<int>{i}</int>"));
            } else if let Some(u) = n.as_u64() {
                out.push_str(&format!("<int>{u}</int>"));
            } else {
                out.push_str(&format!(
                    "<double>{}</double>",
                    float_to_string(n.as_f64().unwrap_or(0.0))
                ));
            }
        }
        Value::Null => out.push_str("<string></string>"),
        Value::String(s) => {
            out.push_str("<string>");
            out.push_str(&htmlspecialchars(s));
            out.push_str("</string>");
        }
        Value::Array(a) => write_array(out, a.iter()),
        Value::Object(m) => match class_of(v) {
            Some("IXR_Date") => out.push_str(&IxrDate::from_value(v).unwrap_or_default().get_xml()),
            Some("IXR_Base64") => {
                let data = m.get("data").and_then(php::php_bytes).unwrap_or_default();
                out.push_str("<base64>");
                out.push_str(&base64::engine::general_purpose::STANDARD.encode(data));
                out.push_str("</base64>");
            }
            Some("__binary") => {
                out.push_str("<string>");
                out.push_str(&htmlspecialchars(&php::to_str(v)));
                out.push_str("</string>");
            }
            Some(_) => {
                // Other objects: get_object_vars() → struct (without the marker key).
                let mut mm = m.clone();
                mm.shift_remove("__class");
                write_struct(out, &mm);
            }
            None => {
                if m.is_empty() || !is_struct(m) {
                    write_array(out, m.values());
                } else {
                    write_struct(out, m);
                }
            }
        },
    }
}

fn write_array<'a>(out: &mut String, items: impl Iterator<Item = &'a Value>) {
    out.push_str("<array><data>\n");
    for item in items {
        out.push_str("  <value>");
        write_value(out, item);
        out.push_str("</value>\n");
    }
    out.push_str("</data></array>");
}

fn write_struct(out: &mut String, m: &Map<String, Value>) {
    out.push_str("<struct>\n");
    for (name, value) in m {
        out.push_str("  <member><name>");
        out.push_str(&htmlspecialchars(name));
        out.push_str("</name><value>");
        write_value(out, value);
        out.push_str("</value></member>\n");
    }
    out.push_str("</struct>");
}

// ---------------------------------------------------------------------------------------
// IXR_Message
// ---------------------------------------------------------------------------------------

/// `IXR_Message`: a parsed `methodCall`, `methodResponse` or `fault`.
#[derive(Debug, Clone, Default)]
pub struct IxrMessage {
    /// `methodCall` / `methodResponse` / `fault` (empty when unknown).
    pub message_type: String,
    pub fault_code: Value,
    pub fault_string: Value,
    pub method_name: String,
    pub params: Vec<Value>,
}

#[derive(Default)]
struct ParseState {
    msg: IxrMessage,
    arraystructs: Vec<Value>,
    arraystructstypes: Vec<&'static str>,
    current_struct_name: Vec<String>,
    current_tag_contents: String,
}

impl ParseState {
    fn tag_open(&mut self, tag: &str) {
        self.current_tag_contents.clear();
        match tag {
            "methodCall" | "methodResponse" | "fault" => self.msg.message_type = tag.to_string(),
            "data" => {
                self.arraystructstypes.push("array");
                self.arraystructs.push(Value::Array(Vec::new()));
            }
            "struct" => {
                self.arraystructstypes.push("struct");
                self.arraystructs.push(Value::Object(Map::new()));
            }
            _ => {}
        }
    }

    fn cdata(&mut self, s: &str) {
        self.current_tag_contents.push_str(s);
    }

    fn tag_close(&mut self, tag: &str) {
        let contents = std::mem::take(&mut self.current_tag_contents);
        let value: Option<Value> = match tag {
            "int" | "i4" => Some(json!(int_cast_str(php_trim(&contents)))),
            "double" => {
                let f = rf_core::php::floatval(php_trim(&contents));
                Some(
                    serde_json::Number::from_f64(f)
                        .map(Value::Number)
                        .unwrap_or(json!(0.0)),
                )
            }
            "string" => Some(Value::String(php_trim(&contents).to_string())),
            "dateTime.iso8601" => Some(IxrDate::new(php_trim(&contents)).to_value()),
            "value" => {
                if !php_trim(&contents).is_empty() {
                    Some(Value::String(contents.clone()))
                } else {
                    None
                }
            }
            "boolean" => {
                let t = php_trim(&contents);
                Some(Value::Bool(!(t.is_empty() || t == "0")))
            }
            "base64" => Some(php::bytes_value(php_base64_decode(&contents))),
            "data" | "struct" => {
                let v = self.arraystructs.pop();
                self.arraystructstypes.pop();
                Some(v.unwrap_or(Value::Null))
            }
            "member" => {
                self.current_struct_name.pop();
                None
            }
            "name" => {
                self.current_struct_name
                    .push(php_trim(&contents).to_string());
                None
            }
            "methodName" => {
                self.msg.method_name = php_trim(&contents).to_string();
                None
            }
            _ => None,
        };
        if let Some(value) = value {
            if let Some(top) = self.arraystructs.last_mut() {
                if self.arraystructstypes.last() == Some(&"struct") {
                    let name = self.current_struct_name.last().cloned().unwrap_or_default();
                    php::set(top, &name, value);
                } else {
                    match top {
                        Value::Array(a) => a.push(value),
                        Value::Object(m) => {
                            let next = m
                                .keys()
                                .filter_map(|k| k.parse::<i64>().ok())
                                .max()
                                .map_or(0, |x| x + 1);
                            m.insert(next.to_string(), value);
                        }
                        _ => {}
                    }
                }
            } else {
                self.msg.params.push(value);
            }
        }
        self.current_tag_contents.clear();
    }
}

fn find_subslice(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    if n.is_empty() || from > h.len() {
        return None;
    }
    h[from..]
        .windows(n.len())
        .position(|w| w == n)
        .map(|p| p + from)
}

/// The `<?xml … ?>` declaration removal of `IXR_Message::parse()`: the first declaration
/// within the first 100 bytes is removed, then the message is trimmed.
fn strip_xml_header(msg: &[u8]) -> Vec<u8> {
    let head_len = msg.len().min(100);
    let head = &msg[..head_len];
    let mut new_head = head.to_vec();
    if let Some(s) = find_subslice(head, b"<?xml", 0)
        && let Some(e) = find_subslice(head, b"?>", s + 5)
    {
        new_head = [&head[..s], &head[e + 2..]].concat();
    }
    let mut out = new_head;
    out.extend_from_slice(&msg[head_len..]);
    trim_bytes(&out).to_vec()
}

/// The `<!DOCTYPE …>` removal (first 200 bytes, case-insensitive, at the very start).
fn strip_doctype(msg: &[u8]) -> Vec<u8> {
    let head_len = msg.len().min(200);
    let head = &msg[..head_len];
    let mut new_head = head.to_vec();
    if head.len() >= 9
        && head[..9].eq_ignore_ascii_case(b"<!DOCTYPE")
        && let Some(e) = head[9..].iter().position(|&c| c == b'>')
    {
        new_head = head[9 + e + 1..].to_vec();
    }
    let mut out = new_head;
    out.extend_from_slice(&msg[head_len..]);
    trim_bytes(&out).to_vec()
}

fn trim_bytes(b: &[u8]) -> &[u8] {
    let is_ws = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\0' | b'\x0b');
    let start = b.iter().position(|c| !is_ws(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !is_ws(c)).map_or(start, |e| e + 1);
    &b[start..end]
}

/// XML 1.0 `Char` production (what expat accepts in character data / references).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// End-of-line normalization done by expat (`\r\n` and `\r` → `\n`).
fn normalize_eol(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

impl IxrMessage {
    /// `IXR_Message::parse()`. `ctx` (when given) runs the `xmlrpc_element_limit` and
    /// `xmlrpc_chunk_parsing_size` filters. Returns `None` when PHP returns `false`.
    pub fn parse(ctx: Option<&Ctx>, message: &[u8]) -> Option<IxrMessage> {
        let msg = strip_xml_header(message);
        if msg.is_empty() {
            return None;
        }
        let msg = strip_doctype(&msg);
        if msg.is_empty() {
            return None;
        }
        // Check that the root tag is valid.
        let head20 = &msg[..msg.len().min(20)];
        let span = head20
            .iter()
            .position(|c| matches!(c, b'>' | b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(head20.len());
        let root_tag = &msg[..span];
        if root_tag.eq_ignore_ascii_case(b"<!DOCTYPE") {
            return None;
        }
        if !matches!(root_tag, b"<methodCall" | b"<methodResponse" | b"<fault") {
            return None;
        }
        // Bail if there are too many elements to parse.
        let mut element_limit = json!(30000);
        if let Some(ctx) = ctx {
            element_limit = apply_filters(ctx, "xmlrpc_element_limit", element_limit, &[]);
            let _ = apply_filters(ctx, "xmlrpc_chunk_parsing_size", json!(262144), &[]);
        }
        let limit = php::int_cast(&element_limit);
        if php::truthy(&element_limit)
            && 2 * limit < msg.iter().filter(|&&c| c == b'<').count() as i64
        {
            return None;
        }
        let text = std::str::from_utf8(&msg).ok()?;
        let mut st = ParseState::default();
        if !run_parser(text, &mut st) {
            return None;
        }
        let mut m = st.msg;
        if m.message_type == "fault" {
            let p0 = m.params.first().cloned().unwrap_or(Value::Null);
            m.fault_code = php::index(&p0, "faultCode");
            m.fault_string = php::index(&p0, "faultString");
        }
        Some(m)
    }
}

/// Drive quick-xml with expat-like well-formedness rules, calling the `IXR_Message`
/// element/character-data handlers. Returns false on a parse error.
fn run_parser(text: &str, st: &mut ParseState) -> bool {
    let mut reader = quick_xml::Reader::from_str(text);
    {
        let cfg = reader.config_mut();
        cfg.expand_empty_elements = true;
        cfg.check_end_names = true;
        cfg.check_comments = true;
        cfg.trim_text(false);
        cfg.allow_dangling_amp = false;
        cfg.allow_unmatched_ends = false;
    }
    let mut stack: Vec<String> = Vec::new();
    let mut root_done = false;
    loop {
        let ev = match reader.read_event() {
            Ok(e) => e,
            Err(_) => return false,
        };
        match ev {
            Event::Start(e) => {
                if root_done {
                    return false;
                }
                let name = match std::str::from_utf8(e.name().as_ref()) {
                    Ok(n) => n.to_string(),
                    Err(_) => return false,
                };
                if !valid_name(&name) {
                    return false;
                }
                // Duplicate attribute names are a well-formedness error (expat). quick-xml's
                // own duplicate check is a linear scan per attribute (quadratic per tag:
                // an 80k-attribute tag took ~15 s of CPU), so check with a hash set instead.
                let mut seen: std::collections::HashSet<&[u8]> = std::collections::HashSet::new();
                for a in e.attributes().with_checks(false) {
                    match a {
                        Ok(a) => {
                            if !seen.insert(a.key.into_inner()) {
                                return false;
                            }
                            if a.normalized_value(quick_xml::XmlVersion::Implicit1_0).is_err() {
                                return false;
                            }
                        }
                        Err(_) => return false,
                    }
                }
                stack.push(name.clone());
                st.tag_open(&name);
            }
            Event::End(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if stack.pop().as_deref() != Some(name.as_str()) {
                    return false;
                }
                st.tag_close(&name);
                if stack.is_empty() {
                    root_done = true;
                }
            }
            Event::Empty(_) => return false,
            Event::Text(t) => {
                let raw = match std::str::from_utf8(t.as_ref()) {
                    Ok(s) => s,
                    Err(_) => return false,
                };
                if raw.chars().any(|c| !is_xml_char(c)) || raw.contains("]]>") {
                    return false;
                }
                if stack.is_empty() {
                    if !raw.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
                        return false;
                    }
                    continue;
                }
                st.cdata(&normalize_eol(raw));
            }
            Event::GeneralRef(r) => {
                if stack.is_empty() {
                    return false;
                }
                let c = if r.is_char_ref() {
                    match r.resolve_char_ref() {
                        Ok(Some(c)) if is_xml_char(c) => c,
                        _ => return false,
                    }
                } else {
                    match r.as_ref() {
                        b"lt" => '<',
                        b"gt" => '>',
                        b"amp" => '&',
                        b"apos" => '\'',
                        b"quot" => '"',
                        _ => return false,
                    }
                };
                st.cdata(&c.to_string());
            }
            Event::CData(c) => {
                if stack.is_empty() {
                    return false;
                }
                let raw = match std::str::from_utf8(c.as_ref()) {
                    Ok(s) => s,
                    Err(_) => return false,
                };
                if raw.chars().any(|c| !is_xml_char(c)) {
                    return false;
                }
                st.cdata(&normalize_eol(raw));
            }
            Event::Comment(_) => {}
            Event::PI(p) => {
                let target = p.target();
                if target.eq_ignore_ascii_case(b"xml") {
                    return false;
                }
            }
            Event::Decl(_) | Event::DocType(_) => return false,
            Event::Eof => {
                return root_done && stack.is_empty();
            }
        }
    }
}

/// A (loose) XML `Name` check: no empty names, names don't start with a digit, `-` or `.`.
fn valid_name(n: &str) -> bool {
    match n.chars().next() {
        None => false,
        Some(c) => !(c.is_ascii_digit() || c == '-' || c == '.'),
    }
}

// ---------------------------------------------------------------------------------------
// IXR_Request
// ---------------------------------------------------------------------------------------

/// `IXR_Request::__construct( $method, $args )->getXml()`.
pub fn ixr_request_xml(method: &str, args: &[Value]) -> String {
    let mut xml = format!(
        "<?xml version=\"1.0\"?>\n<methodCall>\n<methodName>{method}</methodName>\n<params>\n"
    );
    for arg in args {
        xml.push_str("<param><value>");
        xml.push_str(&value_xml(arg));
        xml.push_str("</value></param>\n");
    }
    xml.push_str("</params></methodCall>");
    xml
}

// ---------------------------------------------------------------------------------------
// IXR_Server / IXR_IntrospectionServer (generic, used by custom servers)
// ---------------------------------------------------------------------------------------

/// `IXR_Server::output( $xml )`'s document: the XML declaration (with the blog charset
/// when known) followed by the payload.
pub fn output_document(charset: &str, xml: &str) -> String {
    if charset.is_empty() {
        format!("<?xml version=\"1.0\"?>\n{xml}")
    } else {
        format!("<?xml version=\"1.0\" encoding=\"{charset}\"?>\n{xml}")
    }
}

/// The `methodResponse` wrapper of `IXR_Server::serve()` around an encoded result.
pub fn method_response_xml(resultxml: &str) -> String {
    format!(
        "<methodResponse>\n  <params>\n    <param>\n      <value>\n      {resultxml}\n      </value>\n    </param>\n  </params>\n</methodResponse>\n"
    )
}

/// `IXR_Server::setCapabilities()`.
pub fn default_capabilities() -> Value {
    json!({
        "xmlrpc": {"specUrl": "https://xmlrpc.com/spec.md", "specVersion": 1},
        "faults_interop": {
            "specUrl": "https://web.archive.org/web/20240416231938/https://xmlrpc-epi.sourceforge.net/specs/rfc.fault_codes.php",
            "specVersion": 20010516
        },
        "system.multicall": {
            "specUrl": "https://web.archive.org/web/20060624230303/http://www.xmlrpc.com/discuss/msgReader$1208?mode=topic",
            "specVersion": 1
        }
    })
}

/// A method callback of the generic [`IxrServer`].
pub type IxrCallback = std::sync::Arc<dyn Fn(&Ctx, Value) -> Result<Value, IxrError> + Send + Sync>;

/// `IXR_Server` / `IXR_IntrospectionServer` for custom XML-RPC endpoints (WordPress' own
/// endpoint is [`crate::WpXmlrpcServer`]). Calls `system.*` itself.
#[derive(Clone, Default)]
pub struct IxrServer {
    pub callbacks: IndexMap<String, IxrCallback>,
    pub capabilities: Value,
    /// Introspection data (`IXR_IntrospectionServer`): method → signature types.
    pub signatures: IndexMap<String, Vec<String>>,
    /// Introspection data: method → help text.
    pub help: IndexMap<String, String>,
    /// True for an `IXR_IntrospectionServer` (signature checks, `system.methodSignature`,
    /// `system.methodHelp`).
    pub introspection: bool,
    /// `$this->message->methodName` of the request being served.
    pub request_method_name: String,
}

impl IxrServer {
    /// `new IXR_Server( $callbacks, $data, true )`.
    pub fn new(callbacks: IndexMap<String, IxrCallback>) -> IxrServer {
        IxrServer {
            callbacks,
            capabilities: default_capabilities(),
            ..Default::default()
        }
    }

    /// `new IXR_IntrospectionServer()`.
    pub fn introspection() -> IxrServer {
        let mut s = IxrServer {
            capabilities: default_capabilities(),
            introspection: true,
            ..Default::default()
        };
        php::set(
            &mut s.capabilities,
            "introspection",
            json!({"specUrl": "https://web.archive.org/web/20050404090342/http://xmlrpc.usefulinc.com/doc/reserved.html", "specVersion": 1}),
        );
        s.add_signature(
            "system.methodSignature",
            &["array", "string"],
            "Returns an array describing the return type and required parameters of a method",
        );
        s.add_signature(
            "system.getCapabilities",
            &["struct"],
            "Returns a struct describing the XML-RPC specifications supported by this server",
        );
        s.add_signature(
            "system.listMethods",
            &["array"],
            "Returns an array of available methods on this server",
        );
        s.add_signature(
            "system.methodHelp",
            &["string", "string"],
            "Returns a documentation string for the specified method",
        );
        s
    }

    fn add_signature(&mut self, method: &str, args: &[&str], help: &str) {
        self.signatures.insert(
            method.to_string(),
            args.iter().map(|s| s.to_string()).collect(),
        );
        self.help.insert(method.to_string(), help.to_string());
    }

    /// `IXR_IntrospectionServer::addCallback( $method, $callback, $args, $help )`.
    pub fn add_callback(&mut self, method: &str, cb: IxrCallback, args: &[&str], help: &str) {
        self.callbacks.insert(method.to_string(), cb);
        self.add_signature(method, args, help);
    }

    fn system_methods(&self) -> Vec<&'static str> {
        if self.introspection {
            vec![
                "system.methodSignature",
                "system.getCapabilities",
                "system.listMethods",
                "system.methodHelp",
                "system.multicall",
            ]
        } else {
            vec![
                "system.getCapabilities",
                "system.listMethods",
                "system.multicall",
            ]
        }
    }

    /// `hasMethod()`.
    pub fn has_method(&self, m: &str) -> bool {
        self.callbacks.contains_key(m) || self.system_methods().contains(&m)
    }

    /// The method names in registration order (`array_keys( $this->callbacks )`).
    pub fn method_names(&self) -> Vec<String> {
        if self.introspection {
            // IXR_IntrospectionServer::__construct(): setCallbacks() first, then the
            // introspection callbacks (system.getCapabilities/listMethods are re-set in place).
            let mut v: Vec<String> = vec![
                "system.getCapabilities".into(),
                "system.listMethods".into(),
                "system.multicall".into(),
                "system.methodSignature".into(),
                "system.methodHelp".into(),
            ];
            for k in self.callbacks.keys() {
                if !v.contains(k) {
                    v.push(k.clone());
                }
            }
            v
        } else {
            let mut v: Vec<String> = self.callbacks.keys().cloned().collect();
            for s in [
                "system.getCapabilities",
                "system.listMethods",
                "system.multicall",
            ] {
                if !v.iter().any(|x| x == s) {
                    v.push(s.into());
                }
            }
            v
        }
    }

    /// `call( $methodname, $args )` (with the introspection server's signature checks).
    pub fn call(&self, ctx: &Ctx, method: &str, args: Value) -> Result<Value, IxrError> {
        if self.introspection {
            let args = if php::truthy(&args) && !php::is_array(&args) {
                Value::Array(vec![args])
            } else {
                args
            };
            if !self.has_method(method) {
                return Err(IxrError::new(
                    -32601,
                    &format!(
                        "server error. requested method \"{}\" not specified.",
                        self.request_method_name
                    ),
                ));
            }
            let mut sig = self.signatures.get(method).cloned().unwrap_or_default();
            if !sig.is_empty() {
                sig.remove(0);
            }
            let argv = php::values(&args);
            if argv.len() != sig.len() {
                return Err(IxrError::new(
                    -32602,
                    "server error. wrong number of method parameters",
                ));
            }
            for (arg, ty) in argv.iter().zip(sig.iter()) {
                let ok = match ty.as_str() {
                    "int" | "i4" => php::is_int(arg),
                    "base64" | "string" => php::is_string(arg),
                    "boolean" => matches!(arg, Value::Bool(_)),
                    "float" | "double" => matches!(arg, Value::Number(n) if n.is_f64()),
                    "date" | "dateTime.iso8601" => is_ixr_date(arg),
                    _ => true,
                };
                if !ok {
                    return Err(IxrError::new(
                        -32602,
                        "server error. invalid method parameters",
                    ));
                }
            }
            return self.base_call(ctx, method, args);
        }
        self.base_call(ctx, method, args)
    }

    fn base_call(&self, ctx: &Ctx, method: &str, args: Value) -> Result<Value, IxrError> {
        if !self.has_method(method) {
            return Err(IxrError::new(
                -32601,
                &format!("server error. requested method {method} does not exist."),
            ));
        }
        let args = if php::count(&args) == 1 && php::is_array(&args) {
            php::at(&args, 0)
        } else {
            args
        };
        match method {
            "system.getCapabilities" if !self.callbacks.contains_key(method) => {
                Ok(self.capabilities.clone())
            }
            "system.listMethods" if !self.callbacks.contains_key(method) => {
                let mut names = self.method_names();
                names.reverse();
                Ok(Value::Array(names.into_iter().map(Value::from).collect()))
            }
            "system.multicall" if !self.callbacks.contains_key(method) => {
                Ok(self.multicall(ctx, &args))
            }
            "system.methodSignature"
                if self.introspection && !self.callbacks.contains_key(method) =>
            {
                self.method_signature(&php::to_str(&args))
            }
            "system.methodHelp" if self.introspection && !self.callbacks.contains_key(method) => {
                Ok(self
                    .help
                    .get(&php::to_str(&args))
                    .map(|h| Value::from(h.as_str()))
                    .unwrap_or(Value::Null))
            }
            _ => match self.callbacks.get(method) {
                Some(cb) => cb(ctx, args),
                None => Err(IxrError::new(
                    -32601,
                    &format!("server error. requested method {method} does not exist."),
                )),
            },
        }
    }

    /// `IXR_Server::multiCall()`.
    pub fn multicall(&self, ctx: &Ctx, methodcalls: &Value) -> Value {
        let mut ret = Vec::new();
        for call in php::values(methodcalls) {
            let method = php::to_str(&php::index(&call, "methodName"));
            let params = php::index(&call, "params");
            let result = if method == "system.multicall" {
                Err(IxrError::new(
                    -32600,
                    "Recursive calls to system.multicall are forbidden",
                ))
            } else {
                self.call(ctx, &method, params)
            };
            ret.push(match result {
                Err(e) => json!({"faultCode": e.code, "faultString": e.message}),
                Ok(v) => Value::Array(vec![v]),
            });
        }
        Value::Array(ret)
    }

    /// `IXR_IntrospectionServer::methodSignature()`.
    #[allow(clippy::approx_constant)] // IXR_IntrospectionServer's sample double.
    pub fn method_signature(&self, method: &str) -> Result<Value, IxrError> {
        if !self.has_method(method) {
            return Err(IxrError::new(
                -32601,
                &format!("server error. requested method \"{method}\" not specified."),
            ));
        }
        let mut out = Vec::new();
        for ty in self.signatures.get(method).cloned().unwrap_or_default() {
            match ty.as_str() {
                "string" => out.push(json!("string")),
                "int" | "i4" => out.push(json!(42)),
                "double" => out.push(json!(3.1415)),
                "dateTime.iso8601" => {
                    out.push(IxrDate::from_timestamp(chrono::Utc::now().timestamp()).to_value())
                }
                "boolean" => out.push(json!(true)),
                "base64" => out.push(ixr_base64(b"base64")),
                "array" => out.push(json!(["array"])),
                "struct" => out.push(json!({"struct": "struct"})),
                _ => {}
            }
        }
        Ok(Value::Array(out))
    }

    /// `IXR_Server::serve( $data )`: the response document for a request body
    /// (`Err` = fault document).
    pub fn serve(&mut self, ctx: &Ctx, data: &[u8]) -> String {
        let charset = rf_core::options::get_option_str(ctx, "blog_charset");
        let msg = match IxrMessage::parse(Some(ctx), data) {
            Some(m) => m,
            None => {
                return output_document(
                    &charset,
                    &IxrError::new(-32700, "parse error. not well formed").get_xml(),
                );
            }
        };
        if msg.message_type != "methodCall" {
            return output_document(
                &charset,
                &IxrError::new(-32600, "server error. invalid xml-rpc. not conforming to spec. Request must be a methodCall").get_xml(),
            );
        }
        self.request_method_name = msg.method_name.clone();
        match self.call(ctx, &msg.method_name, Value::Array(msg.params)) {
            Err(e) => output_document(&charset, &e.get_xml()),
            Ok(v) => output_document(&charset, &method_response_xml(&value_xml(&v))),
        }
    }
}

// ---------------------------------------------------------------------------------------
// IXR_Client response handling
// ---------------------------------------------------------------------------------------

/// The outcome of an `IXR_Client::query()` / `WP_HTTP_IXR_Client::query()`.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientResult {
    /// `query()` returned true; the response's first param (`getResponse()`).
    Ok(Value),
    /// `query()` returned false; `$client->error`.
    Err(IxrError),
}

/// Interpret an HTTP response body the way `WP_HTTP_IXR_Client::query()` does after the
/// status check: parse error → -32700, fault → (faultCode, faultString).
pub fn client_parse_response(ctx: Option<&Ctx>, body: &[u8]) -> ClientResult {
    let Some(msg) = IxrMessage::parse(ctx, body) else {
        return ClientResult::Err(IxrError::new(-32700, "parse error. not well formed"));
    };
    if msg.message_type == "fault" {
        return ClientResult::Err(IxrError::new(
            php::int_cast(&msg.fault_code),
            &php::to_str(&msg.fault_string),
        ));
    }
    ClientResult::Ok(msg.params.first().cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Option<IxrMessage> {
        IxrMessage::parse(None, s.as_bytes())
    }

    #[test]
    fn parses_values() {
        let m = parse(
            "<?xml version=\"1.0\"?>\n<methodCall><methodName> demo.x </methodName><params>\
             <param><value><i4> 42 </i4></value></param>\
             <param><value>raw &amp; text </value></param>\
             <param><value><boolean>1</boolean></value></param>\
             <param><value><double>1.5</double></value></param>\
             <param><value><base64>aGVsbG8=</base64></value></param>\
             <param><value><dateTime.iso8601>20240102T03:04:05</dateTime.iso8601></value></param>\
             <param><value><array><data><value><string>a</string></value><value><int>2</int></value></data></array></value></param>\
             <param><value><struct><member><name>k</name><value><string>v</string></value></member>\
             <member><name>n</name><value><struct><member><name>x</name><value>1</value></member></struct></value></member></struct></value></param>\
             </params></methodCall>",
        )
        .unwrap();
        assert_eq!(m.message_type, "methodCall");
        assert_eq!(m.method_name, "demo.x");
        assert_eq!(m.params[0], json!(42));
        assert_eq!(m.params[1], json!("raw & text "));
        assert_eq!(m.params[2], json!(true));
        assert_eq!(m.params[3], json!(1.5));
        assert_eq!(m.params[4], json!("hello"));
        assert_eq!(
            IxrDate::from_value(&m.params[5]).unwrap().get_iso(),
            "20240102T03:04:05"
        );
        assert_eq!(m.params[6], json!(["a", 2]));
        assert_eq!(m.params[7], json!({"k": "v", "n": {"x": "1"}}));
    }

    #[test]
    fn rejects_bad_xml() {
        assert!(parse("").is_none());
        assert!(parse("<foo/>").is_none());
        assert!(parse("<methodCall><methodName>x</methodName>").is_none());
        assert!(parse("<methodCall><a></b></methodCall>").is_none());
        assert!(parse("<methodCall>&nbsp;</methodCall>").is_none());
        assert!(parse("<methodCall></methodCall><x/>").is_none());
        assert!(parse("<methodCall></methodCall>").is_some());
        assert!(parse("<!DOCTYPE x><methodCall></methodCall>").is_some());
    }

    #[test]
    fn duplicate_attributes_rejected_in_linear_time() {
        // expat (PHP) rejects duplicate attribute names; distinct ones are accepted.
        assert!(parse("<methodCall a=\"1\" b=\"2\"></methodCall>").is_some());
        assert!(parse("<methodCall a=\"1\" a=\"2\"></methodCall>").is_none());
        assert!(parse("<methodCall a=\"1\" b=\"2\" a='3'></methodCall>").is_none());
        // 03 S-05: 80k distinct attributes used to take ~15 s (quadratic duplicate scan).
        let mut big = String::from("<methodCall");
        for i in 0..80_000 {
            big.push_str(&format!(" a{i}=\"x\""));
        }
        big.push_str("></methodCall>");
        let t = std::time::Instant::now();
        assert!(parse(&big).is_some());
        let mut dup = big.clone();
        dup.insert_str(big.len() - "></methodCall>".len(), " a79999=\"y\"");
        assert!(parse(&dup).is_none());
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn encodes_values() {
        assert_eq!(
            value_xml(&json!("a<'\"&")),
            "<string>a&lt;&#039;&quot;&amp;</string>"
        );
        assert_eq!(value_xml(&json!([])), "<array><data>\n</data></array>");
        assert_eq!(
            value_xml(&json!({"a": 1, "b": [true, null]})),
            "<struct>\n  <member><name>a</name><value><int>1</int></value></member>\n  <member><name>b</name><value><array><data>\n  <value><boolean>1</boolean></value>\n  <value><string></string></value>\n</data></array></value></member>\n</struct>"
        );
        assert_eq!(value_xml(&json!(2.5)), "<double>2.5</double>");
        assert_eq!(
            value_xml(&ixr_base64(b"base64")),
            "<base64>YmFzZTY0</base64>"
        );
        assert_eq!(
            value_xml(&json!({"0": "a", "1": "b"})),
            "<array><data>\n  <value><string>a</string></value>\n  <value><string>b</string></value>\n</data></array>"
        );
    }

    #[test]
    fn dates() {
        let d = IxrDate::new("20240102T03:04:05Z");
        assert_eq!(d.timezone, "Z");
        assert_eq!(d.get_timestamp(), 1704164645);
        let d = IxrDate::new("1704164645");
        assert_eq!(d.get_iso(), "20240102T03:04:05");
    }

    #[test]
    fn request_xml() {
        assert_eq!(
            ixr_request_xml("pingback.ping", &[json!("a"), json!("b")]),
            "<?xml version=\"1.0\"?>\n<methodCall>\n<methodName>pingback.ping</methodName>\n<params>\n<param><value><string>a</string></value></param>\n<param><value><string>b</string></value></param>\n</params></methodCall>"
        );
    }
}
