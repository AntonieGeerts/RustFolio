//! Port of `wp-includes/pomo/plural-forms.php` (`Plural_Forms`): a shunting-yard parser
//! and evaluator for gettext `Plural-Forms` expressions, with PHP's value semantics
//! (comparisons yield booleans, `==`/`!=` are strict `===`/`!==`).

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Var,
    Value(i64),
    Op(&'static str),
}

/// A PHP scalar on the evaluation stack (ints and the booleans comparisons produce).
#[derive(Debug, Clone, Copy, PartialEq)]
enum PVal {
    Int(i64),
    Bool(bool),
    /// `array_pop()` on an empty stack.
    Null,
}

impl PVal {
    fn truthy(self) -> bool {
        match self {
            PVal::Int(i) => i != 0,
            PVal::Bool(b) => b,
            PVal::Null => false,
        }
    }
    fn int(self) -> i64 {
        match self {
            PVal::Int(i) => i,
            PVal::Bool(b) => b as i64,
            PVal::Null => 0,
        }
    }
    /// PHP 8 loose comparison ordering (`<=>`) between int/bool.
    fn cmp(self, other: PVal) -> std::cmp::Ordering {
        match (self, other) {
            (PVal::Int(a), PVal::Int(b)) => a.cmp(&b),
            _ => self.truthy().cmp(&other.truthy()),
        }
    }
}

/// Error raised while parsing or evaluating a plural expression (PHP `Exception`).
#[derive(Debug, Clone, PartialEq)]
pub struct PluralFormsError(pub String);

impl std::fmt::Display for PluralFormsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PluralFormsError {}

fn precedence(op: &str) -> Option<u8> {
    Some(match op {
        "%" => 6,
        "<" | "<=" | ">" | ">=" => 5,
        "==" | "!=" => 4,
        "&&" => 3,
        "||" => 2,
        "?:" | "?" => 1,
        "(" | ")" => 0,
        _ => return None,
    })
}

fn intern(op: &str) -> &'static str {
    match op {
        "%" => "%",
        "<" => "<",
        "<=" => "<=",
        ">" => ">",
        ">=" => ">=",
        "==" => "==",
        "!=" => "!=",
        "&&" => "&&",
        "||" => "||",
        "?:" => "?:",
        "?" => "?",
        "(" => "(",
        _ => ")",
    }
}

const OP_CHARS: &[u8] = b"|&><!=%?:";

/// `Plural_Forms` — a compiled plural-forms expression.
#[derive(Debug)]
pub struct PluralForms {
    tokens: Vec<Token>,
    cache: Mutex<HashMap<i64, i64>>,
}

impl Clone for PluralForms {
    fn clone(&self) -> Self {
        PluralForms { tokens: self.tokens.clone(), cache: Mutex::new(HashMap::new()) }
    }
}

impl PluralForms {
    /// `new Plural_Forms( $str )`; errors where PHP throws.
    pub fn new(s: &str) -> Result<PluralForms, PluralFormsError> {
        let tokens = Self::parse(s)?;
        Ok(PluralForms { tokens, cache: Mutex::new(HashMap::new()) })
    }

    fn parse(s: &str) -> Result<Vec<Token>, PluralFormsError> {
        let b = s.as_bytes();
        let len = b.len();
        let mut pos = 0;
        let mut output: Vec<Token> = Vec::new();
        let mut stack: Vec<&'static str> = Vec::new();
        while pos < len {
            let next = b[pos];
            match next {
                b' ' | b'\t' => pos += 1,
                b'n' => {
                    output.push(Token::Var);
                    pos += 1;
                }
                b'(' => {
                    stack.push("(");
                    pos += 1;
                }
                b')' => {
                    let mut found = false;
                    while let Some(&o2) = stack.last() {
                        if o2 != "(" {
                            output.push(Token::Op(stack.pop().unwrap_or(")")));
                            continue;
                        }
                        stack.pop();
                        found = true;
                        break;
                    }
                    if !found {
                        return Err(PluralFormsError("Mismatched parentheses".into()));
                    }
                    pos += 1;
                }
                b'|' | b'&' | b'>' | b'<' | b'!' | b'=' | b'%' | b'?' => {
                    let end = b[pos..].iter().take_while(|c| OP_CHARS.contains(c)).count();
                    let operator = &s[pos..pos + end];
                    let Some(prec) = precedence(operator) else {
                        return Err(PluralFormsError(format!("Unknown operator \"{operator}\"")));
                    };
                    let operator = intern(operator);
                    while let Some(&o2) = stack.last() {
                        let p2 = precedence(o2).unwrap_or(0);
                        if operator == "?:" || operator == "?" {
                            if prec >= p2 {
                                break;
                            }
                        } else if prec > p2 {
                            break;
                        }
                        output.push(Token::Op(stack.pop().unwrap_or(")")));
                    }
                    stack.push(operator);
                    pos += end;
                }
                b':' => {
                    let mut found = false;
                    let mut s_pos = stack.len() as isize - 1;
                    while s_pos >= 0 {
                        let o2 = stack[s_pos as usize];
                        if o2 != "?" {
                            output.push(Token::Op(stack.pop().unwrap_or(")")));
                            s_pos -= 1;
                            continue;
                        }
                        stack[s_pos as usize] = "?:";
                        found = true;
                        break;
                    }
                    if !found {
                        return Err(PluralFormsError("Missing starting \"?\" ternary operator".into()));
                    }
                    pos += 1;
                }
                c if c.is_ascii_digit() => {
                    let span = b[pos..].iter().take_while(|c| c.is_ascii_digit()).count();
                    let v = rf_core::php::intval(&s[pos..pos + span]);
                    output.push(Token::Value(v));
                    pos += span;
                }
                _ => {
                    // PHP's substr( $str, $pos, 1 ) reports a single byte.
                    return Err(PluralFormsError(format!("Unknown symbol \"{}\"", next as char)));
                }
            }
        }
        while let Some(o2) = stack.pop() {
            if o2 == "(" || o2 == ")" {
                return Err(PluralFormsError("Mismatched parentheses".into()));
            }
            output.push(Token::Op(o2));
        }
        Ok(output)
    }

    /// `Plural_Forms::get( $num )` (memoized).
    pub fn get(&self, num: i64) -> Result<i64, PluralFormsError> {
        if let Ok(c) = self.cache.lock()
            && let Some(v) = c.get(&num) {
                return Ok(*v);
            }
        let v = self.execute(num)?;
        if let Ok(mut c) = self.cache.lock()
            && c.len() < 10_000 {
                c.insert(num, v);
            }
        Ok(v)
    }

    /// `Plural_Forms::execute( $n )`.
    pub fn execute(&self, n: i64) -> Result<i64, PluralFormsError> {
        let mut stack: Vec<PVal> = Vec::new();
        // PHP's array_pop() yields null on an empty stack (no error).
        let pop = |stack: &mut Vec<PVal>| stack.pop().unwrap_or(PVal::Null);
        for t in &self.tokens {
            match t {
                Token::Var => stack.push(PVal::Int(n)),
                Token::Value(v) => stack.push(PVal::Int(*v)),
                Token::Op(op) => {
                    if *op == "?:" {
                        let v3 = pop(&mut stack);
                        let v2 = pop(&mut stack);
                        let v1 = pop(&mut stack);
                        stack.push(if v1.truthy() { v2 } else { v3 });
                        continue;
                    }
                    let v2 = pop(&mut stack);
                    let v1 = pop(&mut stack);
                    let r = match *op {
                        "%" => {
                            let d = v2.int();
                            if d == 0 {
                                return Err(PluralFormsError("Modulo by zero".into()));
                            }
                            PVal::Int(v1.int().wrapping_rem(d))
                        }
                        "||" => PVal::Bool(v1.truthy() || v2.truthy()),
                        "&&" => PVal::Bool(v1.truthy() && v2.truthy()),
                        "<" => PVal::Bool(v1.cmp(v2).is_lt()),
                        "<=" => PVal::Bool(v1.cmp(v2).is_le()),
                        ">" => PVal::Bool(v1.cmp(v2).is_gt()),
                        ">=" => PVal::Bool(v1.cmp(v2).is_ge()),
                        "!=" => PVal::Bool(v1 != v2),
                        "==" => PVal::Bool(v1 == v2),
                        other => return Err(PluralFormsError(format!("Unknown operator \"{other}\""))),
                    };
                    stack.push(r);
                }
            }
        }
        if stack.len() != 1 {
            return Err(PluralFormsError("Too many values remaining on the stack".into()));
        }
        Ok(stack[0].int())
    }
}

/// `get_plural_expression_from_header()` / `Gettext_Translations::nplurals_and_expression_from_header()`:
/// parses `nplurals=N; plural=EXPR` (note the required whitespace after `;`),
/// falling back to `(2, "n != 1")`.
pub fn nplurals_and_expression_from_header(header: &str) -> (i64, String) {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"^\s*nplurals\s*=\s*(\d+)\s*;\s+plural\s*=\s*(.+)\n?$").unwrap()
    });
    // PHP's `$` also matches before a final newline; `.` does not match newlines.
    if let Some(c) = RE.captures(header) {
        let expr = c[2].to_string();
        if !expr.contains('\n') {
            return (rf_core::php::intval(&c[1]), php_trim(&expr).to_string());
        }
    }
    (2, "n != 1".to_string())
}

/// PHP `trim()` default character set.
pub(crate) fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// `make_plural_form_function()`: compiles the expression (after `rtrim( $expression, ';' )`),
/// falling back to `n != 1` on parse errors.
pub fn make_plural_form_function(expression: &str) -> PluralForms {
    match PluralForms::new(expression.trim_end_matches(';')) {
        Ok(p) => p,
        Err(_) => PluralForms::new("n != 1").expect("default plural expression"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_common_expressions() {
        let en = PluralForms::new("n != 1").unwrap();
        assert_eq!(en.get(1).unwrap(), 0);
        assert_eq!(en.get(0).unwrap(), 1);
        assert_eq!(en.get(5).unwrap(), 1);
        let ru = PluralForms::new(
            "(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2)",
        )
        .unwrap();
        let got: Vec<i64> = [1, 2, 5, 11, 21, 22, 25, 111, 112].iter().map(|n| ru.get(*n).unwrap()).collect();
        assert_eq!(got, vec![0, 1, 2, 2, 0, 1, 2, 2, 2]);
        let ar = PluralForms::new(
            "n==0 ? 0 : n==1 ? 1 : n==2 ? 2 : n%100>=3 && n%100<=10 ? 3 : n%100>=11 && n%100<=99 ? 4 : 5",
        )
        .unwrap();
        let got: Vec<i64> = [0, 1, 2, 3, 11, 100, 102].iter().map(|n| ar.get(*n).unwrap()).collect();
        assert_eq!(got, vec![0, 1, 2, 3, 4, 5, 5]);
        let fr = PluralForms::new("n > 1").unwrap();
        assert_eq!(fr.get(0).unwrap(), 0);
        assert_eq!(fr.get(2).unwrap(), 1);
        let ja = PluralForms::new("0").unwrap();
        assert_eq!(ja.get(7).unwrap(), 0);
    }

    #[test]
    fn strict_comparison_semantics() {
        // (n > 1) is a bool; bool !== int 0 is always true in PHP.
        let p = PluralForms::new("(n > 1) != 0").unwrap();
        assert_eq!(p.get(0).unwrap(), 1);
    }

    #[test]
    fn parse_errors() {
        assert!(PluralForms::new("n +").is_err());
        assert!(PluralForms::new("(n").is_err());
        assert!(PluralForms::new("n : 1").is_err());
        assert!(PluralForms::new("n === 1").is_err());
        assert_eq!(make_plural_form_function("bogus +").get(1).unwrap(), 0);
    }

    #[test]
    fn header_parsing() {
        assert_eq!(nplurals_and_expression_from_header("nplurals=2; plural=n != 1;"), (2, "n != 1;".to_string()));
        assert_eq!(nplurals_and_expression_from_header("nplurals=2;plural=n != 1;"), (2, "n != 1".to_string()));
        assert_eq!(nplurals_and_expression_from_header(" nplurals = 3 ;  plural = (n==1 ? 0 : 1) "), (3, "(n==1 ? 0 : 1)".to_string()));
    }
}
