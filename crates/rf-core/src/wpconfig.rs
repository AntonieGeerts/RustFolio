//! A small evaluator for the subset of PHP found in `wp-config.php` files.
//!
//! RustFolio never runs PHP, but real-world configuration files are more than a list of
//! `define( 'X', 'literal' )` lines. The official Docker image's `wp-config-docker.php`
//! uses `getenv_docker()`, Bedrock-style configs use `getenv()` / `$_ENV`, and many sites
//! compute paths with `__DIR__` / `dirname( __FILE__ )` and concatenation. This module
//! evaluates, in source order:
//!
//! * `define( NAME, expr )` (first definition wins, as in PHP),
//! * `$var = expr;` (top-level variables, e.g. `$table_prefix`),
//! * `eval( expr )` when `expr` resolves to a string (the Docker image's
//!   `WORDPRESS_CONFIG_EXTRA`), by evaluating that string as PHP code,
//!
//! where `expr` may use string/number/bool/null literals, constants defined earlier,
//! `__DIR__`, `__FILE__`, `ABSPATH`, `PHP_EOL`, `DIRECTORY_SEPARATOR`, variables assigned
//! earlier, `$_ENV['X']` / `$_SERVER['X']`, the functions `getenv()`, `getenv_docker()`,
//! `dirname()`, `defined()`, `constant()`, `trim()`/`rtrim()`/`ltrim()`, `strtolower()`,
//! `strtoupper()`, `intval()`, `boolval()`, `filter_var( x, FILTER_VALIDATE_BOOLEAN )`,
//! the operators `.`, `??`, `?:`, `? :`, `!`, `||`, `&&`, `or`, `and`, `==`, `!=`, `===`,
//! `!==`, casts `(bool)` `(int)` `(string)`, parentheses and `@`.
//!
//! Function bodies are skipped. Conditionals are not evaluated: a `define()` inside an `if`
//! block counts as executed (PHP's `if ( ! defined( 'ABSPATH' ) )` idiom works because the
//! first definition wins). Anything else that cannot be evaluated makes the value
//! *unresolved*; [`crate::Config::validate`] refuses to start when a database setting or a
//! secret key is unresolved instead of silently falling back to a default.

use indexmap::IndexMap;
use std::path::Path;

/// A PHP value as far as wp-config.php needs it.
#[derive(Debug, Clone, PartialEq)]
pub enum PhpVal {
    Str(String),
    /// A number literal, kept verbatim (`0644` stays `"0644"`, like the previous reader).
    Num(String),
    Int(i64),
    Bool(bool),
    Null,
    /// Could not be evaluated; the reason.
    Unresolved(String),
}

impl PhpVal {
    /// PHP truthiness (`Unresolved` → `None`).
    pub fn truthy(&self) -> Option<bool> {
        Some(match self {
            PhpVal::Str(s) => !(s.is_empty() || s == "0"),
            PhpVal::Num(n) => n.parse::<f64>().map(|f| f != 0.0).unwrap_or(true),
            PhpVal::Int(i) => *i != 0,
            PhpVal::Bool(b) => *b,
            PhpVal::Null => false,
            PhpVal::Unresolved(_) => return None,
        })
    }
    /// `(string)` conversion; `true` → `"1"`, `false`/`null` → `""`.
    pub fn to_php_string(&self) -> Option<String> {
        Some(match self {
            PhpVal::Str(s) | PhpVal::Num(s) => s.clone(),
            PhpVal::Int(i) => i.to_string(),
            PhpVal::Bool(true) => "1".into(),
            PhpVal::Bool(false) | PhpVal::Null => String::new(),
            PhpVal::Unresolved(_) => return None,
        })
    }
    fn is_unresolved(&self) -> bool {
        matches!(self, PhpVal::Unresolved(_))
    }
}

/// The result of evaluating a configuration file.
#[derive(Debug, Default, Clone)]
pub struct Evaluated {
    /// `define()`d constants in definition order.
    pub constants: IndexMap<String, PhpVal>,
    /// Top-level variables (`$table_prefix` …).
    pub vars: IndexMap<String, PhpVal>,
}

/// Environment lookup used by `getenv()` (injectable for tests).
pub type EnvFn<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process environment.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())
}

/// Evaluate `src` (the text of `file`). `abspath` is the web root (`ABSPATH` before
/// wp-config.php defines it, as wp-load.php does).
pub fn evaluate(src: &str, file: &Path, abspath: &Path, env: EnvFn<'_>) -> Evaluated {
    let mut ev = Evaluator { out: Evaluated::default(), file, abspath, env, depth: 0 };
    ev.run(src);
    ev.out
}

// ---------------------------------------------------------------------------------------
// Tokenizer.

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Str(String),
    /// A double-quoted string with `$` interpolation (not evaluated).
    Interp,
    Num(String),
    Ident(String),
    Var(String),
    Op(&'static str),
    Other,
}

const OPS: &[&str] = &[
    "===", "!==", "??", "?:", "==", "!=", "||", "&&", "->", "::", "=>", ".=", "(", ")", "[", "]", "{", "}", ",", ";", ".", "?",
    ":", "!", "=", "@", "-", "+",
];

fn tokenize(src: &str) -> Vec<Tok> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"<?php") {
            i += 5;
        } else if b[i..].starts_with(b"<?=") || b[i..].starts_with(b"<?") {
            i += 2;
        } else if b[i..].starts_with(b"?>") {
            // Inline HTML until the next opening tag.
            out.push(Tok::Op(";"));
            i = src[i..].find("<?").map(|p| i + p).unwrap_or(b.len());
        } else if b[i..].starts_with(b"//") || (c == b'#' && !b[i..].starts_with(b"#[")) {
            while i < b.len() && b[i] != b'\n' {
                if b[i..].starts_with(b"?>") {
                    break;
                }
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i = src[i + 2..].find("*/").map(|p| i + 2 + p + 2).unwrap_or(b.len());
        } else if c == b'\'' {
            let mut s = Vec::new();
            i += 1;
            while i < b.len() && b[i] != b'\'' {
                if b[i] == b'\\' && i + 1 < b.len() && (b[i + 1] == b'\'' || b[i + 1] == b'\\') {
                    i += 1;
                }
                s.push(b[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(String::from_utf8_lossy(&s).into_owned()));
        } else if c == b'"' {
            let mut s = Vec::new();
            let mut interp = false;
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                    match b[i] {
                        b'n' => s.push(b'\n'),
                        b't' => s.push(b'\t'),
                        b'r' => s.push(b'\r'),
                        b'v' => s.push(0x0b),
                        b'e' => s.push(0x1b),
                        b'f' => s.push(0x0c),
                        b'0' => s.push(0),
                        b'\\' | b'"' | b'$' => s.push(b[i]),
                        o => {
                            s.push(b'\\');
                            s.push(o);
                        }
                    }
                } else {
                    if b[i] == b'$' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'_' || *n == b'{')
                        || (b[i] == b'{' && b.get(i + 1) == Some(&b'$'))
                    {
                        interp = true;
                    }
                    s.push(b[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(if interp { Tok::Interp } else { Tok::Str(String::from_utf8_lossy(&s).into_owned()) });
        } else if c.is_ascii_digit() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Num(src[start..i].to_string()));
        } else if c == b'$' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'_') {
            let start = i + 1;
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Var(src[start..i].to_string()));
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'\\' || c >= 0x80 {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'\\' || b[i] >= 0x80) {
                i += 1;
            }
            // `\getenv` (namespaced call) → `getenv`.
            out.push(Tok::Ident(src[start..i].trim_start_matches('\\').to_string()));
        } else if let Some(op) = OPS.iter().find(|op| b[i..].starts_with(op.as_bytes())) {
            i += op.len();
            out.push(Tok::Op(op));
        } else {
            // Advance one whole character.
            i += src[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            out.push(Tok::Other);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Evaluator.

struct Evaluator<'a> {
    out: Evaluated,
    file: &'a Path,
    abspath: &'a Path,
    env: EnvFn<'a>,
    /// `eval()` nesting.
    depth: usize,
}

fn unresolved(why: impl Into<String>) -> PhpVal {
    PhpVal::Unresolved(why.into())
}

fn ident_is(t: Option<&Tok>, name: &str) -> bool {
    matches!(t, Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(name))
}

fn dirname(path: &str, levels: i64) -> String {
    let mut p = path.to_string();
    for _ in 0..levels.max(1) {
        let trimmed = p.trim_end_matches('/');
        if trimmed.is_empty() {
            return if p.starts_with('/') { "/".into() } else { ".".into() };
        }
        p = match trimmed.rfind('/') {
            Some(0) => "/".into(),
            Some(i) => trimmed[..i].trim_end_matches('/').to_string(),
            None => ".".into(),
        };
        if p.is_empty() {
            p = "/".into();
        }
    }
    p
}

impl Evaluator<'_> {
    fn run(&mut self, src: &str) {
        let toks = tokenize(src);
        let mut i = 0;
        while i < toks.len() {
            let start = i;
            match &toks[i] {
                Tok::Ident(f) if f.eq_ignore_ascii_case("function") => {
                    i = skip_function(&toks, i);
                    continue;
                }
                Tok::Ident(f) if f.eq_ignore_ascii_case("define") && toks.get(i + 1) == Some(&Tok::Op("(")) => {
                    let mut p = Parser { t: &toks, i: i + 2 };
                    let name = self.expr(&mut p);
                    if p.eat(",") {
                        let val = self.expr(&mut p);
                        if p.eat(",") {
                            let _ = self.expr(&mut p);
                        }
                        if p.eat(")")
                            && let Some(name) = name.to_php_string()
                            && !self.out.constants.contains_key(&name)
                        {
                            self.out.constants.insert(name, val);
                        }
                    }
                    i = p.i.max(start + 1);
                    continue;
                }
                Tok::Ident(f) if f.eq_ignore_ascii_case("eval") && toks.get(i + 1) == Some(&Tok::Op("(")) => {
                    let mut p = Parser { t: &toks, i: i + 2 };
                    let code = self.expr(&mut p);
                    if p.eat(")")
                        && let PhpVal::Str(code) = code
                        && self.depth < 8
                    {
                        self.depth += 1;
                        self.run(&code);
                        self.depth -= 1;
                    }
                    i = p.i.max(start + 1);
                    continue;
                }
                Tok::Var(name) if toks.get(i + 1) == Some(&Tok::Op("=")) => {
                    let name = name.clone();
                    let mut p = Parser { t: &toks, i: i + 2 };
                    let val = self.expr(&mut p);
                    self.out.vars.insert(name, val);
                    i = p.i.max(start + 1);
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn constant(&self, name: &str) -> PhpVal {
        if let Some(v) = self.out.constants.get(name) {
            return v.clone();
        }
        match name {
            "ABSPATH" => PhpVal::Str(format!("{}/", self.abspath.to_string_lossy().trim_end_matches('/'))),
            "PHP_EOL" => PhpVal::Str("\n".into()),
            "DIRECTORY_SEPARATOR" => PhpVal::Str("/".into()),
            "FILTER_VALIDATE_BOOLEAN" | "FILTER_VALIDATE_BOOL" => PhpVal::Int(258),
            "FILTER_NULL_ON_FAILURE" => PhpVal::Int(134_217_728),
            "__DIR__" => PhpVal::Str(self.file.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into())),
            "__FILE__" => PhpVal::Str(self.file.to_string_lossy().into_owned()),
            _ => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "true" => PhpVal::Bool(true),
                    "false" => PhpVal::Bool(false),
                    "null" => PhpVal::Null,
                    _ => unresolved(format!("undefined constant {name}")),
                }
            }
        }
    }

    fn getenv(&self, name: &PhpVal) -> PhpVal {
        match name.to_php_string() {
            Some(n) => match (self.env)(&n) {
                Some(v) => PhpVal::Str(v),
                None => PhpVal::Bool(false),
            },
            None => name.clone(),
        }
    }

    /// The Docker image's `getenv_docker( $env, $default )`: `$env_FILE` (file contents
    /// without trailing newlines), then `$env`, then `$default`.
    fn getenv_docker(&self, name: &PhpVal, default: PhpVal) -> PhpVal {
        let Some(n) = name.to_php_string() else { return name.clone() };
        if let Some(f) = (self.env)(&format!("{n}_FILE")).filter(|f| !f.is_empty() && f != "0") {
            return match std::fs::read_to_string(&f) {
                Ok(s) => PhpVal::Str(s.trim_end_matches(['\r', '\n']).to_string()),
                Err(e) => unresolved(format!("getenv_docker('{n}'): cannot read {n}_FILE {f}: {e}")),
            };
        }
        match (self.env)(&n) {
            Some(v) => PhpVal::Str(v),
            None => default,
        }
    }

    fn call(&mut self, name: &str, args: Vec<PhpVal>) -> PhpVal {
        let lname = name.to_ascii_lowercase();
        // Every function here propagates unresolved arguments, except defined().
        if lname != "defined"
            && let Some(u) = args.iter().find(|a| a.is_unresolved())
        {
            return u.clone();
        }
        let arg = |i: usize| args.get(i).cloned().unwrap_or(PhpVal::Null);
        let s = |i: usize| args.get(i).and_then(PhpVal::to_php_string).unwrap_or_default();
        match lname.as_str() {
            "getenv" if !args.is_empty() => self.getenv(&arg(0)),
            "getenv_docker" if args.len() >= 2 => self.getenv_docker(&arg(0), arg(1)),
            "dirname" if !args.is_empty() => {
                let levels = match args.get(1) {
                    Some(PhpVal::Num(n)) => n.parse().unwrap_or(1),
                    Some(PhpVal::Int(n)) => *n,
                    _ => 1,
                };
                PhpVal::Str(dirname(&s(0), levels))
            }
            "defined" if !args.is_empty() => match args[0].to_php_string() {
                Some(n) => PhpVal::Bool(self.out.constants.contains_key(&n) || n == "ABSPATH"),
                None => args[0].clone(),
            },
            "constant" if !args.is_empty() => self.constant(&s(0)),
            "trim" | "rtrim" | "chop" | "ltrim" if !args.is_empty() => {
                let v = s(0);
                let set: Vec<char> = match args.get(1) {
                    Some(c) => c.to_php_string().unwrap_or_default().chars().collect(),
                    None => vec![' ', '\t', '\n', '\r', '\0', '\x0B'],
                };
                PhpVal::Str(match lname.as_str() {
                    "trim" => v.trim_matches(set.as_slice()).to_string(),
                    "ltrim" => v.trim_start_matches(set.as_slice()).to_string(),
                    _ => v.trim_end_matches(set.as_slice()).to_string(),
                })
            }
            "strtolower" if !args.is_empty() => PhpVal::Str(s(0).to_ascii_lowercase()),
            "strtoupper" if !args.is_empty() => PhpVal::Str(s(0).to_ascii_uppercase()),
            "intval" if !args.is_empty() => PhpVal::Int(crate::php::intval(&s(0))),
            "boolval" if !args.is_empty() => PhpVal::Bool(arg(0).truthy().unwrap_or(false)),
            "filter_var" if args.len() >= 2 && matches!(arg(1), PhpVal::Int(258)) => {
                let v = s(0).trim().to_ascii_lowercase();
                match v.as_str() {
                    "1" | "true" | "on" | "yes" => PhpVal::Bool(true),
                    "0" | "false" | "off" | "no" | "" => PhpVal::Bool(false),
                    _ => PhpVal::Bool(false),
                }
            }
            _ => unresolved(format!("unsupported function {name}()")),
        }
    }

    // Precedence (low → high): ternary / ?: , ??, or, and, ||, &&, == != === !==, ., unary.
    fn expr(&mut self, p: &mut Parser) -> PhpVal {
        let cond = self.coalesce(p);
        if p.eat("?:") {
            let other = self.expr(p);
            return match cond.truthy() {
                Some(true) => cond,
                Some(false) => other,
                None => cond,
            };
        }
        if p.eat("?") {
            let a = self.expr(p);
            if !p.eat(":") {
                return unresolved("malformed ternary");
            }
            let b = self.expr(p);
            return match cond.truthy() {
                Some(true) => a,
                Some(false) => b,
                None => cond,
            };
        }
        cond
    }

    fn coalesce(&mut self, p: &mut Parser) -> PhpVal {
        let left = self.logical(p);
        if p.eat("??") {
            let right = self.coalesce(p);
            return match left {
                PhpVal::Null => right,
                l => l,
            };
        }
        left
    }

    fn logical(&mut self, p: &mut Parser) -> PhpVal {
        let mut left = self.comparison(p);
        loop {
            let op = if p.eat("||") || p.eat_ident("or") {
                true
            } else if p.eat("&&") || p.eat_ident("and") {
                false
            } else {
                return left;
            };
            let right = self.comparison(p);
            left = match (left.truthy(), right.truthy()) {
                (Some(a), Some(b)) => PhpVal::Bool(if op { a || b } else { a && b }),
                (Some(true), None) if op => PhpVal::Bool(true),
                (Some(false), None) if !op => PhpVal::Bool(false),
                (None, _) => left,
                (_, None) => right,
            };
        }
    }

    fn comparison(&mut self, p: &mut Parser) -> PhpVal {
        let left = self.concat(p);
        let op = ["===", "!==", "==", "!="].into_iter().find(|op| p.eat(op));
        let Some(op) = op else { return left };
        let right = self.concat(p);
        if left.is_unresolved() {
            return left;
        }
        if right.is_unresolved() {
            return right;
        }
        let eq = match op {
            "===" | "!==" => left == right,
            _ => match (left.to_php_string(), right.to_php_string()) {
                (Some(a), Some(b)) => match (&left, &right) {
                    (PhpVal::Bool(_), _) | (_, PhpVal::Bool(_)) | (PhpVal::Null, _) | (_, PhpVal::Null) => {
                        left.truthy() == right.truthy()
                    }
                    _ => a == b,
                },
                _ => false,
            },
        };
        PhpVal::Bool(if op.starts_with('!') { !eq } else { eq })
    }

    fn concat(&mut self, p: &mut Parser) -> PhpVal {
        let mut left = self.unary(p);
        while p.eat(".") {
            let right = self.unary(p);
            left = match (left.to_php_string(), right.to_php_string()) {
                (Some(a), Some(b)) => PhpVal::Str(a + &b),
                (None, _) => left,
                (_, None) => right,
            };
        }
        left
    }

    fn unary(&mut self, p: &mut Parser) -> PhpVal {
        if p.eat("!") {
            let v = self.unary(p);
            return match v.truthy() {
                Some(b) => PhpVal::Bool(!b),
                None => v,
            };
        }
        if p.eat("@") {
            // `@getenv(...)`: error suppression.
            return self.unary(p);
        }
        // Casts.
        if p.peek() == Some(&Tok::Op("("))
            && let Some(Tok::Ident(t)) = p.t.get(p.i + 1)
            && p.t.get(p.i + 2) == Some(&Tok::Op(")"))
        {
            let t = t.to_ascii_lowercase();
            if matches!(t.as_str(), "bool" | "boolean" | "int" | "integer" | "string") {
                p.i += 3;
                let v = self.unary(p);
                if v.is_unresolved() {
                    return v;
                }
                return match t.as_str() {
                    "bool" | "boolean" => PhpVal::Bool(v.truthy().unwrap_or(false)),
                    "int" | "integer" => PhpVal::Int(crate::php::intval(&v.to_php_string().unwrap_or_default())),
                    _ => PhpVal::Str(v.to_php_string().unwrap_or_default()),
                };
            }
        }
        self.primary(p)
    }

    fn primary(&mut self, p: &mut Parser) -> PhpVal {
        let Some(t) = p.t.get(p.i).cloned() else { return unresolved("unexpected end of file") };
        p.i += 1;
        match t {
            Tok::Str(s) => PhpVal::Str(s),
            Tok::Num(n) => PhpVal::Num(n),
            Tok::Interp => unresolved("string with variable interpolation"),
            Tok::Op("(") => {
                let v = self.expr(p);
                if p.eat(")") { v } else { unresolved("unbalanced parentheses") }
            }
            Tok::Op("-") => match self.unary(p) {
                PhpVal::Num(n) => PhpVal::Num(format!("-{n}")),
                PhpVal::Int(i) => PhpVal::Int(-i),
                v => unresolved(format!("cannot negate {v:?}")),
            },
            Tok::Ident(name) => {
                if p.peek() == Some(&Tok::Op("(")) {
                    p.i += 1;
                    let mut args = Vec::new();
                    if !p.eat(")") {
                        loop {
                            args.push(self.expr(p));
                            if p.eat(",") {
                                continue;
                            }
                            if p.eat(")") {
                                break;
                            }
                            return unresolved(format!("malformed call to {name}()"));
                        }
                    }
                    self.call(&name, args)
                } else {
                    self.constant(&name)
                }
            }
            Tok::Var(v) => {
                if (v == "_ENV" || v == "_SERVER") && p.eat("[") {
                    let key = self.expr(p);
                    if !p.eat("]") {
                        return unresolved("malformed array access");
                    }
                    return match key.to_php_string() {
                        Some(k) => (self.env)(&k).map(PhpVal::Str).unwrap_or(PhpVal::Null),
                        None => key,
                    };
                }
                match self.out.vars.get(&v) {
                    Some(val) => val.clone(),
                    None => unresolved(format!("undefined variable ${v}")),
                }
            }
            other => unresolved(format!("unsupported expression {other:?}")),
        }
    }
}

struct Parser<'t> {
    t: &'t [Tok],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.t.get(self.i), Some(Tok::Op(o)) if *o == op) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_ident(&mut self, name: &str) -> bool {
        if ident_is(self.t.get(self.i), name) {
            self.i += 1;
            true
        } else {
            false
        }
    }
}

/// Skip `function name(...) { ... }` starting at `i` (the `function` token).
fn skip_function(toks: &[Tok], mut i: usize) -> usize {
    while i < toks.len() && toks[i] != Tok::Op("{") {
        if toks[i] == Tok::Op(";") {
            return i + 1;
        }
        i += 1;
    }
    let mut depth = 0usize;
    while i < toks.len() {
        match toks[i] {
            Tok::Op("{") => depth += 1,
            Tok::Op("}") => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn eval_with(src: &str, env: &[(&str, &str)]) -> Evaluated {
        let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let f = move |k: &str| env.get(k).cloned();
        evaluate(src, Path::new("/srv/site/wp-config.php"), Path::new("/srv/site"), &f)
    }
    fn c(e: &Evaluated, k: &str) -> PhpVal {
        e.constants.get(k).cloned().unwrap_or(PhpVal::Unresolved("missing".into()))
    }

    #[test]
    fn multibyte_text_in_comments_and_strings() {
        // Regression: line comments containing non-ASCII text (`—`, `é`) used to panic on a
        // non-char-boundary slice while scanning for `?>`.
        let e = eval_with(
            "<?php\n// Settings — café ?>x<?php\n# naïve — note\n/* — */ define('A', 'é—ü'); define('B', 1);\n",
            &[],
        );
        assert_eq!(c(&e, "A"), PhpVal::Str("é—ü".into()));
        assert_eq!(c(&e, "B"), PhpVal::Num("1".into()));
    }

    #[test]
    fn literals_and_first_define_wins() {
        let e = eval_with(
            "<?php\ndefine( 'A', 'it\\'s' );define(\"B\", \"x\\ty\");define('C', true);define('D', 0644);\
             define('A', 'second'); // define('E', 1);\n/* define('F', 2); */ # define('G', 3)\n",
            &[],
        );
        assert_eq!(c(&e, "A"), PhpVal::Str("it's".into()));
        assert_eq!(c(&e, "B"), PhpVal::Str("x\ty".into()));
        assert_eq!(c(&e, "C"), PhpVal::Bool(true));
        assert_eq!(c(&e, "D"), PhpVal::Num("0644".into()));
        assert!(!e.constants.contains_key("E") && !e.constants.contains_key("F") && !e.constants.contains_key("G"));
    }

    #[test]
    fn docker_image_config() {
        // Shape of the official image's wp-config-docker.php.
        let src = r#"<?php
if (!function_exists('getenv_docker')) {
	function getenv_docker($env, $default) {
		if ($fileEnv = getenv($env . '_FILE')) {
			return rtrim(file_get_contents($fileEnv), "\r\n");
		}
		else if (($val = getenv($env)) !== false) {
			return $val;
		}
		else {
			return $default;
		}
	}
}
define( 'DB_NAME', getenv_docker('WORDPRESS_DB_NAME', 'wordpress') );
define( 'DB_USER', getenv_docker('WORDPRESS_DB_USER', 'example username') );
define( 'DB_PASSWORD', getenv_docker('WORDPRESS_DB_PASSWORD', 'example password') );
define( 'DB_HOST', getenv_docker('WORDPRESS_DB_HOST', 'mysql') );
define( 'AUTH_KEY',         getenv_docker('WORDPRESS_AUTH_KEY',         'put your unique phrase here') );
if (isset($_SERVER['HTTP_X_FORWARDED_PROTO']) && strpos($_SERVER['HTTP_X_FORWARDED_PROTO'], 'https') !== false) {
	$_SERVER['HTTPS'] = 'on';
}
$table_prefix = getenv_docker('WORDPRESS_TABLE_PREFIX', 'wp_');
define( 'WP_DEBUG', !!getenv_docker('WORDPRESS_DEBUG', '') );
if ($configExtra = getenv_docker('WORDPRESS_CONFIG_EXTRA', '')) {
	eval($configExtra);
}
if ( ! defined( 'ABSPATH' ) ) {
	define( 'ABSPATH', __DIR__ . '/' );
}
require_once ABSPATH . 'wp-settings.php';
"#;
        let pwfile = std::env::temp_dir().join(format!("rf-core-wpconfig-pw-{}", std::process::id()));
        std::fs::write(&pwfile, "s3cret\n").unwrap();
        let e = eval_with(
            src,
            &[
                ("WORDPRESS_DB_NAME", "site"),
                ("WORDPRESS_DB_PASSWORD_FILE", pwfile.to_str().unwrap()),
                ("WORDPRESS_DEBUG", "1"),
                ("WORDPRESS_CONFIG_EXTRA", "define( 'WP_HOME', 'https://example.org' ); define('DISABLE_WP_CRON', true);"),
            ],
        );
        std::fs::remove_file(&pwfile).unwrap();
        assert_eq!(c(&e, "DB_NAME"), PhpVal::Str("site".into()));
        assert_eq!(c(&e, "DB_USER"), PhpVal::Str("example username".into()));
        assert_eq!(c(&e, "DB_PASSWORD"), PhpVal::Str("s3cret".into()));
        assert_eq!(c(&e, "DB_HOST"), PhpVal::Str("mysql".into()));
        assert_eq!(c(&e, "WP_DEBUG"), PhpVal::Bool(true));
        assert_eq!(e.vars.get("table_prefix"), Some(&PhpVal::Str("wp_".into())));
        assert_eq!(c(&e, "WP_HOME"), PhpVal::Str("https://example.org".into()));
        assert_eq!(c(&e, "DISABLE_WP_CRON"), PhpVal::Bool(true));
        assert_eq!(c(&e, "ABSPATH"), PhpVal::Str("/srv/site/".into()));
    }

    #[test]
    fn operators_paths_and_unresolved() {
        let src = r#"
define('A', getenv('NOPE') ?: 'fallback');
define('B', getenv('NOPE') ?? 'unused');
define('C', $_ENV['DBN'] ?? 'dflt');
define('D', dirname(__FILE__) . '/wp-content');
define('E', dirname(__DIR__, 2));
define('F', getenv('SET') ? 'yes' : 'no');
define('G', some_function('x'));
define('H', "db_$name");
define('I', UNKNOWN_CONST . 'x');
$base = __DIR__ . '/content';
define('WP_CONTENT_DIR', $base);
define('J', (bool) getenv('ZERO'));
define('K', filter_var(getenv('ON'), FILTER_VALIDATE_BOOLEAN));
define('L', defined('A') && !defined('ZZZ'));
define('M', \getenv('SET'));
"#;
        let e = eval_with(src, &[("SET", "v"), ("ZERO", "0"), ("ON", "yes"), ("DBN", "envdb")]);
        assert_eq!(c(&e, "A"), PhpVal::Str("fallback".into()));
        assert_eq!(c(&e, "B"), PhpVal::Bool(false));
        assert_eq!(c(&e, "C"), PhpVal::Str("envdb".into()));
        assert_eq!(c(&e, "D"), PhpVal::Str("/srv/site/wp-content".into()));
        assert_eq!(c(&e, "E"), PhpVal::Str("/".into()));
        assert_eq!(c(&e, "F"), PhpVal::Str("yes".into()));
        assert!(matches!(c(&e, "G"), PhpVal::Unresolved(_)));
        assert!(matches!(c(&e, "H"), PhpVal::Unresolved(_)));
        assert!(matches!(c(&e, "I"), PhpVal::Unresolved(_)));
        assert_eq!(c(&e, "WP_CONTENT_DIR"), PhpVal::Str("/srv/site/content".into()));
        assert_eq!(c(&e, "J"), PhpVal::Bool(false));
        assert_eq!(c(&e, "K"), PhpVal::Bool(true));
        assert_eq!(c(&e, "L"), PhpVal::Bool(true));
        assert_eq!(c(&e, "M"), PhpVal::Str("v".into()));
    }

    #[test]
    fn php_dirname() {
        assert_eq!(dirname("/a/b/c.php", 1), "/a/b");
        assert_eq!(dirname("/a/b/", 1), "/a");
        assert_eq!(dirname("/a", 1), "/");
        assert_eq!(dirname("a", 1), ".");
        assert_eq!(dirname("/a/b/c", 2), "/a");
    }
}
