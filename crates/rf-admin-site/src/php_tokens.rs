//! A small PHP lexer, enough for `wp_doc_link_parse()` (which walks `token_get_all()`).
//!
//! It distinguishes the token kinds the function looks at (`T_STRING`, `T_OBJECT_OPERATOR`,
//! single-character tokens, keyword texts) and keeps the token count of everything else
//! (whitespace, comments, variables, strings, casts, multi-character operators) the same as
//! PHP's tokenizer, so the `$t + 1` / `$t + 2` / `$t - 2` look-arounds line up.

/// One token.
#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// A single-character token (`'('`, `';'`, …).
    Char(char),
    /// `T_STRING`.
    Str(String),
    /// `T_OBJECT_OPERATOR` (`->`).
    ObjectOp,
    /// Any other array token, with its text.
    Other(String),
}

impl Tok {
    /// `$token[1]` for array tokens.
    pub fn text(&self) -> Option<&str> {
        match self {
            Tok::Str(s) | Tok::Other(s) => Some(s),
            Tok::ObjectOp => Some("->"),
            Tok::Char(_) => None,
        }
    }
}

const KEYWORDS: &[&str] = &[
    "abstract", "and", "array", "as", "break", "callable", "case", "catch", "class", "clone", "const", "continue", "declare", "default", "die", "do", "echo", "else",
    "elseif", "empty", "enddeclare", "endfor", "endforeach", "endif", "endswitch", "endwhile", "eval", "exit", "extends", "final", "finally", "fn", "for", "foreach",
    "function", "global", "goto", "if", "implements", "include", "include_once", "instanceof", "insteadof", "interface", "isset", "list", "match", "namespace", "new",
    "or", "print", "private", "protected", "public", "require", "require_once", "return", "static", "switch", "throw", "trait", "try", "unset", "use", "var", "while",
    "xor", "yield", "__class__", "__dir__", "__file__", "__function__", "__line__", "__method__", "__namespace__", "__trait__", "__property__", "__halt_compiler",
];

const CASTS: &[&str] = &["int", "integer", "bool", "boolean", "float", "double", "real", "string", "array", "object", "unset", "binary"];

const OPERATORS: &[&str] = &[
    "<<<", "**=", "...", "<=>", "===", "!==", "<<=", ">>=", "??=", "?->", "->", "=>", "::", "==", "!=", "<>", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=",
    ".=", "%=", "&=", "|=", "^=", "<<", ">>", "??", "**",
];

fn is_label_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_label(b: u8) -> bool {
    is_label_start(b) || b.is_ascii_digit()
}

struct Lexer<'a> {
    s: &'a [u8],
    src: &'a str,
    pos: usize,
    out: Vec<Tok>,
}

impl<'a> Lexer<'a> {
    fn starts_with_ci(&self, at: usize, pat: &str) -> bool {
        self.s.len() >= at + pat.len() && self.s[at..at + pat.len()].eq_ignore_ascii_case(pat.as_bytes())
    }

    fn text(&self, a: usize, b: usize) -> String {
        String::from_utf8_lossy(&self.s[a..b.min(self.s.len())]).into_owned()
    }

    fn label_end(&self, mut i: usize) -> usize {
        while i < self.s.len() && is_label(self.s[i]) {
            i += 1;
        }
        i
    }

    /// Inline HTML until an open tag.
    fn html(&mut self) {
        let start = self.pos;
        while self.pos < self.s.len() {
            let i = self.pos;
            if self.s[i] == b'<' && self.s.get(i + 1) == Some(&b'?') {
                let tag_len = if self.starts_with_ci(i, "<?php") && (i + 5 == self.s.len() || self.s[i + 5].is_ascii_whitespace()) {
                    if i + 5 == self.s.len() {
                        5
                    } else if self.s[i + 5] == b'\r' && self.s.get(i + 6) == Some(&b'\n') {
                        7
                    } else {
                        6
                    }
                } else if self.s.get(i + 2) == Some(&b'=') {
                    3
                } else {
                    0
                };
                if tag_len > 0 {
                    if i > start {
                        let t = self.text(start, i);
                        self.out.push(Tok::Other(t));
                    }
                    let t = self.text(i, i + tag_len);
                    self.out.push(Tok::Other(t));
                    self.pos = i + tag_len;
                    return;
                }
            }
            self.pos += 1;
        }
        if self.pos > start {
            let t = self.text(start, self.pos);
            self.out.push(Tok::Other(t));
        }
    }

    /// PHP code. With `until_brace`, stops after the `}` closing an interpolation.
    /// Returns false at a close tag.
    fn php(&mut self, until_brace: bool) -> bool {
        let mut depth = 0usize;
        while self.pos < self.s.len() {
            let i = self.pos;
            let c = self.s[i];
            if c.is_ascii_whitespace() {
                let mut j = i;
                while j < self.s.len() && self.s[j].is_ascii_whitespace() {
                    j += 1;
                }
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                continue;
            }
            if c == b'?' && self.s.get(i + 1) == Some(&b'>') {
                let mut j = i + 2;
                if self.s.get(j) == Some(&b'\n') {
                    j += 1;
                } else if self.s.get(j) == Some(&b'\r') {
                    j += if self.s.get(j + 1) == Some(&b'\n') { 2 } else { 1 };
                }
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                return false;
            }
            if c == b'#' && self.s.get(i + 1) == Some(&b'[') {
                self.out.push(Tok::Other("#[".into()));
                self.pos = i + 2;
                continue;
            }
            if c == b'#' || (c == b'/' && self.s.get(i + 1) == Some(&b'/')) {
                let mut j = i;
                while j < self.s.len() && self.s[j] != b'\n' && !(self.s[j] == b'?' && self.s.get(j + 1) == Some(&b'>')) {
                    if self.s[j] == b'\r' {
                        break;
                    }
                    j += 1;
                }
                if j < self.s.len() && self.s[j] == b'\n' {
                    j += 1;
                } else if j < self.s.len() && self.s[j] == b'\r' {
                    j += if self.s.get(j + 1) == Some(&b'\n') { 2 } else { 1 };
                }
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                continue;
            }
            if c == b'/' && self.s.get(i + 1) == Some(&b'*') {
                let j = self.src[i + 2..].find("*/").map(|k| i + 2 + k + 2).unwrap_or(self.s.len());
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                continue;
            }
            if c == b'$' && self.s.get(i + 1).is_some_and(|&b| is_label_start(b)) {
                let j = self.label_end(i + 1);
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                continue;
            }
            if is_label_start(c) || (c == b'\\' && self.s.get(i + 1).is_some_and(|&b| is_label_start(b))) {
                // Names, possibly namespaced.
                let mut j = if c == b'\\' { i + 1 } else { i };
                j = self.label_end(j);
                let mut qualified = c == b'\\';
                while self.s.get(j) == Some(&b'\\') && self.s.get(j + 1).is_some_and(|&b| is_label_start(b)) {
                    qualified = true;
                    j = self.label_end(j + 1);
                }
                let t = self.text(i, j);
                self.pos = j;
                let prev_is_member = matches!(self.out.iter().rev().find(|t| !matches!(t, Tok::Other(s) if s.trim().is_empty())), Some(Tok::ObjectOp))
                    || matches!(self.out.last(), Some(Tok::Other(s)) if s == "?->");
                if qualified {
                    self.out.push(Tok::Other(t));
                } else if prev_is_member {
                    self.out.push(Tok::Str(t));
                } else {
                    let lower = t.to_ascii_lowercase();
                    if lower == "__halt_compiler" {
                        self.out.push(Tok::Other(t));
                        self.pos = self.s.len();
                        return false;
                    }
                    let keyword = KEYWORDS.contains(&lower.as_str()) || (lower == "enum" && self.is_enum_decl(j)) || (lower == "readonly" && !self.next_is_paren(j));
                    self.out.push(if keyword { Tok::Other(t) } else { Tok::Str(t) });
                }
                continue;
            }
            if c.is_ascii_digit() || (c == b'.' && self.s.get(i + 1).is_some_and(u8::is_ascii_digit)) {
                let mut j = i + 1;
                while j < self.s.len() {
                    let b = self.s[j];
                    let exponent_sign = (b == b'+' || b == b'-') && matches!(self.s[j - 1], b'e' | b'E') && !self.starts_with_ci(i, "0x");
                    if b.is_ascii_alphanumeric() || b == b'_' || (b == b'.' && self.s.get(j + 1).is_some_and(u8::is_ascii_digit)) || exponent_sign {
                        j += 1;
                    } else {
                        break;
                    }
                }
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                continue;
            }
            if c == b'\'' {
                let mut j = i + 1;
                while j < self.s.len() && self.s[j] != b'\'' {
                    if self.s[j] == b'\\' {
                        j += 1;
                    }
                    j += 1;
                }
                let t = self.text(i, j + 1);
                self.out.push(Tok::Other(t));
                self.pos = (j + 1).min(self.s.len());
                continue;
            }
            if c == b'"' || c == b'`' {
                self.double_quoted(c);
                continue;
            }
            if c == b'<' && self.s[i..].starts_with(b"<<<")
                && self.heredoc() {
                    continue;
                }
            if c == b'('
                && let Some(j) = self.cast_end(i) {
                    let t = self.text(i, j);
                    self.out.push(Tok::Other(t));
                    self.pos = j;
                    continue;
                }
            if let Some(op) = OPERATORS.iter().find(|op| self.s[i..].starts_with(op.as_bytes()) && **op != "<<<") {
                self.out.push(if *op == "->" { Tok::ObjectOp } else { Tok::Other((*op).to_string()) });
                self.pos = i + op.len();
                continue;
            }
            // Single character (UTF-8 safe).
            let ch = self.src[i..].chars().next().unwrap_or('\0');
            self.pos = i + ch.len_utf8().max(1);
            if until_brace {
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    if depth == 0 {
                        self.out.push(Tok::Char('}'));
                        return true;
                    }
                    depth -= 1;
                }
            }
            self.out.push(Tok::Char(ch));
        }
        true
    }

    fn next_is_paren(&self, mut j: usize) -> bool {
        while j < self.s.len() && self.s[j].is_ascii_whitespace() {
            j += 1;
        }
        self.s.get(j) == Some(&b'(')
    }

    fn is_enum_decl(&self, mut j: usize) -> bool {
        let ws = j;
        while j < self.s.len() && self.s[j].is_ascii_whitespace() {
            j += 1;
        }
        if j == ws || !self.s.get(j).is_some_and(|&b| is_label_start(b)) {
            return false;
        }
        let e = self.label_end(j);
        let w = self.text(j, e).to_ascii_lowercase();
        w != "extends" && w != "implements"
    }

    fn cast_end(&self, i: usize) -> Option<usize> {
        let mut j = i + 1;
        while j < self.s.len() && (self.s[j] == b' ' || self.s[j] == b'\t') {
            j += 1;
        }
        let a = j;
        while j < self.s.len() && self.s[j].is_ascii_alphabetic() {
            j += 1;
        }
        let word = self.text(a, j).to_ascii_lowercase();
        if !CASTS.contains(&word.as_str()) {
            return None;
        }
        while j < self.s.len() && (self.s[j] == b' ' || self.s[j] == b'\t') {
            j += 1;
        }
        (self.s.get(j) == Some(&b')')).then_some(j + 1)
    }

    /// The body of a `"…"`/backtick string or heredoc: emits encapsed parts and
    /// interpolations until `end(pos)` reports the terminator.
    fn interpolated(&mut self, end: &dyn Fn(&Self, usize) -> Option<usize>) {
        let mut seg = self.pos;
        while self.pos < self.s.len() {
            let i = self.pos;
            if let Some(stop) = end(self, i) {
                if i > seg {
                    let t = self.text(seg, i);
                    self.out.push(Tok::Other(t));
                }
                self.pos = stop;
                return;
            }
            let c = self.s[i];
            if c == b'\\' {
                self.pos += 2;
                continue;
            }
            let var = c == b'$' && self.s.get(i + 1).is_some_and(|&b| is_label_start(b));
            let curly = c == b'{' && self.s.get(i + 1) == Some(&b'$');
            let dollar_curly = c == b'$' && self.s.get(i + 1) == Some(&b'{');
            if !(var || curly || dollar_curly) {
                self.pos += 1;
                continue;
            }
            if i > seg {
                let t = self.text(seg, i);
                self.out.push(Tok::Other(t));
            }
            if var {
                let j = self.label_end(i + 1);
                let t = self.text(i, j);
                self.out.push(Tok::Other(t));
                self.pos = j;
                if self.s[j..].starts_with(b"->") && self.s.get(j + 2).is_some_and(|&b| is_label_start(b)) {
                    self.out.push(Tok::ObjectOp);
                    let k = self.label_end(j + 2);
                    let t = self.text(j + 2, k);
                    self.out.push(Tok::Str(t));
                    self.pos = k;
                } else if self.s.get(j) == Some(&b'[') {
                    self.out.push(Tok::Char('['));
                    let mut k = j + 1;
                    while k < self.s.len() && self.s[k] != b']' {
                        k += 1;
                    }
                    if k > j + 1 {
                        let t = self.text(j + 1, k);
                        self.out.push(Tok::Other(t));
                    }
                    if k < self.s.len() {
                        self.out.push(Tok::Char(']'));
                        k += 1;
                    }
                    self.pos = k;
                }
            } else {
                let t = self.text(i, i + if curly { 1 } else { 2 });
                self.out.push(Tok::Other(t));
                self.pos = i + if curly { 1 } else { 2 };
                self.php(true);
            }
            seg = self.pos;
        }
        if self.pos > seg {
            let t = self.text(seg, self.pos);
            self.out.push(Tok::Other(t));
        }
    }

    fn double_quoted(&mut self, q: u8) {
        let i = self.pos;
        // Find the terminator, honouring escapes, to see whether interpolation is present.
        let mut j = i + 1;
        let mut interp = false;
        while j < self.s.len() && self.s[j] != q {
            match self.s[j] {
                b'\\' => j += 1,
                b'$' if self.s.get(j + 1).is_some_and(|&b| is_label_start(b) || b == b'{') => interp = true,
                b'{' if self.s.get(j + 1) == Some(&b'$') => interp = true,
                _ => {}
            }
            j += 1;
        }
        if !interp {
            let t = self.text(i, j + 1);
            self.out.push(Tok::Other(t));
            self.pos = (j + 1).min(self.s.len());
            return;
        }
        self.out.push(Tok::Char(q as char));
        self.pos = i + 1;
        self.interpolated(&|lx: &Self, p: usize| (lx.s[p] == q).then_some(p));
        if self.s.get(self.pos) == Some(&q) {
            self.out.push(Tok::Char(q as char));
            self.pos += 1;
        }
    }

    /// `<<<ID` / `<<<"ID"` / `<<<'ID'`. Returns false when it is not a heredoc start.
    fn heredoc(&mut self) -> bool {
        let i = self.pos;
        let mut j = i + 3;
        while j < self.s.len() && (self.s[j] == b' ' || self.s[j] == b'\t') {
            j += 1;
        }
        let quote = match self.s.get(j) {
            Some(b'\'') => Some(b'\''),
            Some(b'"') => Some(b'"'),
            _ => None,
        };
        if quote.is_some() {
            j += 1;
        }
        if !self.s.get(j).is_some_and(|&b| is_label_start(b)) {
            return false;
        }
        let le = self.label_end(j);
        let label = self.text(j, le);
        let mut k = le;
        if let Some(q) = quote {
            if self.s.get(k) != Some(&q) {
                return false;
            }
            k += 1;
        }
        if self.s.get(k) == Some(&b'\r') {
            k += 1;
        }
        if self.s.get(k) != Some(&b'\n') {
            return false;
        }
        k += 1;
        let t = self.text(i, k);
        self.out.push(Tok::Other(t));
        self.pos = k;
        // The closing marker: at a line start (after optional indentation), not followed by a label char.
        let label_b = label.clone().into_bytes();
        let find_end = move |lx: &Self, p: usize| -> Option<usize> {
            let at_line_start = p == 0 || lx.s[p - 1] == b'\n';
            if !at_line_start {
                return None;
            }
            let mut q = p;
            while q < lx.s.len() && (lx.s[q] == b' ' || lx.s[q] == b'\t') {
                q += 1;
            }
            if lx.s[q..].starts_with(&label_b) && !lx.s.get(q + label_b.len()).is_some_and(|&b| is_label(b)) {
                Some(q)
            } else {
                None
            }
        };
        if quote == Some(b'\'') {
            let start = self.pos;
            let mut p = self.pos;
            while p < self.s.len() && find_end(self, p).is_none() {
                p += 1;
            }
            if p > start {
                let t = self.text(start, p);
                self.out.push(Tok::Other(t));
            }
            self.pos = find_end(self, p).unwrap_or(self.s.len());
        } else {
            self.interpolated(&find_end);
        }
        if self.pos < self.s.len() {
            let e = self.pos + label.len();
            let t = self.text(self.pos, e);
            self.out.push(Tok::Other(t));
            self.pos = e;
        }
        true
    }
}

/// `token_get_all( $content )` (reduced token kinds, see [`Tok`]).
pub fn token_get_all(src: &str) -> Vec<Tok> {
    let mut lx = Lexer { s: src.as_bytes(), src, pos: 0, out: Vec::new() };
    while lx.pos < lx.s.len() {
        lx.html();
        if lx.pos >= lx.s.len() {
            break;
        }
        lx.php(false);
    }
    lx.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls() {
        let toks = token_get_all("<?php\nfoo( 1 ); $x->bar(); function baz() {} echo \"a {$y->qux()} b\"; intval((int) $z);\n?>\n<p>x</p>");
        let strs: Vec<&str> = toks.iter().filter_map(|t| if let Tok::Str(s) = t { Some(s.as_str()) } else { None }).collect();
        assert_eq!(strs, vec!["foo", "bar", "baz", "qux", "intval"]);
    }
}
