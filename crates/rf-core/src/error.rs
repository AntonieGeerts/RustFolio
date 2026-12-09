//! Errors: `RfError` for control flow / infrastructure failures, `WpError` mirrors `WP_Error`.

use crate::http::Response;
use crate::Value;
use indexmap::IndexMap;

/// Infrastructure error / control-flow signal.
#[derive(Debug, thiserror::Error)]
pub enum RfError {
    /// A database error.
    #[error("database error: {0}")]
    Db(String),
    /// Stop processing and send this response (PHP `wp_die()` / `exit`).
    #[error("halt ({})", .0.status)]
    Halt(Box<Response>),
    /// A `WP_Error` that bubbled up.
    #[error("{0}")]
    Wp(Box<WpError>),
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

impl RfError {
    pub fn halt(r: Response) -> Self {
        RfError::Halt(Box::new(r))
    }
    pub fn other(s: impl Into<String>) -> Self {
        RfError::Other(s.into())
    }
}

impl From<mysql::Error> for RfError {
    fn from(e: mysql::Error) -> Self {
        RfError::Db(e.to_string())
    }
}
impl From<WpError> for RfError {
    fn from(e: WpError) -> Self {
        RfError::Wp(Box::new(e))
    }
}
impl From<std::io::Error> for RfError {
    fn from(e: std::io::Error) -> Self {
        RfError::Other(e.to_string())
    }
}

pub type RfResult<T> = Result<T, RfError>;

/// Equivalent of PHP `WP_Error`: multiple codes, each with messages and optional data.
///
/// Mirrors `class-wp-error.php` exactly, including the protected `$additional_data`
/// (data replaced by a later `add_data()` for the same code is kept and returned by
/// [`WpError::get_all_error_data`]). The `wp_error_added` action cannot fire here (no
/// request context); callers that need it fire it themselves.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WpError {
    pub errors: IndexMap<String, Vec<String>>,
    pub error_data: IndexMap<String, Value>,
    /// PHP's protected `$additional_data`: earlier data for a code, oldest first.
    pub additional_data: IndexMap<String, Vec<Value>>,
}

/// PHP `empty()` for an error code / data value.
fn php_empty(v: &Value) -> bool {
    !crate::php::truthy(v)
}

impl WpError {
    /// `new WP_Error( $code, $message )`.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let mut e = WpError::default();
        e.add(code, message, None);
        e
    }
    /// `new WP_Error( $code, $message, $data )` (an `empty()` `$data` is not stored, like PHP).
    pub fn with_data(code: impl Into<String>, message: impl Into<String>, data: Value) -> Self {
        let mut e = WpError::default();
        e.add(code, message, Some(data));
        e
    }
    /// `WP_Error::add( $code, $message, $data )`: the message is appended; a non-`empty()`
    /// `$data` goes through [`WpError::add_data`] (so earlier data for the code becomes
    /// additional data).
    pub fn add(&mut self, code: impl Into<String>, message: impl Into<String>, data: Option<Value>) {
        let code = code.into();
        self.errors.entry(code.clone()).or_default().push(message.into());
        if let Some(d) = data.filter(|d| !php_empty(d)) {
            self.add_data(d, Some(&code));
        }
    }
    /// `WP_Error::add_data( $data, $code )`: replaces the data for `code` (default: the
    /// first code); data already stored (and not `null`) is pushed to the additional data.
    pub fn add_data(&mut self, data: Value, code: Option<&str>) {
        let code = match code.filter(|c| !c.is_empty() && *c != "0") {
            Some(c) => c.to_string(),
            None => self.get_error_code().to_string(),
        };
        if let Some(old) = self.error_data.get(&code).filter(|v| !v.is_null()).cloned() {
            self.additional_data.entry(code.clone()).or_default().push(old);
        }
        self.error_data.insert(code, data);
    }
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
    pub fn get_error_code(&self) -> &str {
        self.errors.keys().next().map(String::as_str).unwrap_or("")
    }
    pub fn get_error_codes(&self) -> Vec<&str> {
        self.errors.keys().map(String::as_str).collect()
    }
    pub fn get_error_message(&self) -> &str {
        self.errors.values().next().and_then(|v| v.first()).map(String::as_str).unwrap_or("")
    }
    pub fn get_error_message_for(&self, code: &str) -> &str {
        self.errors.get(code).and_then(|v| v.first()).map(String::as_str).unwrap_or("")
    }
    pub fn get_error_messages(&self) -> Vec<&str> {
        self.errors.values().flatten().map(String::as_str).collect()
    }
    /// `get_error_messages( $code )` for one code.
    pub fn get_error_messages_for(&self, code: &str) -> Vec<&str> {
        self.errors.get(code).map(|v| v.iter().map(String::as_str).collect()).unwrap_or_default()
    }
    pub fn get_error_data(&self, code: Option<&str>) -> Option<&Value> {
        let code = code.filter(|c| !c.is_empty()).unwrap_or_else(|| self.get_error_code());
        self.error_data.get(code)
    }
    /// `WP_Error::get_all_error_data( $code )`: the additional data (oldest first), then
    /// the current data (`null` data is skipped, like PHP's `isset()`).
    pub fn get_all_error_data(&self, code: Option<&str>) -> Vec<Value> {
        let code = code.filter(|c| !c.is_empty()).unwrap_or_else(|| self.get_error_code());
        let mut data = self.additional_data.get(code).cloned().unwrap_or_default();
        if let Some(d) = self.error_data.get(code).filter(|d| !d.is_null()) {
            data.push(d.clone());
        }
        data
    }
    /// The additional (previous) data of a code, without the current data.
    pub fn get_additional_data(&self, code: &str) -> &[Value] {
        self.additional_data.get(code).map(Vec::as_slice).unwrap_or(&[])
    }
    /// `WP_Error::remove( $code )`.
    pub fn remove(&mut self, code: &str) {
        self.errors.shift_remove(code);
        self.error_data.shift_remove(code);
        self.additional_data.shift_remove(code);
    }
    /// `WP_Error::merge_from( $error )`: copies every message of every code, then every
    /// data entry (additional data included) through `add_data()`.
    pub fn merge_from(&mut self, other: &WpError) {
        Self::copy_errors(other, self);
    }
    /// `WP_Error::export_to( $error )`.
    pub fn export_to(&self, to: &mut WpError) {
        Self::copy_errors(self, to);
    }
    fn copy_errors(from: &WpError, to: &mut WpError) {
        for (code, msgs) in &from.errors {
            for m in msgs {
                to.add(code.clone(), m.clone(), None);
            }
            for d in from.get_all_error_data(Some(code)) {
                to.add_data(d, Some(code));
            }
        }
    }

    /// The `WP_Error` object as a hook value: `{"__class": "WP_Error", "errors": {code:
    /// [messages]}, "error_data": {code: data}}` plus `"additional_data"` when there is any
    /// (the shape rf-auth's `wp_error_to_value` uses; [`WpError::from_value`] reads it back).
    pub fn to_value(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("__class".into(), Value::from("WP_Error"));
        m.insert("errors".into(), self.errors_value());
        m.insert("error_data".into(), Value::Object(self.error_data.iter().map(|(k, v)| (k.clone(), v.clone())).collect()));
        if !self.additional_data.is_empty() {
            m.insert(
                "additional_data".into(),
                Value::Object(self.additional_data.iter().map(|(k, v)| (k.clone(), Value::Array(v.clone()))).collect()),
            );
        }
        Value::Object(m)
    }

    /// `json_encode( $wp_error )` / `(array) $wp_error` public properties: `{"errors": ..,
    /// "error_data": ..}`, empty arrays as `[]` like PHP.
    pub fn to_json_value(&self) -> Value {
        let errors = if self.errors.is_empty() { Value::Array(vec![]) } else { self.errors_value() };
        let data = if self.error_data.is_empty() {
            Value::Array(vec![])
        } else {
            Value::Object(self.error_data.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        };
        serde_json::json!({"errors": errors, "error_data": data})
    }

    fn errors_value(&self) -> Value {
        Value::Object(
            self.errors
                .iter()
                .map(|(k, v)| (k.clone(), Value::Array(v.iter().map(|m| Value::String(m.clone())).collect())))
                .collect(),
        )
    }

    /// `is_wp_error( $thing )` for a hook value (`__class == "WP_Error"`).
    pub fn is_wp_error(v: &Value) -> bool {
        v.get("__class").and_then(Value::as_str) == Some("WP_Error")
    }

    /// A hook value produced by [`WpError::to_value`] (or rf-auth's `wp_error_to_value`)
    /// back to a `WpError`; `None` when the value is not a `WP_Error`.
    pub fn from_value(v: &Value) -> Option<WpError> {
        if !Self::is_wp_error(v) {
            return None;
        }
        let mut e = WpError::default();
        let str_of = crate::php::to_php_string;
        if let Some(Value::Object(errs)) = v.get("errors") {
            for (code, msgs) in errs {
                let list = e.errors.entry(code.clone()).or_default();
                match msgs {
                    Value::Array(a) => list.extend(a.iter().map(str_of)),
                    Value::Object(m) => list.extend(m.values().map(str_of)),
                    other => list.push(str_of(other)),
                }
            }
        }
        if let Some(Value::Object(d)) = v.get("error_data") {
            for (code, data) in d {
                e.error_data.insert(code.clone(), data.clone());
            }
        }
        if let Some(Value::Object(d)) = v.get("additional_data") {
            for (code, list) in d {
                let items = match list {
                    Value::Array(a) => a.clone(),
                    Value::Object(m) => m.values().cloned().collect(),
                    _ => continue,
                };
                e.additional_data.insert(code.clone(), items);
            }
        }
        Some(e)
    }
}

impl From<&WpError> for Value {
    fn from(e: &WpError) -> Value {
        e.to_value()
    }
}

impl std::fmt::Display for WpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.get_error_code(), self.get_error_message())
    }
}
impl std::error::Error for WpError {}
