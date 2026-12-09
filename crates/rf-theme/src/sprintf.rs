//! PHP `sprintf()` / `vsprintf()` (used by `get_theme_mod()`, the pattern template
//! interpreter and a few markup helpers).

use rf_core::Value;
use rf_core::php::{float_to_string, to_php_string, value_intval};

/// Converts a PHP value to a float the way `(float)` does.
fn value_floatval(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::String(s) => rf_core::php::floatval(s),
        Value::Array(a) => f64::from(u8::from(!a.is_empty())),
        Value::Object(o) => f64::from(u8::from(!o.is_empty())),
    }
}

/// PHP `sprintf( $format, ...$values )`. Returns `Err` with PHP's error message when the
/// format needs more arguments than given (PHP 8 throws `ArgumentCountError`) or uses an
/// unknown conversion specifier (`ValueError`).
pub fn php_sprintf(format: &str, args: &[Value]) -> Result<String, String> {
    let bytes = format.as_bytes();
    let mut out = String::with_capacity(format.len() + 16);
    let mut i = 0;
    let mut next_arg = 0usize;
    let mut lit_start = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[lit_start..i]);
        i += 1;
        if i >= bytes.len() {
            return Err("Missing format specifier at end of string".into());
        }
        if bytes[i] == b'%' {
            out.push('%');
            i += 1;
            lit_start = i;
            continue;
        }
        // Argument number.
        let mut argnum: Option<usize> = None;
        {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i && j < bytes.len() && bytes[j] == b'$' {
                let n: usize = format[i..j].parse().unwrap_or(0);
                if n == 0 {
                    return Err("Argument number specifier must be greater than zero and less than 2147483647".into());
                }
                argnum = Some(n - 1);
                i = j + 1;
            }
        }
        // Flags.
        let mut left = false;
        let mut plus = false;
        let mut pad = ' ';
        loop {
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'-' => {
                    left = true;
                    i += 1;
                }
                b'+' => {
                    plus = true;
                    i += 1;
                }
                b'0' => {
                    pad = '0';
                    i += 1;
                }
                b' ' => {
                    pad = ' ';
                    i += 1;
                }
                b'\'' => {
                    if let Some(c) = format[i + 1..].chars().next() {
                        pad = c;
                        i += 1 + c.len_utf8();
                    } else {
                        return Err("Missing padding character".into());
                    }
                }
                _ => break,
            }
        }
        // Width.
        let mut width = 0usize;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            width = width * 10 + usize::from(bytes[i] - b'0');
            i += 1;
        }
        // Precision.
        let mut precision: Option<usize> = None;
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            let mut p = 0usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                p = p * 10 + usize::from(bytes[i] - b'0');
                i += 1;
            }
            precision = Some(p);
        }
        // Length modifiers are ignored by PHP (`l`).
        if i < bytes.len() && bytes[i] == b'l' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err("Missing format specifier at end of string".into());
        }
        let spec = bytes[i];
        i += 1;
        lit_start = i;
        let idx = match argnum {
            Some(n) => n,
            None => {
                let n = next_arg;
                next_arg += 1;
                n
            }
        };
        let Some(arg) = args.get(idx) else {
            return Err(format!("{} arguments are required, {} given", idx + 2, args.len() + 1));
        };
        let body: String = match spec {
            b's' => {
                let s = to_php_string(arg);
                match precision {
                    Some(p) => s.chars().take(p).collect(),
                    None => s,
                }
            }
            b'd' | b'i' => {
                let n = value_intval(arg);
                if plus && n >= 0 { format!("+{n}") } else { n.to_string() }
            }
            b'u' => {
                let n = value_intval(arg);
                (n as u64).to_string()
            }
            b'c' => {
                let n = value_intval(arg) as u8;
                char::from(n).to_string()
            }
            b'x' => format!("{:x}", value_intval(arg)),
            b'X' => format!("{:X}", value_intval(arg)),
            b'o' => format!("{:o}", value_intval(arg)),
            b'b' => format!("{:b}", value_intval(arg)),
            b'f' | b'F' => {
                let f = value_floatval(arg);
                let p = precision.unwrap_or(6);
                let s = format!("{f:.p$}");
                if plus && f >= 0.0 { format!("+{s}") } else { s }
            }
            b'e' | b'E' => {
                let f = value_floatval(arg);
                let p = precision.unwrap_or(6);
                let s = format!("{f:.p$e}");
                // PHP prints the exponent with a sign and at least one digit: 1.0e+3.
                let s = match s.split_once('e') {
                    Some((m, e)) => {
                        let (sign, digits) = match e.strip_prefix('-') {
                            Some(d) => ('-', d),
                            None => ('+', e),
                        };
                        format!("{m}e{sign}{digits}")
                    }
                    None => s,
                };
                if spec == b'E' { s.to_uppercase() } else { s }
            }
            b'g' | b'G' => float_to_string(value_floatval(arg)),
            _ => return Err(format!("Unknown format specifier \"{}\"", spec as char)),
        };
        let len = body.chars().count();
        if len >= width {
            out.push_str(&body);
        } else {
            let fill: String = std::iter::repeat_n(pad, width - len).collect();
            if left {
                out.push_str(&body);
                // PHP pads left-justified numbers with spaces only when the pad char is '0'.
                if pad == '0' && matches!(spec, b'd' | b'i' | b'u' | b'f' | b'F' | b'e' | b'E') {
                    out.push_str(&" ".repeat(width - len));
                } else {
                    out.push_str(&fill);
                }
            } else if pad == '0' && (body.starts_with('-') || body.starts_with('+')) && matches!(spec, b'd' | b'i' | b'f' | b'F' | b'e' | b'E') {
                let (sign, rest) = body.split_at(1);
                out.push_str(sign);
                out.push_str(&fill);
                out.push_str(rest);
            } else {
                out.push_str(&fill);
                out.push_str(&body);
            }
        }
    }
    out.push_str(&format[lit_start..]);
    Ok(out)
}

/// `sprintf()` with string arguments, returning the format unchanged on error (WordPress
/// callers never pass malformed formats; this keeps request paths panic-free).
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let vals: Vec<Value> = args.iter().map(|s| Value::String((*s).to_string())).collect();
    php_sprintf(format, &vals).unwrap_or_else(|e| {
        tracing::warn!("sprintf(): {e}");
        String::new()
    })
}

/// PHP `vsprintf( $format, $values )`.
pub fn vsprintf(format: &str, args: &[Value]) -> Result<String, String> {
    php_sprintf(format, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::json;

    #[test]
    fn formats_like_php() {
        assert_eq!(php_sprintf("%s-%s", &[json!("a"), json!(2)]).unwrap(), "a-2");
        assert_eq!(php_sprintf("%2$s %1$s", &[json!("a"), json!("b")]).unwrap(), "b a");
        assert_eq!(php_sprintf("%d%%", &[json!("12abc")]).unwrap(), "12%");
        assert_eq!(php_sprintf("%05d", &[json!(-42)]).unwrap(), "-0042");
        assert_eq!(php_sprintf("%-4s|", &[json!("x")]).unwrap(), "x   |");
        assert_eq!(php_sprintf("%'*6s", &[json!("x")]).unwrap(), "*****x");
        assert_eq!(php_sprintf("%.2f", &[json!(1.005)]).unwrap(), "1.00");
        assert_eq!(php_sprintf("%.3s", &[json!("abcdef")]).unwrap(), "abc");
        assert!(php_sprintf("%s %s", &[json!("a")]).is_err());
        assert_eq!(sprintf("%1$s/x/%2$s", &["t", "s"]), "t/x/s");
    }
}
