//! Small value types of the HTML API: `WP_HTML_Span`, `WP_HTML_Text_Replacement`,
//! `WP_HTML_Attribute_Token`, plus the enums backing the Tag Processor's string constants.

/// Port of `WP_HTML_Span` — a span of bytes in the input document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Byte offset where the span starts.
    pub start: usize,
    /// Byte length of the span.
    pub length: usize,
}

impl Span {
    /// `new WP_HTML_Span( $start, $length )`.
    pub fn new(start: usize, length: usize) -> Self {
        Span { start, length }
    }
}

/// Port of `WP_HTML_Text_Replacement` — a pending lexical update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextReplacement {
    /// Byte offset where the replaced span starts.
    pub start: usize,
    /// Byte length of the replaced span.
    pub length: usize,
    /// Replacement text.
    pub text: String,
}

impl TextReplacement {
    /// `new WP_HTML_Text_Replacement( $start, $length, $text )`.
    pub fn new(start: usize, length: usize, text: impl Into<String>) -> Self {
        TextReplacement {
            start,
            length,
            text: text.into(),
        }
    }
}

/// Port of `WP_HTML_Attribute_Token` — a parsed attribute in a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttributeToken {
    /// Attribute name as found in the HTML (original casing).
    pub name: String,
    /// Byte offset of the value.
    pub value_starts_at: usize,
    /// Byte length of the raw value.
    pub value_length: usize,
    /// Byte offset where the attribute starts.
    pub start: usize,
    /// Byte length of the full attribute.
    pub length: usize,
    /// Whether the attribute is a boolean attribute (no `=`).
    pub is_true: bool,
}

/// The Tag Processor's parser state (`WP_HTML_Tag_Processor::STATE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParserState {
    /// `STATE_READY`
    Ready,
    /// `STATE_COMPLETE`
    Complete,
    /// `STATE_INCOMPLETE_INPUT`
    IncompleteInput,
    /// `STATE_MATCHED_TAG`
    MatchedTag,
    /// `STATE_TEXT_NODE`
    TextNode,
    /// `STATE_CDATA_NODE`
    CdataNode,
    /// `STATE_COMMENT`
    Comment,
    /// `STATE_DOCTYPE`
    Doctype,
    /// `STATE_PRESUMPTUOUS_TAG`
    PresumptuousTag,
    /// `STATE_FUNKY_COMMENT` (value `STATE_WP_FUNKY`)
    FunkyComment,
    /// `STATE_PROCESSING_INSTRUCTION`
    ProcessingInstruction,
}

impl ParserState {
    /// The PHP constant value.
    pub fn as_str(&self) -> &'static str {
        match self {
            ParserState::Ready => "STATE_READY",
            ParserState::Complete => "STATE_COMPLETE",
            ParserState::IncompleteInput => "STATE_INCOMPLETE_INPUT",
            ParserState::MatchedTag => "STATE_MATCHED_TAG",
            ParserState::TextNode => "STATE_TEXT_NODE",
            ParserState::CdataNode => "STATE_CDATA_NODE",
            ParserState::Comment => "STATE_COMMENT",
            ParserState::Doctype => "STATE_DOCTYPE",
            ParserState::PresumptuousTag => "STATE_PRESUMPTUOUS_TAG",
            ParserState::FunkyComment => "STATE_WP_FUNKY",
            ParserState::ProcessingInstruction => "STATE_PROCESSING_INSTRUCTION",
        }
    }
}

/// Comment sub-types (`WP_HTML_Tag_Processor::COMMENT_AS_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentType {
    /// `COMMENT_AS_ABRUPTLY_CLOSED_COMMENT`
    AbruptlyClosedComment,
    /// `COMMENT_AS_CDATA_LOOKALIKE`
    CdataLookalike,
    /// `COMMENT_AS_HTML_COMMENT`
    HtmlComment,
    /// `COMMENT_AS_PI_NODE_LOOKALIKE`
    PiNodeLookalike,
    /// `COMMENT_AS_INVALID_HTML`
    InvalidHtml,
}

impl CommentType {
    /// The PHP constant value.
    pub fn as_str(&self) -> &'static str {
        match self {
            CommentType::AbruptlyClosedComment => "COMMENT_AS_ABRUPTLY_CLOSED_COMMENT",
            CommentType::CdataLookalike => "COMMENT_AS_CDATA_LOOKALIKE",
            CommentType::HtmlComment => "COMMENT_AS_HTML_COMMENT",
            CommentType::PiNodeLookalike => "COMMENT_AS_PI_NODE_LOOKALIKE",
            CommentType::InvalidHtml => "COMMENT_AS_INVALID_HTML",
        }
    }
}

/// Document compatibility mode (`NO_QUIRKS_MODE`, `QUIRKS_MODE`, and the
/// `limited-quirks-mode` reported by `WP_HTML_Doctype_Info`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompatMode {
    /// `no-quirks-mode`
    NoQuirks,
    /// `limited-quirks-mode`
    LimitedQuirks,
    /// `quirks-mode`
    Quirks,
}

impl CompatMode {
    /// The PHP string value.
    pub fn as_str(&self) -> &'static str {
        match self {
            CompatMode::NoQuirks => "no-quirks-mode",
            CompatMode::LimitedQuirks => "limited-quirks-mode",
            CompatMode::Quirks => "quirks-mode",
        }
    }
}

/// Text node sub-classification (`TEXT_IS_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextNodeClassification {
    /// `TEXT_IS_GENERIC`
    Generic,
    /// `TEXT_IS_NULL_SEQUENCE`
    NullSequence,
    /// `TEXT_IS_WHITESPACE`
    Whitespace,
}

/// Parsing namespace: `html`, `math` or `svg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Namespace {
    /// `html`
    Html,
    /// `math`
    Math,
    /// `svg`
    Svg,
}

impl Namespace {
    /// The PHP string value.
    pub fn as_str(&self) -> &'static str {
        match self {
            Namespace::Html => "html",
            Namespace::Math => "math",
            Namespace::Svg => "svg",
        }
    }
    /// Parses `html`/`math`/`svg`.
    pub fn parse(s: &str) -> Option<Namespace> {
        match s {
            "html" => Some(Namespace::Html),
            "math" => Some(Namespace::Math),
            "svg" => Some(Namespace::Svg),
            _ => None,
        }
    }
}

/// An attribute value as returned by `get_attribute()`: PHP returns `true` for boolean
/// attributes and a decoded string otherwise (`null` is `None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttributeValue {
    /// A boolean attribute (`<input disabled>`).
    True,
    /// A decoded string value.
    Str(String),
}

impl AttributeValue {
    /// The string value, if not a boolean attribute.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            AttributeValue::Str(s) => Some(s),
            AttributeValue::True => None,
        }
    }
    /// Converts to a PHP-like value (`true` or string).
    pub fn to_value(&self) -> rf_core::Value {
        match self {
            AttributeValue::True => rf_core::Value::Bool(true),
            AttributeValue::Str(s) => rf_core::Value::String(s.clone()),
        }
    }
    /// PHP truthiness of the value.
    pub fn truthy(&self) -> bool {
        match self {
            AttributeValue::True => true,
            AttributeValue::Str(s) => !(s.is_empty() || s == "0"),
        }
    }
}

/// The value passed to `set_attribute()`: `true`, `false` (removes the attribute) or a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetAttributeValue {
    /// `true` / `false`.
    Bool(bool),
    /// A plain (unescaped) string value.
    Str(String),
}

impl From<bool> for SetAttributeValue {
    fn from(b: bool) -> Self {
        SetAttributeValue::Bool(b)
    }
}
impl From<&str> for SetAttributeValue {
    fn from(s: &str) -> Self {
        SetAttributeValue::Str(s.to_string())
    }
}
impl From<String> for SetAttributeValue {
    fn from(s: String) -> Self {
        SetAttributeValue::Str(s)
    }
}
impl From<&String> for SetAttributeValue {
    fn from(s: &String) -> Self {
        SetAttributeValue::Str(s.clone())
    }
}

/// Query for `next_tag()`: the PHP associative array `array( 'tag_name' => …, 'class_name' => …,
/// 'match_offset' => …, 'tag_closers' => 'visit', 'breadcrumbs' => … )`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagQuery {
    /// `tag_name`
    pub tag_name: Option<String>,
    /// `class_name`
    pub class_name: Option<String>,
    /// `match_offset` (1-based; values < 1 are ignored).
    pub match_offset: Option<i64>,
    /// `tag_closers => 'visit'`
    pub visit_closers: bool,
    /// `breadcrumbs` (HTML Processor only).
    pub breadcrumbs: Option<Vec<String>>,
    /// Set when the query came from a plain string (PHP `next_tag( 'img' )`); the HTML
    /// Processor treats a string query as a single-element breadcrumb query.
    pub string_form: bool,
}

impl TagQuery {
    /// An empty query (matches any tag opener).
    pub fn new() -> Self {
        Self::default()
    }
    /// Sets `tag_name`.
    pub fn tag_name(mut self, t: &str) -> Self {
        self.tag_name = Some(t.to_string());
        self
    }
    /// Sets `class_name`.
    pub fn class_name(mut self, c: &str) -> Self {
        self.class_name = Some(c.to_string());
        self
    }
    /// Sets `match_offset`.
    pub fn match_offset(mut self, n: i64) -> Self {
        self.match_offset = Some(n);
        self
    }
    /// Sets `tag_closers => 'visit'`.
    pub fn visit_closers(mut self) -> Self {
        self.visit_closers = true;
        self
    }
    /// Sets `breadcrumbs`.
    pub fn breadcrumbs(mut self, b: &[&str]) -> Self {
        self.breadcrumbs = Some(b.iter().map(|s| s.to_string()).collect());
        self
    }
}

/// Anything accepted as a `next_tag()` query: `()` (no query, PHP `null`), a tag name
/// (`&str`, PHP string query) or a [`TagQuery`].
pub trait IntoTagQuery {
    /// Converts into the optional query.
    fn into_tag_query(self) -> Option<TagQuery>;
}
impl IntoTagQuery for () {
    fn into_tag_query(self) -> Option<TagQuery> {
        None
    }
}
impl IntoTagQuery for &str {
    fn into_tag_query(self) -> Option<TagQuery> {
        Some(TagQuery {
            tag_name: Some(self.to_string()),
            string_form: true,
            ..Default::default()
        })
    }
}
impl IntoTagQuery for &String {
    fn into_tag_query(self) -> Option<TagQuery> {
        self.as_str().into_tag_query()
    }
}
impl IntoTagQuery for TagQuery {
    fn into_tag_query(self) -> Option<TagQuery> {
        Some(self)
    }
}
impl IntoTagQuery for &TagQuery {
    fn into_tag_query(self) -> Option<TagQuery> {
        Some(self.clone())
    }
}
impl IntoTagQuery for Option<TagQuery> {
    fn into_tag_query(self) -> Option<TagQuery> {
        self
    }
}
