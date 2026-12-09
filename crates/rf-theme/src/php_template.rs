//! A safe interpreter for the PHP subset used by theme pattern files (`patterns/*.php`).
//! No PHP is executed: the file is tokenized and a small whitelist of statements and
//! WordPress functions is evaluated.
//!
//! Supported: inline HTML, `<?php ... ?>` / `<?= ... ?>` blocks (one newline after `?>` is
//! eaten, like PHP), comments, `echo a, b;`, `print`, `$var = expr;`, function-call
//! statements, string literals (single/double quoted, simple `$var` interpolation),
//! integers, variables, `.` concatenation, parentheses and these functions:
//! `__`, `_x`, `_n`, `_nx`, `_e`, `_ex`, `esc_html__`, `esc_html_x`, `esc_html_e`,
//! `esc_attr__`, `esc_attr_x`, `esc_attr_e`, `esc_html`, `esc_attr`, `esc_url`,
//! `esc_url_raw`, `esc_textarea`, `wp_kses_post`, `sprintf`, `printf`, `vsprintf`,
//! `get_template_directory_uri`, `get_stylesheet_directory_uri`, `get_template_directory`,
//! `get_stylesheet_directory`, `get_theme_file_uri`, `get_parent_theme_file_uri`,
//! `get_theme_file_path`, `get_parent_theme_file_path`, `home_url`, `site_url`,
//! `admin_url`, `trailingslashit`, `untrailingslashit`, `strtoupper`, `strtolower`,
//! `ucfirst` and one-argument `trim`. Control structures (`if`, `foreach` ...), arrays,
//! constants other than `true`/`false`/`null`, and any other function are unsupported.
//!
//! Anything else is an error: [`render_php_template`] logs a warning and returns `None`
//! (the caller then uses an empty string), it never panics.

use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Str(String),
    /// A double-quoted string with interpolation parts.
    Interp(Vec<InterpPart>),
    Int(i64),
    Var(String),
    Ident(String),
    LParen,
    RParen,
    Comma,
    Dot,
    Semi,
    Assign,
    /// `?>` or end of input.
    Close,
}

#[derive(Debug, Clone, PartialEq)]
enum InterpPart {
    Lit(String),
    Var(String),
}

/// Splits a PHP file into inline HTML and code segments.
enum Segment<'a> {
    Html(&'a str),
    Code { code: &'a str, short_echo: bool },
}

fn segments(src: &str) -> Result<Vec<Segment<'_>>, String> {
    let mut out = Vec::new();
    let mut rest = src;
    loop {
        let (open, short) = match (rest.find("<?php"), rest.find("<?=")) {
            (Some(a), Some(b)) if b < a => (b, true),
            (Some(a), _) => (a, false),
            (None, Some(b)) => (b, true),
            (None, None) => {
                if !rest.is_empty() {
                    out.push(Segment::Html(rest));
                }
                return Ok(out);
            }
        };
        if open > 0 {
            out.push(Segment::Html(&rest[..open]));
        }
        let code_start = open + if short { 3 } else { 5 };
        let after = &rest[code_start..];
        let close = find_close(after)?;
        match close {
            Some(c) => {
                out.push(Segment::Code { code: &after[..c], short_echo: short });
                let mut next = &after[c + 2..];
                // PHP eats a single newline directly after the closing tag.
                if let Some(n) = next.strip_prefix("\r\n") {
                    next = n;
                } else if let Some(n) = next.strip_prefix('\n') {
                    next = n;
                }
                rest = next;
            }
            None => {
                out.push(Segment::Code { code: after, short_echo: short });
                return Ok(out);
            }
        }
    }
}

/// Finds `?>` outside strings and comments.
fn find_close(code: &str) -> Result<Option<usize>, String> {
    let b = code.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\'' | b'"' => {
                let q = b[i];
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= b.len() {
                    return Err("unterminated string".into());
                }
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                match code[i + 2..].find("*/") {
                    Some(e) => i = i + 2 + e + 2,
                    None => return Err("unterminated comment".into()),
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                // A line comment ends at the newline or at `?>`.
                while i < b.len() && b[i] != b'\n' {
                    if b[i] == b'?' && b.get(i + 1) == Some(&b'>') {
                        return Ok(Some(i));
                    }
                    i += 1;
                }
            }
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    if b[i] == b'?' && b.get(i + 1) == Some(&b'>') {
                        return Ok(Some(i));
                    }
                    i += 1;
                }
            }
            b'?' if b.get(i + 1) == Some(&b'>') => return Ok(Some(i)),
            _ => i += 1,
        }
    }
    Ok(None)
}

fn tokenize(code: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = code.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '/' if chars.get(i + 1) == Some(&'*') => {
                let mut j = i + 2;
                while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                    j += 1;
                }
                i = j + 2;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    if chars[i] == '\\' && matches!(chars.get(i + 1), Some('\'') | Some('\\')) {
                        s.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    s.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err("unterminated string".into());
                }
                i += 1;
                toks.push(Tok::Str(s));
            }
            '"' => {
                let mut parts = Vec::new();
                let mut s = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    let ch = chars[i];
                    if ch == '\\' {
                        let n = chars.get(i + 1).copied().unwrap_or('\\');
                        let rep = match n {
                            'n' => Some('\n'),
                            't' => Some('\t'),
                            'r' => Some('\r'),
                            'v' => Some('\x0B'),
                            'e' => Some('\x1B'),
                            'f' => Some('\x0C'),
                            '0' => Some('\0'),
                            '\\' => Some('\\'),
                            '"' => Some('"'),
                            '$' => Some('$'),
                            _ => None,
                        };
                        match rep {
                            Some(r) => {
                                s.push(r);
                                i += 2;
                            }
                            None => {
                                if n == 'x' || n == 'u' || n.is_ascii_digit() {
                                    return Err("unsupported escape sequence in double-quoted string".into());
                                }
                                s.push('\\');
                                i += 1;
                            }
                        }
                        continue;
                    }
                    if ch == '$' && chars.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == '_') {
                        if !s.is_empty() {
                            parts.push(InterpPart::Lit(std::mem::take(&mut s)));
                        }
                        let mut j = i + 1;
                        let mut name = String::new();
                        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                            name.push(chars[j]);
                            j += 1;
                        }
                        if matches!(chars.get(j), Some('[') | Some('-')) && !(chars.get(j) == Some(&'-') && chars.get(j + 1) != Some(&'>')) {
                            return Err("unsupported complex interpolation".into());
                        }
                        parts.push(InterpPart::Var(name));
                        i = j;
                        continue;
                    }
                    if ch == '{' && chars.get(i + 1) == Some(&'$') {
                        return Err("unsupported complex interpolation".into());
                    }
                    s.push(ch);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err("unterminated string".into());
                }
                i += 1;
                if !s.is_empty() || parts.is_empty() {
                    parts.push(InterpPart::Lit(s));
                }
                if parts.len() == 1
                    && let InterpPart::Lit(l) = &parts[0]
                {
                    toks.push(Tok::Str(l.clone()));
                } else {
                    toks.push(Tok::Interp(parts));
                }
            }
            '$' => {
                let mut j = i + 1;
                let mut name = String::new();
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                    name.push(chars[j]);
                    j += 1;
                }
                if name.is_empty() {
                    return Err("invalid variable".into());
                }
                toks.push(Tok::Var(name));
                i = j;
            }
            '(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            ',' => {
                toks.push(Tok::Comma);
                i += 1;
            }
            '.' if !chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) => {
                if chars.get(i + 1) == Some(&'=') {
                    return Err("unsupported operator .=".into());
                }
                toks.push(Tok::Dot);
                i += 1;
            }
            ';' => {
                toks.push(Tok::Semi);
                i += 1;
            }
            '=' if chars.get(i + 1) != Some(&'=') && chars.get(i + 1) != Some(&'>') => {
                toks.push(Tok::Assign);
                i += 1;
            }
            c if c.is_ascii_digit() => {
                let mut j = i;
                let mut n = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() {
                    n.push(chars[j]);
                    j += 1;
                }
                if chars.get(j).is_some_and(|c| *c == '.' || c.is_ascii_alphabetic()) {
                    return Err("unsupported numeric literal".into());
                }
                toks.push(Tok::Int(n.parse().map_err(|_| "integer overflow".to_string())?));
                i = j;
            }
            c if c.is_ascii_alphabetic() || c == '_' || c == '\\' => {
                let mut j = i;
                let mut name = String::new();
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '\\') {
                    name.push(chars[j]);
                    j += 1;
                }
                toks.push(Tok::Ident(name.trim_start_matches('\\').to_string()));
                i = j;
            }
            other => return Err(format!("unsupported character {other:?}")),
        }
    }
    toks.push(Tok::Close);
    Ok(toks)
}

struct Interp<'a> {
    ctx: &'a Ctx,
    vars: HashMap<String, Value>,
    out: String,
    toks: Vec<Tok>,
    pos: usize,
    file: &'a str,
}

type R<T> = Result<T, String>;

impl<'a> Interp<'a> {
    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).unwrap_or(&Tok::Close)
    }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        self.pos += 1;
        t
    }
    fn expect(&mut self, t: Tok) -> R<()> {
        let got = self.next();
        if got == t { Ok(()) } else { Err(format!("expected {t:?}, found {got:?}")) }
    }

    fn run_code(&mut self, code: &str, short_echo: bool) -> R<()> {
        self.toks = tokenize(code)?;
        self.pos = 0;
        if short_echo {
            let v = self.expr()?;
            self.out.push_str(&to_php_string(&v));
            if *self.peek() == Tok::Semi {
                self.next();
            }
        }
        while *self.peek() != Tok::Close {
            self.statement()?;
        }
        Ok(())
    }

    fn end_statement(&mut self) -> R<()> {
        match self.peek() {
            Tok::Semi => {
                self.next();
                Ok(())
            }
            Tok::Close => Ok(()),
            t => Err(format!("expected ';', found {t:?}")),
        }
    }

    fn statement(&mut self) -> R<()> {
        match self.peek().clone() {
            Tok::Semi => {
                self.next();
                Ok(())
            }
            Tok::Ident(name) if name.eq_ignore_ascii_case("echo") || name.eq_ignore_ascii_case("print") => {
                self.next();
                loop {
                    let v = self.expr()?;
                    self.out.push_str(&to_php_string(&v));
                    if *self.peek() == Tok::Comma && name.eq_ignore_ascii_case("echo") {
                        self.next();
                        continue;
                    }
                    break;
                }
                self.end_statement()
            }
            Tok::Var(name) => {
                self.next();
                self.expect(Tok::Assign)?;
                let v = self.expr()?;
                self.vars.insert(name, v);
                self.end_statement()
            }
            Tok::Ident(_) => {
                self.expr()?;
                self.end_statement()
            }
            t => Err(format!("unsupported statement starting with {t:?}")),
        }
    }

    fn expr(&mut self) -> R<Value> {
        let mut v = self.primary()?;
        while *self.peek() == Tok::Dot {
            self.next();
            let r = self.primary()?;
            v = Value::String(format!("{}{}", to_php_string(&v), to_php_string(&r)));
        }
        Ok(v)
    }

    fn primary(&mut self) -> R<Value> {
        match self.next() {
            Tok::Str(s) => Ok(Value::String(s)),
            Tok::Interp(parts) => {
                let mut s = String::new();
                for p in parts {
                    match p {
                        InterpPart::Lit(l) => s.push_str(&l),
                        InterpPart::Var(n) => s.push_str(&to_php_string(self.vars.get(&n).ok_or(format!("undefined variable ${n}"))?)),
                    }
                }
                Ok(Value::String(s))
            }
            Tok::Int(i) => Ok(Value::from(i)),
            Tok::Var(n) => self.vars.get(&n).cloned().ok_or(format!("undefined variable ${n}")),
            Tok::LParen => {
                let v = self.expr()?;
                self.expect(Tok::RParen)?;
                Ok(v)
            }
            Tok::Ident(name) => {
                if *self.peek() != Tok::LParen {
                    return match name.to_ascii_lowercase().as_str() {
                        "true" => Ok(Value::Bool(true)),
                        "false" => Ok(Value::Bool(false)),
                        "null" => Ok(Value::Null),
                        _ => Err(format!("unsupported constant {name}")),
                    };
                }
                self.next();
                let mut args = Vec::new();
                if *self.peek() != Tok::RParen {
                    loop {
                        args.push(self.expr()?);
                        if *self.peek() == Tok::Comma {
                            self.next();
                            // Trailing comma.
                            if *self.peek() == Tok::RParen {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect(Tok::RParen)?;
                self.call(&name, &args)
            }
            t => Err(format!("unexpected token {t:?}")),
        }
    }

    fn call(&mut self, name: &str, args: &[Value]) -> R<Value> {
        let ctx = self.ctx;
        let s = |i: usize| args.get(i).map(to_php_string).unwrap_or_default();
        let domain = |i: usize| args.get(i).map(to_php_string).unwrap_or_else(|| "default".to_string());
        let need = |n: usize| -> R<()> { if args.len() < n { Err(format!("{name}() expects at least {n} arguments")) } else { Ok(()) } };
        let str_v = |s: String| Ok(Value::String(s));
        match name.to_ascii_lowercase().as_str() {
            "__" => {
                need(1)?;
                str_v(rf_l10n::__(ctx, &s(0), &domain(1)))
            }
            "_x" => {
                need(2)?;
                str_v(rf_l10n::_x(ctx, &s(0), &s(1), &domain(2)))
            }
            "_n" => {
                need(3)?;
                str_v(rf_l10n::_n(ctx, &s(0), &s(1), rf_core::php::value_intval(&args[2]), &domain(3)))
            }
            "_nx" => {
                need(4)?;
                str_v(rf_l10n::_nx(ctx, &s(0), &s(1), rf_core::php::value_intval(&args[2]), &s(3), &domain(4)))
            }
            "_e" => {
                need(1)?;
                let t = rf_l10n::__(ctx, &s(0), &domain(1));
                self.out.push_str(&t);
                Ok(Value::Null)
            }
            "_ex" => {
                need(2)?;
                let t = rf_l10n::_x(ctx, &s(0), &s(1), &domain(2));
                self.out.push_str(&t);
                Ok(Value::Null)
            }
            "esc_html__" => {
                need(1)?;
                str_v(rf_l10n::esc_html__(ctx, &s(0), &domain(1)))
            }
            "esc_html_x" => {
                need(2)?;
                str_v(rf_l10n::esc_html_x(ctx, &s(0), &s(1), &domain(2)))
            }
            "esc_attr__" => {
                need(1)?;
                str_v(rf_l10n::esc_attr__(ctx, &s(0), &domain(1)))
            }
            "esc_attr_x" => {
                need(2)?;
                str_v(rf_l10n::esc_attr_x(ctx, &s(0), &s(1), &domain(2)))
            }
            "esc_html_e" => {
                need(1)?;
                let t = rf_l10n::esc_html__(ctx, &s(0), &domain(1));
                self.out.push_str(&t);
                Ok(Value::Null)
            }
            "esc_attr_e" => {
                need(1)?;
                let t = rf_l10n::esc_attr__(ctx, &s(0), &domain(1));
                self.out.push_str(&t);
                Ok(Value::Null)
            }
            "esc_html" => str_v(rf_formatting::esc_html(ctx, &s(0))),
            "esc_attr" => str_v(rf_formatting::esc_attr(ctx, &s(0))),
            "esc_url" => str_v(rf_formatting::esc_url(ctx, &s(0))),
            "esc_url_raw" | "sanitize_url" => str_v(rf_formatting::sanitize_url(ctx, &s(0), None)),
            "esc_textarea" => str_v(rf_formatting::esc_textarea(ctx, &s(0))),
            "wp_kses_post" => str_v(rf_formatting::wp_kses_post(ctx, &s(0))),
            "sprintf" | "printf" | "vsprintf" | "vprintf" => {
                need(1)?;
                let rest: Vec<Value> = if name.starts_with('v') { crate::theme::values_of(args.get(1).unwrap_or(&Value::Null)) } else { args[1..].to_vec() };
                let r = crate::sprintf::php_sprintf(&s(0), &rest).map_err(|e| format!("{name}(): {e}"))?;
                if name.ends_with("printf") && !name.starts_with('s') && !name.starts_with("vs") {
                    let len = r.len();
                    self.out.push_str(&r);
                    Ok(Value::from(len as i64))
                } else {
                    str_v(r)
                }
            }
            "get_template_directory_uri" => str_v(crate::dirs::get_template_directory_uri(ctx)),
            "get_stylesheet_directory_uri" => str_v(crate::dirs::get_stylesheet_directory_uri(ctx)),
            "get_template_directory" => str_v(crate::dirs::get_template_directory(ctx)),
            "get_stylesheet_directory" => str_v(crate::dirs::get_stylesheet_directory(ctx)),
            "get_theme_file_uri" => str_v(crate::dirs::get_theme_file_uri(ctx, &s(0))),
            "get_parent_theme_file_uri" => str_v(crate::dirs::get_parent_theme_file_uri(ctx, &s(0))),
            "get_theme_file_path" => str_v(crate::dirs::get_theme_file_path(ctx, &s(0))),
            "get_parent_theme_file_path" => str_v(crate::dirs::get_parent_theme_file_path(ctx, &s(0))),
            "home_url" => str_v(rf_core::links::home_url(ctx, &s(0))),
            "site_url" => str_v(rf_core::links::site_url(ctx, &s(0))),
            "admin_url" => str_v(rf_core::links::admin_url(ctx, &s(0))),
            "trailingslashit" => str_v(rf_core::util::trailingslashit(&s(0))),
            "untrailingslashit" => str_v(s(0).trim_end_matches(['/', '\\']).to_string()),
            "strtoupper" => str_v(s(0).to_ascii_uppercase()),
            "strtolower" => str_v(s(0).to_ascii_lowercase()),
            "ucfirst" => str_v(rf_core::util::ucfirst(&s(0))),
            "trim" if args.len() == 1 => str_v(crate::util::php_trim(&s(0)).to_string()),
            other => Err(format!("unsupported function {other}()")),
        }
    }
}

/// Renders a theme PHP template (pattern file) with the safe interpreter: the output PHP
/// would produce, or `None` (after logging a warning) when the file uses anything outside
/// the supported subset.
pub fn render_php_template(ctx: &Ctx, source: &str, file: &str) -> Option<String> {
    let mut it = Interp { ctx, vars: HashMap::new(), out: String::new(), toks: Vec::new(), pos: 0, file };
    let result = (|| -> R<()> {
        for seg in segments(source)? {
            match seg {
                Segment::Html(h) => it.out.push_str(h),
                Segment::Code { code, short_echo } => it.run_code(code, short_echo)?,
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => Some(it.out),
        Err(e) => {
            tracing::warn!(file = it.file, error = %e, "rf-theme: unsupported PHP in theme template; rendering it as empty");
            None
        }
    }
}

/// Loads and renders a pattern file (`include $file_path` under output buffering); `None`
/// when unreadable or unsupported. Non-PHP files are returned verbatim.
pub fn load_pattern_file(ctx: &Ctx, path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let src = String::from_utf8_lossy(&bytes).into_owned();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("php")) {
        Some(render_php_template(ctx, &src, &path.to_string_lossy()).unwrap_or_default())
    } else {
        Some(src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Option<String> {
        let app = rf_core::testing::offline_app();
        let ctx = Ctx::cli(app);
        render_php_template(&ctx, src, "test.php")
    }

    #[test]
    fn inline_html_and_newline_eating() {
        assert_eq!(run("<?php\n/**\n * Title: x\n */\n?>\n<p>a</p>\n").as_deref(), Some("<p>a</p>\n"));
        assert_eq!(run("<p><?php echo 'x' . 'y'; ?></p>").as_deref(), Some("<p>xy</p>"));
        assert_eq!(run("<?php echo 'a', \"b\\n\"; ?>\nc").as_deref(), Some("ab\nc"));
    }

    #[test]
    fn variables_and_sprintf() {
        let src = "<?php $x = 'W' . 'P'; echo sprintf( 'Hi %s %d', $x, 3 ); printf( '%1$s!', \"[$x]\" ); ?>";
        assert_eq!(run(src).as_deref(), Some("Hi WP 3[WP]!"));
    }

    #[test]
    fn escapes_in_single_quotes() {
        assert_eq!(run(r"<?php echo 'It\'s \\ \n'; ?>").as_deref(), Some(r"It's \ \n"));
    }

    #[test]
    fn unsupported_is_none() {
        assert_eq!(run("<?php if ( true ) { echo 'x'; } ?>"), None);
        assert_eq!(run("<?php echo foo(); ?>"), None);
        assert_eq!(run("<?php echo PHP_VERSION; ?>"), None);
    }

    #[test]
    fn malformed_input_never_panics() {
        let cases = [
            "<?php", "<?php echo", "<?php echo '", "<?php echo \"abc", "<?= 'x' ?>", "<?php echo (((('a'; ?>",
            "<?php echo sprintf( '%', 1 ); ?>", "<?php echo sprintf( '%5$s', 'a' ); ?>", "<?php printf(); ?>",
            "<?php echo 'a' . ; ?>", "<?php /* unterminated", "<?php // comment ?>after", "<?php echo $undefined; ?>",
            "<?php $ = 1; ?>", "<?php echo __( ); ?>", "<?php echo esc_html__( 'a', 'b', 'c', 'd' ); ?>",
            "<?php echo <<<EOT\nx\nEOT; ?>", "<?php echo 1 + 2; ?>", "<?php echo \"\\u{1F600} {$x}\"; ?>",
            "<?php echo 'é' . \"\\xff\"; ?>", "\u{0}<?php\u{0}", "?>", "<?php ?><?php ?>", "<?php echo _n( 'a', 'b' ); ?>",
            "<?php echo sprintf( '%d', 'x' ), sprintf( '%s' ); ?>", "<?php echo esc_url( ); ?>",
        ];
        for c in cases {
            let _ = run(c);
        }
    }
}
