//! Element classification helpers from `WP_HTML_Processor` (`is_void()`, `is_special()`).

/// `WP_HTML_Processor::is_void( $tag_name )` (case-insensitive).
pub fn is_void(tag_name: &str) -> bool {
    matches!(
        tag_name.to_ascii_uppercase().as_str(),
        "AREA"
            | "BASE"
            | "BASEFONT"
            | "BGSOUND"
            | "BR"
            | "COL"
            | "EMBED"
            | "FRAME"
            | "HR"
            | "IMG"
            | "INPUT"
            | "KEYGEN"
            | "LINK"
            | "META"
            | "PARAM"
            | "SOURCE"
            | "TRACK"
            | "WBR"
    )
}

/// `WP_HTML_Processor::is_special( $tag_name )` for a string tag name (HTML namespace).
pub fn is_special(tag_name: &str) -> bool {
    is_special_qualified(&tag_name.to_ascii_uppercase())
}

/// `WP_HTML_Processor::is_special( WP_HTML_Token )`: HTML elements are given by upper-case
/// name, foreign elements as `"{namespace} {NODE_NAME}"`.
pub fn is_special_token(namespace: &str, node_name: &str) -> bool {
    if namespace == "html" {
        is_special_qualified(&node_name.to_ascii_uppercase())
    } else {
        is_special_qualified(&format!("{namespace} {node_name}"))
    }
}

fn is_special_qualified(t: &str) -> bool {
    matches!(
        t,
        "ADDRESS"
            | "APPLET"
            | "AREA"
            | "ARTICLE"
            | "ASIDE"
            | "BASE"
            | "BASEFONT"
            | "BGSOUND"
            | "BLOCKQUOTE"
            | "BODY"
            | "BR"
            | "BUTTON"
            | "CAPTION"
            | "CENTER"
            | "COL"
            | "COLGROUP"
            | "DD"
            | "DETAILS"
            | "DIR"
            | "DIV"
            | "DL"
            | "DT"
            | "EMBED"
            | "FIELDSET"
            | "FIGCAPTION"
            | "FIGURE"
            | "FOOTER"
            | "FORM"
            | "FRAME"
            | "FRAMESET"
            | "H1"
            | "H2"
            | "H3"
            | "H4"
            | "H5"
            | "H6"
            | "HEAD"
            | "HEADER"
            | "HGROUP"
            | "HR"
            | "HTML"
            | "IFRAME"
            | "IMG"
            | "INPUT"
            | "KEYGEN"
            | "LI"
            | "LINK"
            | "LISTING"
            | "MAIN"
            | "MARQUEE"
            | "MENU"
            | "META"
            | "NAV"
            | "NOEMBED"
            | "NOFRAMES"
            | "NOSCRIPT"
            | "OBJECT"
            | "OL"
            | "P"
            | "PARAM"
            | "PLAINTEXT"
            | "PRE"
            | "SCRIPT"
            | "SEARCH"
            | "SECTION"
            | "SELECT"
            | "SOURCE"
            | "STYLE"
            | "SUMMARY"
            | "TABLE"
            | "TBODY"
            | "TD"
            | "TEMPLATE"
            | "TEXTAREA"
            | "TFOOT"
            | "TH"
            | "THEAD"
            | "TITLE"
            | "TR"
            | "TRACK"
            | "UL"
            | "WBR"
            | "XMP"
            | "math MI"
            | "math MO"
            | "math MN"
            | "math MS"
            | "math MTEXT"
            | "math ANNOTATION-XML"
            | "svg DESC"
            | "svg FOREIGNOBJECT"
            | "svg TITLE"
    )
}

/// `WP_HTML_Processor::get_encoding( $label )`.
pub fn get_encoding(label: &str) -> Option<&'static str> {
    let l = label
        .trim_matches(|c| matches!(c, ' ' | '\t' | '\x0c' | '\r' | '\n'))
        .to_ascii_lowercase();
    match l.as_str() {
        "unicode-1-1-utf-8" | "unicode11utf8" | "unicode20utf8" | "utf-8" | "utf8"
        | "x-unicode20utf8" => Some("UTF-8"),
        _ => None,
    }
}
