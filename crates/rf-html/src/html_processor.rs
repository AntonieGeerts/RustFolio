//! Port of `WP_HTML_Processor` (wp-includes/html-api/class-wp-html-processor.php) and its
//! supporting classes `WP_HTML_Token`, `WP_HTML_Stack_Event`, `WP_HTML_Open_Elements`,
//! `WP_HTML_Active_Formatting_Elements`, `WP_HTML_Processor_State` and
//! `WP_HTML_Unsupported_Exception`.
//!
//! The PHP class extends `WP_HTML_Tag_Processor` and relies on virtual dispatch; here the
//! processor wraps a [`TagProcessor`] and re-implements every overridden method. Inherited
//! Tag Processor internals that call overridden methods are steered through
//! `TagProcessor::namespace_override` / `html_processor_mode`.
//!
//! PHP's reference-counted `WP_HTML_Token::__destruct()` (which releases the token's internal
//! bookmark) is emulated with `Drop` pushing the bookmark name onto a shared queue that the
//! processor drains before allocating new bookmarks.
//!
//! Recursion (`return $this->step()` inside the insertion-mode handlers and the recursive
//! `next_visitable_token()`) is trampolined into loops, which is observably equivalent
//! because every such call in the PHP source is a tail call.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::doctype::DoctypeInfo;
use crate::elements;
use crate::tag_processor::{
    TagProcessor, doing_it_wrong, qualified_attribute_name, qualified_tag_name, strspn_max,
};
use crate::types::*;

/// `WP_HTML_Processor::MAX_BOOKMARKS`.
pub const MAX_BOOKMARKS: usize = 10_000;
/// `WP_HTML_Processor::ERROR_UNSUPPORTED`.
pub const ERROR_UNSUPPORTED: &str = "unsupported";
/// `WP_HTML_Processor::ERROR_EXCEEDED_MAX_BOOKMARKS`.
pub const ERROR_EXCEEDED_MAX_BOOKMARKS: &str = "exceeded-max-bookmarks";

type ReleaseQueue = Rc<RefCell<Vec<String>>>;

/// Port of `WP_HTML_Token`: a node on the stack of open elements / list of active formatting
/// elements. Shared by reference (`Rc`); PHP object identity (`===`) is `Rc::ptr_eq`.
#[derive(Debug)]
pub struct HtmlToken {
    /// `$bookmark_name` (`None` for markers).
    pub bookmark_name: Option<String>,
    /// `$node_name`: upper-case tag name, `#text`, `#comment`, `html` (doctype), `marker`, …
    pub node_name: String,
    /// `$has_self_closing_flag`.
    pub has_self_closing_flag: bool,
    namespace: Cell<Namespace>,
    integration_node_type: Cell<Option<Namespace>>,
    on_destroy: Option<ReleaseQueue>,
}

/// Shared handle to a [`HtmlToken`].
pub type TokenRef = Rc<HtmlToken>;

impl HtmlToken {
    fn new(
        bookmark_name: Option<String>,
        node_name: &str,
        has_self_closing_flag: bool,
        on_destroy: Option<ReleaseQueue>,
    ) -> TokenRef {
        Rc::new(HtmlToken {
            bookmark_name,
            node_name: node_name.to_string(),
            has_self_closing_flag,
            namespace: Cell::new(Namespace::Html),
            integration_node_type: Cell::new(None),
            on_destroy,
        })
    }

    /// `$namespace`.
    pub fn namespace(&self) -> Namespace {
        self.namespace.get()
    }

    /// `$integration_node_type`: `Some(Math)` / `Some(Html)` for integration points.
    pub fn integration_node_type(&self) -> Option<Namespace> {
        self.integration_node_type.get()
    }

    /// PHP `clone $token` followed by overriding the bookmark name and clearing `on_destroy`.
    fn clone_as(&self, bookmark_name: Option<String>) -> TokenRef {
        Rc::new(HtmlToken {
            bookmark_name,
            node_name: self.node_name.clone(),
            has_self_closing_flag: self.has_self_closing_flag,
            namespace: Cell::new(self.namespace.get()),
            integration_node_type: Cell::new(self.integration_node_type.get()),
            on_destroy: None,
        })
    }

    fn parsing_namespace(&self) -> Namespace {
        if self.integration_node_type().is_some() {
            Namespace::Html
        } else {
            self.namespace()
        }
    }

    fn namespaced_name(&self) -> String {
        if self.namespace() == Namespace::Html {
            self.node_name.clone()
        } else {
            format!("{} {}", self.namespace().as_str(), self.node_name)
        }
    }
}

impl Drop for HtmlToken {
    /// `WP_HTML_Token::__destruct()`: calls `on_destroy( $bookmark_name )`.
    fn drop(&mut self) {
        if let (Some(q), Some(name)) = (&self.on_destroy, &self.bookmark_name)
            && let Ok(mut q) = q.try_borrow_mut() {
                q.push(name.clone());
            }
    }
}

/// `WP_HTML_Stack_Event::PUSH` / `POP`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackOperation {
    /// `'push'`
    Push,
    /// `'pop'`
    Pop,
}

/// Provenance of a stack event: `'real'` or `'virtual'`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provenance {
    /// `'real'`: the token appears in the HTML text.
    Real,
    /// `'virtual'`: implied by the parser.
    Virtual,
}

/// Port of `WP_HTML_Stack_Event`.
#[derive(Clone, Debug)]
pub struct StackEvent {
    /// `$token`.
    pub token: TokenRef,
    /// `$operation`.
    pub operation: StackOperation,
    /// `$provenance`.
    pub provenance: Provenance,
}

/// Insertion modes (`WP_HTML_Processor_State::INSERTION_MODE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum InsertionMode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InSelect,
    InSelectInTable,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
    /// PHP `false` (from `end()` on an empty template-modes stack).
    Unknown,
}

impl InsertionMode {
    /// The PHP constant value, e.g. `insertion-mode-in-body`.
    pub fn as_str(self) -> &'static str {
        use InsertionMode::*;
        match self {
            Initial => "insertion-mode-initial",
            BeforeHtml => "insertion-mode-before-html",
            BeforeHead => "insertion-mode-before-head",
            InHead => "insertion-mode-in-head",
            InHeadNoscript => "insertion-mode-in-head-noscript",
            AfterHead => "insertion-mode-after-head",
            InBody => "insertion-mode-in-body",
            InTable => "insertion-mode-in-table",
            InTableText => "insertion-mode-in-table-text",
            InCaption => "insertion-mode-in-caption",
            InColumnGroup => "insertion-mode-in-column-group",
            InTableBody => "insertion-mode-in-table-body",
            InRow => "insertion-mode-in-row",
            InCell => "insertion-mode-in-cell",
            InSelect => "insertion-mode-in-select",
            InSelectInTable => "insertion-mode-in-select-in-table",
            InTemplate => "insertion-mode-in-template",
            AfterBody => "insertion-mode-after-body",
            InFrameset => "insertion-mode-in-frameset",
            AfterFrameset => "insertion-mode-after-frameset",
            AfterAfterBody => "insertion-mode-after-after-body",
            AfterAfterFrameset => "insertion-mode-after-after-frameset",
            Unknown => "",
        }
    }
}

const SCOPE_DEFAULT: &[&str] = &[
    "APPLET",
    "CAPTION",
    "HTML",
    "TABLE",
    "TD",
    "TH",
    "MARQUEE",
    "OBJECT",
    "SELECT",
    "TEMPLATE",
    "math MI",
    "math MO",
    "math MN",
    "math MS",
    "math MTEXT",
    "math ANNOTATION-XML",
    "svg FOREIGNOBJECT",
    "svg DESC",
    "svg TITLE",
];
const SCOPE_LIST_ITEM: &[&str] = &[
    "APPLET",
    "BUTTON",
    "CAPTION",
    "HTML",
    "TABLE",
    "TD",
    "TH",
    "MARQUEE",
    "OBJECT",
    "OL",
    "SELECT",
    "TEMPLATE",
    "UL",
    "math MI",
    "math MO",
    "math MN",
    "math MS",
    "math MTEXT",
    "math ANNOTATION-XML",
    "svg FOREIGNOBJECT",
    "svg DESC",
    "svg TITLE",
];
const SCOPE_BUTTON: &[&str] = &[
    "APPLET",
    "BUTTON",
    "CAPTION",
    "HTML",
    "TABLE",
    "TD",
    "TH",
    "MARQUEE",
    "OBJECT",
    "SELECT",
    "TEMPLATE",
    "math MI",
    "math MO",
    "math MN",
    "math MS",
    "math MTEXT",
    "math ANNOTATION-XML",
    "svg FOREIGNOBJECT",
    "svg DESC",
    "svg TITLE",
];
const SCOPE_TABLE: &[&str] = &["HTML", "TABLE", "TEMPLATE"];
const H1_H6: &str = "(internal: H1 through H6 - do not use)";
const HEADINGS: &[&str] = &["H1", "H2", "H3", "H4", "H5", "H6"];

/// Port of `WP_HTML_Open_Elements` (the read-only part; mutations go through
/// [`HtmlProcessor`] so the push/pop handlers can run).
#[derive(Debug, Default)]
pub struct OpenElements {
    /// `$stack`, bottom first.
    pub stack: Vec<TokenRef>,
    has_p_in_button_scope: bool,
}

impl OpenElements {
    /// `at( $nth )` (1-based from the bottom).
    pub fn at(&self, nth: usize) -> Option<&TokenRef> {
        if nth == 0 {
            None
        } else {
            self.stack.get(nth - 1)
        }
    }

    /// `contains( $node_name )` (HTML namespace only).
    pub fn contains(&self, node_name: &str) -> bool {
        self.stack
            .iter()
            .rev()
            .any(|t| t.namespace() == Namespace::Html && t.node_name == node_name)
    }

    /// `contains_node( $token )` (identity).
    pub fn contains_node(&self, token: &TokenRef) -> bool {
        self.stack.iter().any(|t| Rc::ptr_eq(t, token))
    }

    /// `count()`.
    pub fn count(&self) -> usize {
        self.stack.len()
    }

    /// `current_node()`.
    pub fn current_node(&self) -> Option<&TokenRef> {
        self.stack.last()
    }

    /// `current_node_is( $identity )`.
    pub fn current_node_is(&self, identity: &str) -> bool {
        let Some(c) = self.stack.last() else {
            return false;
        };
        let n = c.node_name.as_str();
        n == identity
            || (identity == "#doctype" && n == "html")
            || (identity == "#tag" && !n.is_empty() && n.bytes().all(|b| b.is_ascii_uppercase()))
    }

    /// `has_element_in_specific_scope( $tag_name, $termination_list )`.
    pub fn has_element_in_specific_scope(&self, tag_name: &str, termination_list: &[&str]) -> bool {
        for node in self.stack.iter().rev() {
            let namespaced_name = node.namespaced_name();
            if namespaced_name == tag_name {
                return true;
            }
            if tag_name == H1_H6 && HEADINGS.contains(&namespaced_name.as_str()) {
                return true;
            }
            if termination_list.contains(&namespaced_name.as_str()) {
                return false;
            }
        }
        false
    }

    /// `has_element_in_scope()`.
    pub fn has_element_in_scope(&self, tag_name: &str) -> bool {
        self.has_element_in_specific_scope(tag_name, SCOPE_DEFAULT)
    }

    /// `has_element_in_list_item_scope()`.
    pub fn has_element_in_list_item_scope(&self, tag_name: &str) -> bool {
        self.has_element_in_specific_scope(tag_name, SCOPE_LIST_ITEM)
    }

    /// `has_element_in_button_scope()`.
    pub fn has_element_in_button_scope(&self, tag_name: &str) -> bool {
        self.has_element_in_specific_scope(tag_name, SCOPE_BUTTON)
    }

    /// `has_element_in_table_scope()`.
    pub fn has_element_in_table_scope(&self, tag_name: &str) -> bool {
        self.has_element_in_specific_scope(tag_name, SCOPE_TABLE)
    }

    /// `has_element_in_select_scope()` — deprecated in 7.1.0, always false.
    pub fn has_element_in_select_scope(&self, _tag_name: &str) -> bool {
        false
    }

    /// `has_p_in_button_scope()`.
    pub fn has_p_in_button_scope(&self) -> bool {
        self.has_p_in_button_scope
    }

    /// The node directly below `node` (first item of PHP `walk_up( $node )`).
    fn below(&self, node: &TokenRef) -> Option<TokenRef> {
        let i = self.stack.iter().rposition(|t| Rc::ptr_eq(t, node))?;
        if i == 0 {
            None
        } else {
            Some(self.stack[i - 1].clone())
        }
    }

    fn after_element_push(&mut self, item: &TokenRef) {
        let n = item.namespaced_name();
        if n == "P" {
            self.has_p_in_button_scope = true;
        } else if SCOPE_BUTTON.contains(&n.as_str()) {
            self.has_p_in_button_scope = false;
        }
    }

    fn after_element_pop(&mut self, item: &TokenRef) {
        let n = item.namespaced_name();
        if n == "P" || SCOPE_BUTTON.contains(&n.as_str()) {
            self.has_p_in_button_scope = self.has_element_in_button_scope("P");
        }
    }
}

/// Port of `WP_HTML_Active_Formatting_Elements`.
#[derive(Debug, Default)]
pub struct ActiveFormattingElements {
    stack: Vec<TokenRef>,
}

impl ActiveFormattingElements {
    /// `contains_node()` (compares bookmark names).
    pub fn contains_node(&self, token: &TokenRef) -> bool {
        self.stack
            .iter()
            .rev()
            .any(|t| t.bookmark_name == token.bookmark_name)
    }
    /// `count()`.
    pub fn count(&self) -> usize {
        self.stack.len()
    }
    /// `current_node()`.
    pub fn current_node(&self) -> Option<&TokenRef> {
        self.stack.last()
    }
    /// `insert_marker()`.
    pub fn insert_marker(&mut self) {
        self.push(HtmlToken::new(None, "marker", false, None));
    }
    /// `push()` (the "Noah's Ark clause" is a PHP @todo too).
    pub fn push(&mut self, token: TokenRef) {
        self.stack.push(token);
    }
    /// `remove_node()` (compares bookmark names).
    pub fn remove_node(&mut self, token: &TokenRef) -> bool {
        if let Some(i) = self
            .stack
            .iter()
            .rposition(|t| t.bookmark_name == token.bookmark_name)
        {
            self.stack.remove(i);
            return true;
        }
        false
    }
    /// `walk_down()`.
    pub fn walk_down(&self) -> impl Iterator<Item = &TokenRef> {
        self.stack.iter()
    }
    /// `walk_up()`.
    pub fn walk_up(&self) -> impl Iterator<Item = &TokenRef> {
        self.stack.iter().rev()
    }
    /// `clear_up_to_last_marker()`.
    pub fn clear_up_to_last_marker(&mut self) {
        while let Some(item) = self.stack.pop() {
            if item.node_name == "marker" {
                break;
            }
        }
    }
}

/// Port of `WP_HTML_Processor_State`.
#[derive(Debug)]
pub struct ProcessorState {
    /// `$stack_of_template_insertion_modes`.
    pub stack_of_template_insertion_modes: Vec<InsertionMode>,
    /// `$stack_of_open_elements`.
    pub stack_of_open_elements: OpenElements,
    /// `$active_formatting_elements`.
    pub active_formatting_elements: ActiveFormattingElements,
    /// `$current_token`.
    pub current_token: Option<TokenRef>,
    /// `$insertion_mode`.
    pub insertion_mode: InsertionMode,
    /// `$encoding`.
    pub encoding: Option<String>,
    /// `$encoding_confidence`: `tentative`, `certain` or `irrelevant`.
    pub encoding_confidence: &'static str,
    /// `$head_element`.
    pub head_element: Option<TokenRef>,
    /// `$form_element`.
    pub form_element: Option<TokenRef>,
    /// `$frameset_ok`.
    pub frameset_ok: bool,
}

impl Default for ProcessorState {
    fn default() -> Self {
        ProcessorState {
            stack_of_template_insertion_modes: Vec::new(),
            stack_of_open_elements: OpenElements::default(),
            active_formatting_elements: ActiveFormattingElements::default(),
            current_token: None,
            insertion_mode: InsertionMode::Initial,
            encoding: None,
            encoding_confidence: "tentative",
            head_element: None,
            form_element: None,
            frameset_ok: true,
        }
    }
}

/// Port of `WP_HTML_Unsupported_Exception`: describes why the parser bailed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedException {
    /// `getMessage()`.
    pub message: String,
    /// `$token_name`.
    pub token_name: String,
    /// `$token_at`.
    pub token_at: usize,
    /// `$token`: the raw token text.
    pub token: String,
    /// `$stack_of_open_elements` (node names).
    pub stack_of_open_elements: Vec<String>,
    /// `$active_formatting_elements` (node names).
    pub active_formatting_elements: Vec<String>,
}

/// `WP_HTML_Processor::PROCESS_NEXT_NODE` / `REPROCESS_CURRENT_NODE` / `PROCESS_CURRENT_NODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepMode {
    /// `PROCESS_NEXT_NODE`
    ProcessNext,
    /// `REPROCESS_CURRENT_NODE`
    Reprocess,
    /// `PROCESS_CURRENT_NODE`
    ProcessCurrent,
}

/// Internal: thrown `WP_HTML_Unsupported_Exception` or max-bookmarks `Exception`.
#[derive(Debug)]
struct Bail;

enum Flow {
    Done(bool),
    Step(StepMode),
}

type R = Result<Flow, Bail>;

fn done(b: bool) -> R {
    Ok(Flow::Done(b))
}
fn next() -> R {
    Ok(Flow::Step(StepMode::ProcessNext))
}
fn reprocess() -> R {
    Ok(Flow::Step(StepMode::Reprocess))
}

const SPECIAL_ATOMIC: &[&str] = &[
    "IFRAME", "NOEMBED", "NOFRAMES", "SCRIPT", "STYLE", "TEXTAREA", "TITLE", "XMP",
];

/// Port of `WP_HTML_Processor`: an HTML5 tree-construction-aware processor built on the Tag
/// Processor. Supports breadcrumbs, depth, implicit (virtual) elements and serialization.
#[derive(Debug)]
pub struct HtmlProcessor {
    tp: TagProcessor,
    state: ProcessorState,
    bookmark_counter: usize,
    last_error: Option<&'static str>,
    unsupported_exception: Option<UnsupportedException>,
    release_queue: ReleaseQueue,
    element_queue: VecDeque<StackEvent>,
    breadcrumbs: Vec<String>,
    current_element: Option<StackEvent>,
    context_node: Option<TokenRef>,
}

impl HtmlProcessor {
    fn new_internal(html: &str) -> Self {
        let mut tp = TagProcessor::new(html);
        tp.max_bookmarks = MAX_BOOKMARKS;
        tp.html_processor_mode = true;
        HtmlProcessor {
            tp,
            state: ProcessorState::default(),
            bookmark_counter: 0,
            last_error: None,
            unsupported_exception: None,
            release_queue: Rc::new(RefCell::new(Vec::new())),
            element_queue: VecDeque::new(),
            breadcrumbs: Vec::new(),
            current_element: None,
            context_node: None,
        }
    }

    /// `WP_HTML_Processor::create_fragment( $html )` with the default `<body>` context.
    pub fn create_fragment(html: &str) -> Option<Self> {
        Self::create_fragment_with_context(html, "<body>", "UTF-8")
    }

    /// `WP_HTML_Processor::create_fragment( $html, $context, $encoding )`. As in WordPress
    /// 7.1, only the `<body>` context and `UTF-8` encoding are supported (else `None`).
    pub fn create_fragment_with_context(html: &str, context: &str, encoding: &str) -> Option<Self> {
        if context != "<body>" || encoding != "UTF-8" {
            return None;
        }
        let mut context_processor =
            Self::create_full_parser(&format!("<!DOCTYPE html>{context}"), encoding)?;
        while context_processor.next_tag(()) {
            if !context_processor.is_virtual() {
                context_processor.set_bookmark("final_node");
            }
        }
        if !context_processor.has_bookmark("final_node") || !context_processor.seek("final_node") {
            doing_it_wrong(
                "WP_HTML_Processor::create_fragment",
                "No valid context element was detected.",
                "6.8.0",
            );
            return None;
        }
        context_processor.create_fragment_at_current_node(html)
    }

    /// `WP_HTML_Processor::create_full_parser( $html, $known_definite_encoding )`.
    pub fn create_full_parser(html: &str, known_definite_encoding: &str) -> Option<Self> {
        if known_definite_encoding != "UTF-8" {
            return None;
        }
        let mut p = Self::new_internal(html);
        p.state.encoding = Some(known_definite_encoding.to_string());
        p.state.encoding_confidence = "certain";
        Some(p)
    }

    fn create_fragment_at_current_node(&self, html: &str) -> Option<Self> {
        if self.get_token_type().as_deref() != Some("#tag") || self.is_tag_closer() {
            doing_it_wrong(
                "WP_HTML_Processor::create_fragment_at_current_node",
                "The context element must be a start tag.",
                "6.8.0",
            );
            return None;
        }
        let ce = self.current_element.as_ref()?;
        let tag_name = ce.token.node_name.clone();
        let namespace = ce.token.namespace();
        if namespace == Namespace::Html && elements::is_void(&tag_name) {
            doing_it_wrong(
                "WP_HTML_Processor::create_fragment_at_current_node",
                &format!("The context element cannot be a void element, found \"{tag_name}\"."),
                "6.8.0",
            );
            return None;
        }
        if namespace == Namespace::Html
            && [
                "IFRAME",
                "NOEMBED",
                "NOFRAMES",
                "SCRIPT",
                "STYLE",
                "TEXTAREA",
                "TITLE",
                "XMP",
                "PLAINTEXT",
            ]
            .contains(&tag_name.as_str())
        {
            doing_it_wrong(
                "WP_HTML_Processor::create_fragment_at_current_node",
                &format!("The context element \"{tag_name}\" is not supported."),
                "6.8.0",
            );
            return None;
        }

        let mut fp = Self::new_internal(html);
        fp.tp.compat_mode = self.tp.compat_mode;
        fp.tp.insert_bookmark_span("root-node", Span::new(0, 0));
        let root_node = HtmlToken::new(Some("root-node".into()), "HTML", false, None);
        fp.push_open(root_node);
        fp.tp.insert_bookmark_span("context-node", Span::new(0, 0));
        let context_node = ce.token.clone_as(Some("context-node".into()));
        fp.breadcrumbs = vec!["HTML".into(), context_node.node_name.clone()];
        let is_template = context_node.node_name == "TEMPLATE";
        fp.context_node = Some(context_node);
        if is_template {
            fp.state
                .stack_of_template_insertion_modes
                .push(InsertionMode::InTemplate);
        }
        fp.reset_insertion_mode_appropriately();

        for element in self.state.stack_of_open_elements.stack.iter().rev() {
            if element.node_name == "FORM" && element.namespace() == Namespace::Html {
                fp.state.form_element = Some(element.clone_as(None));
                break;
            }
        }
        fp.state.encoding_confidence = "irrelevant";
        fp.tp.set_parsing_namespace(ce.token.parsing_namespace());
        Some(fp)
    }

    // ---------------------------------------------------------------------------------
    // Bookmark release emulation (WP_HTML_Token::__destruct).
    // ---------------------------------------------------------------------------------

    fn flush_released(&mut self) {
        let names: Vec<String> = self.release_queue.borrow_mut().drain(..).collect();
        for n in names {
            self.tp.release_bookmark(&n);
        }
    }

    fn set_current_element(&mut self, ev: Option<StackEvent>) {
        self.tp.namespace_override = ev.as_ref().map(|e| e.token.namespace());
        self.current_element = ev;
    }

    // ---------------------------------------------------------------------------------
    // Stack of open elements with push/pop handlers.
    // ---------------------------------------------------------------------------------

    fn push_open(&mut self, token: TokenRef) {
        self.state.stack_of_open_elements.stack.push(token.clone());
        self.state.stack_of_open_elements.after_element_push(&token);
        let is_virtual = self.state.current_token.is_none() || self.is_tag_closer();
        let same_node = self
            .state
            .current_token
            .as_ref()
            .is_some_and(|c| c.node_name == token.node_name);
        let provenance = if !same_node || is_virtual {
            Provenance::Virtual
        } else {
            Provenance::Real
        };
        let ns = token.parsing_namespace();
        self.element_queue.push_back(StackEvent {
            token,
            operation: StackOperation::Push,
            provenance,
        });
        self.tp.set_parsing_namespace(ns);
    }

    fn after_element_pop(&mut self, item: TokenRef) {
        self.state.stack_of_open_elements.after_element_pop(&item);
        let is_virtual = self.state.current_token.is_none() || !self.is_tag_closer();
        let same_node = self
            .state
            .current_token
            .as_ref()
            .is_some_and(|c| c.node_name == item.node_name);
        let provenance = if !same_node || is_virtual {
            Provenance::Virtual
        } else {
            Provenance::Real
        };
        self.element_queue.push_back(StackEvent {
            token: item,
            operation: StackOperation::Pop,
            provenance,
        });
        let ns = self
            .get_adjusted_current_node()
            .map(|n| n.parsing_namespace())
            .unwrap_or(Namespace::Html);
        self.tp.set_parsing_namespace(ns);
    }

    fn pop_open(&mut self) -> bool {
        match self.state.stack_of_open_elements.stack.pop() {
            Some(item) => {
                self.after_element_pop(item);
                true
            }
            None => false,
        }
    }

    fn pop_until(&mut self, html_tag_name: &str) -> bool {
        while let Some(item) = self.state.stack_of_open_elements.current_node().cloned() {
            self.pop_open();
            if item.namespace() != Namespace::Html {
                continue;
            }
            if html_tag_name == H1_H6 && HEADINGS.contains(&item.node_name.as_str()) {
                return true;
            }
            if html_tag_name == item.node_name {
                return true;
            }
        }
        false
    }

    fn remove_open_node(&mut self, token: &TokenRef) -> bool {
        let stack = &mut self.state.stack_of_open_elements.stack;
        if let Some(i) = stack
            .iter()
            .rposition(|t| t.bookmark_name == token.bookmark_name)
        {
            let item = stack.remove(i);
            self.after_element_pop(item);
            return true;
        }
        false
    }

    fn clear_to_context(&mut self, stops: &[&str]) {
        while let Some(item) = self.state.stack_of_open_elements.current_node() {
            if stops.contains(&item.node_name.as_str()) {
                break;
            }
            self.pop_open();
        }
    }

    // ---------------------------------------------------------------------------------
    // Public interface.
    // ---------------------------------------------------------------------------------

    /// `get_last_error()`: `None`, `Some("unsupported")` or `Some("exceeded-max-bookmarks")`.
    pub fn get_last_error(&self) -> Option<&'static str> {
        self.last_error
    }

    /// `get_unsupported_exception()`.
    pub fn get_unsupported_exception(&self) -> Option<&UnsupportedException> {
        self.unsupported_exception.as_ref()
    }

    /// Read access to the parser state (`WP_HTML_Processor_State`).
    pub fn state(&self) -> &ProcessorState {
        &self.state
    }

    /// `next_tag( $query )`. A plain string query is a single-element breadcrumb query;
    /// `match_offset` is honored only together with `breadcrumbs`.
    pub fn next_tag(&mut self, query: impl IntoTagQuery) -> bool {
        let query = query.into_tag_query();
        let visit_closers = query
            .as_ref()
            .is_some_and(|q| q.visit_closers && !q.string_form);
        let Some(mut query) = query else {
            while self.next_token() {
                if self.get_token_type().as_deref() != Some("#tag") {
                    continue;
                }
                if !self.is_tag_closer() || visit_closers {
                    return true;
                }
            }
            return false;
        };
        if query.string_form {
            let crumb = query.tag_name.take().unwrap_or_default();
            query = TagQuery {
                breadcrumbs: Some(vec![crumb]),
                ..Default::default()
            };
        }
        let tag_name = query.tag_name.as_ref().map(|t| t.to_ascii_uppercase());
        let needs_class = query.class_name.clone();

        let Some(breadcrumbs) = query.breadcrumbs.clone() else {
            while self.next_token() {
                if self.get_token_type().as_deref() != Some("#tag") {
                    continue;
                }
                if let Some(t) = &tag_name
                    && Some(t.as_str()) != self.get_token_name().as_deref() {
                        continue;
                    }
                if let Some(c) = &needs_class
                    && self.has_class(c) != Some(true) {
                        continue;
                    }
                if !self.is_tag_closer() || visit_closers {
                    return true;
                }
            }
            return false;
        };

        let crumbs: Vec<&str> = breadcrumbs.iter().map(|s| s.as_str()).collect();
        let mut match_offset = query.match_offset.unwrap_or(1);
        while match_offset > 0 && self.next_token() {
            if self.get_token_type().as_deref() != Some("#tag") || self.is_tag_closer() {
                continue;
            }
            if let Some(c) = &needs_class
                && self.has_class(c) != Some(true) {
                    continue;
                }
            if self.matches_breadcrumbs(&crumbs) {
                match_offset -= 1;
                if match_offset == 0 {
                    return true;
                }
            }
        }
        false
    }

    /// `next_token()`: advances to the next real or virtual token.
    pub fn next_token(&mut self) -> bool {
        self.next_visitable_token()
    }

    fn next_visitable_token(&mut self) -> bool {
        loop {
            self.set_current_element(None);
            if self.last_error.is_some() {
                return false;
            }
            if self.element_queue.is_empty() {
                if self.step(StepMode::ProcessNext) {
                    continue;
                }
                if self.last_error.is_some() {
                    return false;
                }
            }
            let ev = self.element_queue.pop_front();
            self.set_current_element(ev.clone());
            let Some(ev) = ev else {
                while self.pop_open() {}
                if self.element_queue.is_empty() {
                    return false;
                }
                continue;
            };
            let is_pop = ev.operation == StackOperation::Pop;
            if ev.token.bookmark_name.as_deref() == Some("root-node") {
                continue;
            }
            if is_pop {
                self.breadcrumbs.pop();
            } else {
                self.breadcrumbs.push(ev.token.node_name.clone());
            }
            if is_pop && self.expects_closer(Some(&ev.token)) != Some(true) {
                continue;
            }
            return true;
        }
    }

    fn is_virtual(&self) -> bool {
        self.current_element
            .as_ref()
            .is_some_and(|e| e.provenance == Provenance::Virtual)
    }

    /// `is_tag_closer()`: virtual pop events of tags are closers.
    pub fn is_tag_closer(&self) -> bool {
        if self.is_virtual() {
            self.current_element
                .as_ref()
                .is_some_and(|e| e.operation == StackOperation::Pop)
                && self.get_token_type().as_deref() == Some("#tag")
        } else {
            self.tp.is_tag_closer()
        }
    }

    /// `matches_breadcrumbs( $breadcrumbs )` — `*` matches any element.
    pub fn matches_breadcrumbs(&self, breadcrumbs: &[&str]) -> bool {
        let Some(last) = breadcrumbs.last() else {
            return true;
        };
        if *last != "*" && self.get_tag().as_deref() != Some(last.to_ascii_uppercase().as_str()) {
            return false;
        }
        let mut pos = breadcrumbs.len() - 1;
        for node in self.breadcrumbs.iter().rev() {
            let crumb = breadcrumbs[pos].to_ascii_uppercase();
            if crumb != "*" && *node != crumb {
                return false;
            }
            if pos == 0 {
                return true;
            }
            pos -= 1;
        }
        false
    }

    /// `expects_closer( $node )`: whether the given node (or the current token) will have a
    /// closing event. `None` when there is no current token.
    pub fn expects_closer(&self, node: Option<&TokenRef>) -> Option<bool> {
        let (token_name, ns, self_closing) = match node {
            Some(n) => (n.node_name.clone(), n.namespace(), n.has_self_closing_flag),
            None => (
                self.get_token_name()?,
                self.get_namespace(),
                self.has_self_closing_flag(),
            ),
        };
        Some(
            !(token_name.starts_with('#')
                || token_name == "html"
                || (ns == Namespace::Html && elements::is_void(&token_name))
                || (ns == Namespace::Html && SPECIAL_ATOMIC.contains(&token_name.as_str()))
                || (ns != Namespace::Html && self_closing)),
        )
    }

    /// `step( $node_to_process )`: runs the tree builder on one token.
    pub fn step(&mut self, node_to_process: StepMode) -> bool {
        let mut node_to_process = node_to_process;
        loop {
            if self.last_error.is_some() {
                return false;
            }
            if node_to_process != StepMode::Reprocess
                && let Some(top) = self.state.stack_of_open_elements.current_node().cloned()
                    && self.expects_closer(Some(&top)) == Some(false) {
                        self.pop_open();
                    }
            if node_to_process == StepMode::ProcessNext {
                self.tp.base_class_next_token();
                if self.tp.parser_state == ParserState::TextNode {
                    self.tp.subdivide_text_appropriately();
                }
            }
            if matches!(
                self.tp.parser_state,
                ParserState::IncompleteInput | ParserState::Complete
            ) {
                return false;
            }

            let adjusted = self.get_adjusted_current_node();
            let is_closer = self.is_tag_closer();
            let is_start_tag = self.tp.parser_state == ParserState::MatchedTag && !is_closer;
            let token_name = self.get_token_name().unwrap_or_default();

            if node_to_process != StepMode::Reprocess {
                let Ok(bookmark_name) = self.bookmark_token() else {
                    return false;
                };
                let sc = self.has_self_closing_flag();
                self.state.current_token = Some(HtmlToken::new(
                    Some(bookmark_name),
                    &token_name,
                    sc,
                    Some(self.release_queue.clone()),
                ));
            }

            let parse_in_current_insertion_mode = self.state.stack_of_open_elements.count() == 0
                || adjusted.as_ref().is_some_and(|a| {
                    a.namespace() == Namespace::Html
                        || (a.integration_node_type() == Some(Namespace::Math)
                            && ((is_start_tag
                                && token_name != "MGLYPH"
                                && token_name != "MALIGNMARK")
                                || token_name == "#text"))
                        || (a.namespace() == Namespace::Math
                            && a.node_name == "ANNOTATION-XML"
                            && is_start_tag
                            && token_name == "SVG")
                        || (a.integration_node_type() == Some(Namespace::Html)
                            && (is_start_tag || token_name == "#text"))
                });
            drop(adjusted);

            let r = if !parse_in_current_insertion_mode {
                self.step_in_foreign_content()
            } else {
                self.dispatch_mode()
            };
            match r {
                Ok(Flow::Done(b)) => return b,
                Ok(Flow::Step(m)) => node_to_process = m,
                Err(Bail) => return false,
            }
        }
    }

    fn dispatch_mode(&mut self) -> R {
        use InsertionMode::*;
        match self.state.insertion_mode {
            Initial => self.step_initial(),
            BeforeHtml => self.step_before_html(),
            BeforeHead => self.step_before_head(),
            InHead => self.step_in_head(),
            InHeadNoscript => self.step_in_head_noscript(),
            AfterHead => self.step_after_head(),
            InBody => self.step_in_body(),
            InTable => self.step_in_table(),
            InTableText => self.step_in_table_text(),
            InCaption => self.step_in_caption(),
            InColumnGroup => self.step_in_column_group(),
            InTableBody => self.step_in_table_body(),
            InRow => self.step_in_row(),
            InCell => self.step_in_cell(),
            InTemplate => self.step_in_template(),
            AfterBody => self.step_after_body(),
            InFrameset => self.step_in_frameset(),
            AfterFrameset => self.step_after_frameset(),
            AfterAfterBody => self.step_after_after_body(),
            AfterAfterFrameset => self.step_after_after_frameset(),
            m @ (InSelect | InSelectInTable | Unknown) => Err(self.bail(&format!(
                "Unaware of the requested parsing mode: '{}'.",
                m.as_str()
            ))),
        }
    }

    /// `get_breadcrumbs()`.
    pub fn get_breadcrumbs(&self) -> Vec<String> {
        self.breadcrumbs.clone()
    }

    /// `get_current_depth()`.
    pub fn get_current_depth(&self) -> usize {
        self.breadcrumbs.len()
    }

    /// `WP_HTML_Processor::normalize( $html )`: parses a body fragment and re-serializes it.
    pub fn normalize(html: &str) -> Option<String> {
        Self::create_fragment(html)?.serialize()
    }

    /// `serialize()`: only valid before processing starts; `None` on parse errors.
    pub fn serialize(&mut self) -> Option<String> {
        if self.tp.parser_state != ParserState::Ready {
            tracing::warn!(
                "WP_HTML_Processor::serialize: An HTML Processor which has already started processing cannot serialize its contents. Serialize immediately after creating the instance."
            );
            return None;
        }
        let mut html = String::new();
        while self.next_token() {
            html.push_str(&self.serialize_token());
        }
        if let Some(e) = self.get_last_error() {
            tracing::warn!(
                "WP_HTML_Processor::serialize: Cannot serialize HTML Processor with parsing error: {e}."
            );
            return None;
        }
        Some(html)
    }

    /// `serialize_token()`: normalized HTML for the current token.
    pub fn serialize_token(&mut self) -> String {
        let mut html = String::new();
        let token_type = self.get_token_type();
        match token_type.as_deref() {
            Some("#doctype") => {
                if let Some(doctype) = self.get_doctype_info() {
                    html.push_str("<!DOCTYPE");
                    if let Some(name) = doctype
                        .name
                        .as_deref()
                        .filter(|n| !n.is_empty() && *n != "0")
                    {
                        html.push(' ');
                        html.push_str(name);
                    }
                    if let Some(p) = &doctype.public_identifier {
                        let q = if p.contains('"') { '\'' } else { '"' };
                        html.push_str(&format!(" PUBLIC {q}{p}{q}"));
                    }
                    if let Some(s) = &doctype.system_identifier {
                        if doctype.public_identifier.is_none() {
                            html.push_str(" SYSTEM");
                        }
                        let q = if s.contains('"') { '\'' } else { '"' };
                        html.push_str(&format!(" {q}{s}{q}"));
                    }
                    html.push('>');
                }
            }
            Some("#text") => {
                html.push_str(&escape_text_for_serialization(&self.get_modifiable_text()))
            }
            Some("#presumptuous-tag") => {}
            Some("#funky-comment") | Some("#comment") => {
                html.push_str(&format!(
                    "<!--{}-->",
                    self.get_full_comment_text().unwrap_or_default()
                ));
            }
            Some("#processing-instruction") => {
                html.push_str(&format!(
                    "<?{} {}?>",
                    self.get_tag().unwrap_or_default(),
                    self.get_modifiable_text()
                ));
            }
            Some("#cdata-section") => {
                html.push_str(&format!("<![CDATA[{}]]>", self.get_modifiable_text()));
            }
            _ => {}
        }
        if token_type.as_deref() != Some("#tag") {
            return html;
        }

        let tag_name = self.get_tag().unwrap_or_default();
        let in_html = self.get_namespace() == Namespace::Html;
        let qualified_name = if in_html {
            tag_name.to_ascii_lowercase()
        } else {
            self.get_qualified_tag_name().unwrap_or_default()
        };
        if self.is_tag_closer() {
            html.push_str(&format!("</{qualified_name}>"));
            return html;
        }
        let Some(attribute_names) = self.get_attribute_names_with_prefix("") else {
            html.push_str(&format!("<{qualified_name}>"));
            return html;
        };
        html.push('<');
        html.push_str(&qualified_name);
        let mut previous_attribute_was_true = false;
        let mut seen = std::collections::HashSet::new();
        for attribute_name in attribute_names {
            let qualified_attr = self
                .get_qualified_attribute_name(&attribute_name)
                .unwrap_or_default();
            let serialized_attribute_name = qualified_attr.replace(' ', ":");
            if !seen.insert(qualified_attr) {
                continue;
            }
            if previous_attribute_was_true && serialized_attribute_name.starts_with('=') {
                html.push_str("=\"\"");
            }
            html.push(' ');
            html.push_str(&serialized_attribute_name);
            let value = self.get_attribute(&attribute_name);
            if let Some(AttributeValue::Str(v)) = &value {
                html.push_str("=\"");
                html.push_str(&escape_text_for_serialization(v));
                html.push('"');
            }
            previous_attribute_was_true = matches!(value, Some(AttributeValue::True));
        }
        if !in_html && self.has_self_closing_flag() {
            html.push_str(" /");
        }
        html.push('>');
        if in_html && (tag_name == "TEXTAREA" || tag_name == "PRE" || tag_name == "LISTING") {
            html.push('\n');
        }
        if in_html && SPECIAL_ATOMIC.contains(&tag_name.as_str()) {
            let mut text = self.get_modifiable_text();
            if !matches!(
                tag_name.as_str(),
                "IFRAME" | "NOEMBED" | "NOFRAMES" | "SCRIPT" | "STYLE" | "XMP"
            ) {
                text = escape_text_for_serialization(&text);
            }
            html.push_str(&format!("{text}</{qualified_name}>"));
        }
        html
    }

    // ---------------------------------------------------------------------------------
    // Insertion modes.
    // ---------------------------------------------------------------------------------

    fn ct(&self) -> TokenRef {
        self.state
            .current_token
            .clone()
            .expect("current token while stepping")
    }

    fn insert_current(&mut self) {
        let t = self.ct();
        self.push_open(t);
    }

    /// `"{$op_sigil}{$token_name}"` with the sigil from `parent::is_tag_closer()`.
    fn op_parent(&self) -> String {
        let token_name = self.get_token_name().unwrap_or_default();
        let sigil = if self.get_token_type().as_deref() == Some("#tag") {
            if self.tp.is_tag_closer() { "-" } else { "+" }
        } else {
            ""
        };
        format!("{sigil}{token_name}")
    }

    /// Same with `$this->is_tag_closer()`.
    fn op_this(&self) -> String {
        let token_name = self.get_token_name().unwrap_or_default();
        let sigil = if self.get_token_type().as_deref() == Some("#tag") {
            if self.is_tag_closer() { "-" } else { "+" }
        } else {
            ""
        };
        format!("{sigil}{token_name}")
    }

    /// `"{$op_sigil}{$tag_name}"` using `get_tag()` (table-related modes).
    fn op_tag(&self) -> String {
        format!(
            "{}{}",
            if self.is_tag_closer() { "-" } else { "+" },
            self.get_tag().unwrap_or_default()
        )
    }

    fn text_is(&self, c: TextNodeClassification) -> bool {
        self.tp.text_node_classification == c
    }

    fn step_initial(&mut self) -> R {
        let op = self.op_parent();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return next();
                }
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => {
                if let Some(d) = self.get_doctype_info()
                    && d.indicated_compatibility_mode == "quirks" {
                        self.tp.compat_mode = CompatMode::Quirks;
                    }
                self.state.insertion_mode = InsertionMode::BeforeHtml;
                self.insert_current();
                return done(true);
            }
            _ => {}
        }
        self.tp.compat_mode = CompatMode::Quirks;
        self.state.insertion_mode = InsertionMode::BeforeHtml;
        reprocess()
    }

    fn step_before_html(&mut self) -> R {
        let is_closer = self.tp.is_tag_closer();
        let op = self.op_parent();
        let mut anything_else = false;
        match op.as_str() {
            "html" => return next(),
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return next();
                }
                anything_else = true;
            }
            "+HTML" => {
                self.insert_current();
                self.state.insertion_mode = InsertionMode::BeforeHead;
                return done(true);
            }
            "-HEAD" | "-BODY" | "-HTML" => anything_else = true,
            _ => {}
        }
        if !anything_else && is_closer {
            return next();
        }
        self.insert_virtual_node("HTML", None)?;
        self.state.insertion_mode = InsertionMode::BeforeHead;
        reprocess()
    }

    fn step_before_head(&mut self) -> R {
        let is_closer = self.tp.is_tag_closer();
        let op = self.op_parent();
        let mut anything_else = false;
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return next();
                }
                anything_else = true;
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "+HEAD" => {
                self.insert_current();
                self.state.head_element = self.state.current_token.clone();
                self.state.insertion_mode = InsertionMode::InHead;
                return done(true);
            }
            "-HEAD" | "-BODY" | "-HTML" => anything_else = true,
            _ => {}
        }
        if !anything_else && is_closer {
            return next();
        }
        let head = self.insert_virtual_node("HEAD", None)?;
        self.state.head_element = Some(head);
        self.state.insertion_mode = InsertionMode::InHead;
        reprocess()
    }

    fn step_in_head(&mut self) -> R {
        let is_closer = self.tp.is_tag_closer();
        let op = self.op_parent();
        let mut anything_else = false;
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    self.insert_current();
                    return done(true);
                }
                anything_else = true;
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "+BASE" | "+BASEFONT" | "+BGSOUND" | "+LINK" => {
                self.insert_current();
                return done(true);
            }
            "+META" => {
                self.insert_current();
                if self.state.encoding_confidence != "tentative" {
                    return done(true);
                }
                if let Some(AttributeValue::Str(_)) = self.get_attribute("charset") {
                    return Err(self
                        .bail("Cannot yet process META tags with charset to determine encoding."));
                }
                let http_equiv = self.get_attribute("http-equiv");
                let content = self.get_attribute("content");
                if let (Some(AttributeValue::Str(h)), Some(AttributeValue::Str(_))) =
                    (&http_equiv, &content)
                    && h.eq_ignore_ascii_case("Content-Type") {
                        return Err(self.bail("Cannot yet process META tags with http-equiv Content-Type to determine encoding."));
                    }
                return done(true);
            }
            "+TITLE" | "+NOFRAMES" | "+STYLE" | "+SCRIPT" => {
                self.insert_current();
                return done(true);
            }
            "+NOSCRIPT" => {
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InHeadNoscript;
                return done(true);
            }
            "-HEAD" => {
                self.pop_open();
                self.state.insertion_mode = InsertionMode::AfterHead;
                return done(true);
            }
            "-BODY" | "-HTML" => anything_else = true,
            "+TEMPLATE" => {
                self.state.active_formatting_elements.insert_marker();
                self.state.frameset_ok = false;
                self.state.insertion_mode = InsertionMode::InTemplate;
                self.state
                    .stack_of_template_insertion_modes
                    .push(InsertionMode::InTemplate);
                self.insert_current();
                return done(true);
            }
            "-TEMPLATE" => {
                if !self.state.stack_of_open_elements.contains("TEMPLATE") {
                    return next();
                }
                self.generate_implied_end_tags_thoroughly();
                self.pop_until("TEMPLATE");
                self.state
                    .active_formatting_elements
                    .clear_up_to_last_marker();
                self.state.stack_of_template_insertion_modes.pop();
                self.reset_insertion_mode_appropriately();
                return done(true);
            }
            _ => {}
        }
        if !anything_else && (op == "+HEAD" || is_closer) {
            return next();
        }
        self.pop_open();
        self.state.insertion_mode = InsertionMode::AfterHead;
        reprocess()
    }

    fn step_in_head_noscript(&mut self) -> R {
        let is_closer = self.tp.is_tag_closer();
        let op = self.op_parent();
        let mut anything_else = false;
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return self.step_in_head();
                }
                anything_else = true;
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "-NOSCRIPT" => {
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InHead;
                return done(true);
            }
            "#comment"
            | "#funky-comment"
            | "#presumptuous-tag"
            | "#processing-instruction"
            | "+BASEFONT"
            | "+BGSOUND"
            | "+LINK"
            | "+META"
            | "+NOFRAMES"
            | "+STYLE" => return self.step_in_head(),
            _ => {}
        }
        if !anything_else && (op == "+HEAD" || op == "+NOSCRIPT" || is_closer) {
            return next();
        }
        self.pop_open();
        self.state.insertion_mode = InsertionMode::InHead;
        reprocess()
    }

    fn step_after_head(&mut self) -> R {
        let is_closer = self.tp.is_tag_closer();
        let op = self.op_parent();
        let mut anything_else = false;
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    self.insert_current();
                    return done(true);
                }
                anything_else = true;
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "+BODY" => {
                self.insert_current();
                self.state.frameset_ok = false;
                self.state.insertion_mode = InsertionMode::InBody;
                return done(true);
            }
            "+FRAMESET" => {
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InFrameset;
                return done(true);
            }
            "+BASE" | "+BASEFONT" | "+BGSOUND" | "+LINK" | "+META" | "+NOFRAMES" | "+SCRIPT"
            | "+STYLE" | "+TEMPLATE" | "+TITLE" => {
                return Err(
                    self.bail("Cannot process elements after HEAD which reopen the HEAD element.")
                );
            }
            "-TEMPLATE" => return self.step_in_head(),
            "-BODY" | "-HTML" => anything_else = true,
            _ => {}
        }
        if !anything_else && (op == "+HEAD" || is_closer) {
            return next();
        }
        self.insert_virtual_node("BODY", None)?;
        self.state.insertion_mode = InsertionMode::InBody;
        reprocess()
    }

    fn step_in_body(&mut self) -> R {
        let token_name = self.get_token_name().unwrap_or_default();
        let op = self.op_parent();
        let soe_p = |s: &Self| s.state.stack_of_open_elements.has_p_in_button_scope();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::NullSequence) {
                    return next();
                }
                self.reconstruct_active_formatting_elements()?;
                if self.text_is(TextNodeClassification::Generic) {
                    self.state.frameset_ok = false;
                }
                self.insert_current();
                return done(true);
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+HTML" => return next(),
            "+BASE" | "+BASEFONT" | "+BGSOUND" | "+LINK" | "+META" | "+NOFRAMES" | "+SCRIPT"
            | "+STYLE" | "+TEMPLATE" | "+TITLE" | "-TEMPLATE" => return self.step_in_head(),
            "+BODY" => {
                let soe = &self.state.stack_of_open_elements;
                if soe.count() == 1
                    || soe.at(2).map(|t| t.node_name.as_str()) != Some("BODY")
                    || soe.contains("TEMPLATE")
                {
                    return next();
                }
                self.state.frameset_ok = false;
                return next();
            }
            "+FRAMESET" => {
                let soe = &self.state.stack_of_open_elements;
                if soe.count() == 1
                    || soe.at(2).map(|t| t.node_name.as_str()) != Some("BODY")
                    || !self.state.frameset_ok
                {
                    return next();
                }
                return Err(self.bail("Cannot process non-ignored FRAMESET tags."));
            }
            "-BODY" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("BODY")
                {
                    return next();
                }
                self.state.insertion_mode = InsertionMode::AfterBody;
                return next();
            }
            "-HTML" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("BODY")
                {
                    return next();
                }
                self.state.insertion_mode = InsertionMode::AfterBody;
                return reprocess();
            }
            "+ADDRESS" | "+ARTICLE" | "+ASIDE" | "+BLOCKQUOTE" | "+CENTER" | "+DETAILS"
            | "+DIALOG" | "+DIR" | "+DIV" | "+DL" | "+FIELDSET" | "+FIGCAPTION" | "+FIGURE"
            | "+FOOTER" | "+HEADER" | "+HGROUP" | "+MAIN" | "+MENU" | "+NAV" | "+OL" | "+P"
            | "+SEARCH" | "+SECTION" | "+SUMMARY" | "+UL" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                self.insert_current();
                return done(true);
            }
            "+H1" | "+H2" | "+H3" | "+H4" | "+H5" | "+H6" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                if self
                    .state
                    .stack_of_open_elements
                    .current_node()
                    .is_some_and(|c| HEADINGS.contains(&c.node_name.as_str()))
                {
                    self.pop_open();
                }
                self.insert_current();
                return done(true);
            }
            "+PRE" | "+LISTING" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "+FORM" => {
                let stack_contains_template =
                    self.state.stack_of_open_elements.contains("TEMPLATE");
                if self.state.form_element.is_some() && !stack_contains_template {
                    return next();
                }
                if soe_p(self) {
                    self.close_a_p_element();
                }
                self.insert_current();
                if !stack_contains_template {
                    self.state.form_element = self.state.current_token.clone();
                }
                return done(true);
            }
            "+DD" | "+DT" | "+LI" => {
                self.state.frameset_ok = false;
                let mut node = self.state.stack_of_open_elements.current_node().cloned();
                let is_li = token_name == "LI";
                while let Some(n) = node.clone() {
                    let hit = if is_li {
                        n.node_name == "LI"
                    } else {
                        n.node_name == "DD" || n.node_name == "DT"
                    };
                    if hit {
                        let node_name = if is_li {
                            "LI".to_string()
                        } else {
                            n.node_name.clone()
                        };
                        self.generate_implied_end_tags(Some(&node_name));
                        self.pop_until(&node_name);
                        break;
                    }
                    if n.node_name != "ADDRESS"
                        && n.node_name != "DIV"
                        && n.node_name != "P"
                        && is_special_token(&n)
                    {
                        break;
                    }
                    match self.state.stack_of_open_elements.below(&n) {
                        Some(b) => node = Some(b),
                        None => break,
                    }
                }
                if soe_p(self) {
                    self.close_a_p_element();
                }
                self.insert_current();
                return done(true);
            }
            "+PLAINTEXT" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                return Err(self.bail("Cannot process PLAINTEXT elements."));
            }
            "+BUTTON" => {
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("BUTTON")
                {
                    self.generate_implied_end_tags(None);
                    self.pop_until("BUTTON");
                }
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "-ADDRESS" | "-ARTICLE" | "-ASIDE" | "-BLOCKQUOTE" | "-BUTTON" | "-CENTER"
            | "-DETAILS" | "-DIALOG" | "-DIR" | "-DIV" | "-DL" | "-FIELDSET" | "-FIGCAPTION"
            | "-FIGURE" | "-FOOTER" | "-HEADER" | "-HGROUP" | "-LISTING" | "-MAIN" | "-MENU"
            | "-NAV" | "-OL" | "-PRE" | "-SEARCH" | "-SECTION" | "-SELECT" | "-SUMMARY" | "-UL" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope(&token_name)
                {
                    return next();
                }
                self.generate_implied_end_tags(None);
                self.pop_until(&token_name);
                return done(true);
            }
            "-FORM" => {
                if !self.state.stack_of_open_elements.contains("TEMPLATE") {
                    let node = self.state.form_element.clone();
                    let Some(node) = node.filter(|_| {
                        self.state
                            .stack_of_open_elements
                            .has_element_in_scope("FORM")
                    }) else {
                        return next();
                    };
                    self.state.form_element = None;
                    self.generate_implied_end_tags(None);
                    if !self
                        .state
                        .stack_of_open_elements
                        .current_node()
                        .is_some_and(|c| Rc::ptr_eq(c, &node))
                    {
                        return Err(self.bail(
                            "Cannot close a FORM when other elements remain open as this would throw off the breadcrumbs for the following tokens.",
                        ));
                    }
                    self.remove_open_node(&node);
                    return done(true);
                } else {
                    if !self
                        .state
                        .stack_of_open_elements
                        .has_element_in_scope("FORM")
                    {
                        return next();
                    }
                    self.generate_implied_end_tags(None);
                    self.pop_until("FORM");
                    return done(true);
                }
            }
            "-P" => {
                if !soe_p(self) {
                    self.insert_current();
                }
                self.close_a_p_element();
                return done(true);
            }
            "-DD" | "-DT" | "-LI" => {
                let soe = &self.state.stack_of_open_elements;
                if (token_name == "LI" && !soe.has_element_in_list_item_scope("LI"))
                    || (token_name != "LI" && !soe.has_element_in_scope(&token_name))
                {
                    return next();
                }
                self.generate_implied_end_tags(Some(&token_name));
                self.pop_until(&token_name);
                return done(true);
            }
            "-H1" | "-H2" | "-H3" | "-H4" | "-H5" | "-H6" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope(H1_H6)
                {
                    return next();
                }
                self.generate_implied_end_tags(None);
                self.pop_until(H1_H6);
                return done(true);
            }
            "+A" => {
                let items: Vec<TokenRef> = self
                    .state
                    .active_formatting_elements
                    .walk_up()
                    .cloned()
                    .collect();
                for item in items {
                    match item.node_name.as_str() {
                        "marker" => break,
                        "A" => {
                            self.run_adoption_agency_algorithm()?;
                            self.state.active_formatting_elements.remove_node(&item);
                            self.remove_open_node(&item);
                            break;
                        }
                        _ => {}
                    }
                }
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                let t = self.ct();
                self.state.active_formatting_elements.push(t);
                return done(true);
            }
            "+B" | "+BIG" | "+CODE" | "+EM" | "+FONT" | "+I" | "+S" | "+SMALL" | "+STRIKE"
            | "+STRONG" | "+TT" | "+U" => {
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                let t = self.ct();
                self.state.active_formatting_elements.push(t);
                return done(true);
            }
            "+NOBR" => {
                self.reconstruct_active_formatting_elements()?;
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("NOBR")
                {
                    self.run_adoption_agency_algorithm()?;
                    self.reconstruct_active_formatting_elements()?;
                }
                self.insert_current();
                let t = self.ct();
                self.state.active_formatting_elements.push(t);
                return done(true);
            }
            "-A" | "-B" | "-BIG" | "-CODE" | "-EM" | "-FONT" | "-I" | "-NOBR" | "-S" | "-SMALL"
            | "-STRIKE" | "-STRONG" | "-TT" | "-U" => {
                self.run_adoption_agency_algorithm()?;
                return done(true);
            }
            "+APPLET" | "+MARQUEE" | "+OBJECT" => {
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                self.state.active_formatting_elements.insert_marker();
                self.state.frameset_ok = false;
                return done(true);
            }
            "-APPLET" | "-MARQUEE" | "-OBJECT" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope(&token_name)
                {
                    return next();
                }
                self.generate_implied_end_tags(None);
                self.pop_until(&token_name);
                self.state
                    .active_formatting_elements
                    .clear_up_to_last_marker();
                return done(true);
            }
            "+TABLE" => {
                if self.tp.compat_mode != CompatMode::Quirks && soe_p(self) {
                    self.close_a_p_element();
                }
                self.insert_current();
                self.state.frameset_ok = false;
                self.state.insertion_mode = InsertionMode::InTable;
                return done(true);
            }
            "+AREA" | "+BR" | "+EMBED" | "+IMG" | "+KEYGEN" | "+WBR" => {
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "+INPUT" => {
                if self
                    .context_node
                    .as_ref()
                    .is_some_and(|c| c.node_name == "SELECT")
                {
                    return next();
                }
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("SELECT")
                {
                    self.pop_until("SELECT");
                }
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                match self.get_attribute("type") {
                    Some(AttributeValue::Str(t)) if t.eq_ignore_ascii_case("hidden") => {}
                    _ => self.state.frameset_ok = false,
                }
                return done(true);
            }
            "+PARAM" | "+SOURCE" | "+TRACK" => {
                self.insert_current();
                return done(true);
            }
            "+HR" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("SELECT")
                {
                    self.generate_implied_end_tags(None);
                }
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "+IMAGE" => return Err(self.bail("Cannot process an IMAGE tag. (Don't ask.)")),
            "+TEXTAREA" => {
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "+XMP" => {
                if soe_p(self) {
                    self.close_a_p_element();
                }
                self.reconstruct_active_formatting_elements()?;
                self.state.frameset_ok = false;
                self.insert_current();
                return done(true);
            }
            "+IFRAME" => {
                self.state.frameset_ok = false;
                self.insert_current();
                return done(true);
            }
            "+NOEMBED" => {
                self.insert_current();
                return done(true);
            }
            "+SELECT" => {
                if self
                    .context_node
                    .as_ref()
                    .is_some_and(|c| c.node_name == "SELECT")
                {
                    return next();
                }
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("SELECT")
                {
                    self.pop_until("SELECT");
                    return next();
                }
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                self.state.frameset_ok = false;
                return done(true);
            }
            "+OPTION" | "+OPTGROUP" => {
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("SELECT")
                {
                    if op == "+OPTION" {
                        self.generate_implied_end_tags(Some("OPTGROUP"));
                    } else {
                        self.generate_implied_end_tags(None);
                    }
                } else if self.state.stack_of_open_elements.current_node_is("OPTION") {
                    self.pop_open();
                }
                self.reconstruct_active_formatting_elements()?;
                self.insert_current();
                return done(true);
            }
            "+RB" | "+RTC" => {
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("RUBY")
                {
                    self.generate_implied_end_tags(None);
                }
                self.insert_current();
                return done(true);
            }
            "+RP" | "+RT" => {
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("RUBY")
                {
                    self.generate_implied_end_tags(Some("RTC"));
                }
                self.insert_current();
                return done(true);
            }
            "+MATH" | "+SVG" => {
                self.reconstruct_active_formatting_elements()?;
                let t = self.ct();
                t.namespace.set(if op == "+MATH" {
                    Namespace::Math
                } else {
                    Namespace::Svg
                });
                self.push_open(t.clone());
                if t.has_self_closing_flag {
                    self.pop_open();
                }
                return done(true);
            }
            "+CAPTION" | "+COL" | "+COLGROUP" | "+FRAME" | "+HEAD" | "+TBODY" | "+TD"
            | "+TFOOT" | "+TH" | "+THEAD" | "+TR" => return next(),
            _ => {}
        }
        if !self.tp.is_tag_closer() {
            self.reconstruct_active_formatting_elements()?;
            self.insert_current();
            done(true)
        } else {
            self.in_body_any_other_end_tag()
        }
    }

    fn in_body_any_other_end_tag(&mut self) -> R {
        let token_name = self.get_token_name().unwrap_or_default();
        let stack: Vec<TokenRef> = self
            .state
            .stack_of_open_elements
            .stack
            .iter()
            .rev()
            .cloned()
            .collect();
        let mut node: Option<TokenRef> = None;
        for n in stack {
            node = Some(n.clone());
            if n.namespace() == Namespace::Html && token_name == n.node_name {
                break;
            }
            if is_special_token(&n) {
                return next();
            }
        }
        self.generate_implied_end_tags(Some(&token_name));
        if let Some(node) = node {
            while let Some(item) = self.state.stack_of_open_elements.current_node().cloned() {
                self.pop_open();
                if Rc::ptr_eq(&node, &item) {
                    return done(true);
                }
            }
        }
        Err(self.bail("Should not have been able to reach end of \"any other end tag\" IN BODY processing. Check HTML API code."))
    }

    fn step_in_table(&mut self) -> R {
        let op = self.op_parent();
        match op.as_str() {
            "#text" => {
                let current_node_name = self
                    .state
                    .stack_of_open_elements
                    .current_node()
                    .map(|c| c.node_name.clone());
                if let Some(n) = current_node_name
                    && matches!(
                        n.as_str(),
                        "TABLE" | "TBODY" | "TEMPLATE" | "TFOOT" | "THEAD" | "TR"
                    ) {
                        if self.text_is(TextNodeClassification::NullSequence) {
                            return next();
                        }
                        if self.text_is(TextNodeClassification::Whitespace) {
                            self.insert_current();
                            return done(true);
                        }
                        return Err(self.bail("Foster parenting is not supported."));
                    }
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+CAPTION" => {
                self.clear_to_context(&["TABLE", "TEMPLATE", "HTML"]);
                self.state.active_formatting_elements.insert_marker();
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InCaption;
                return done(true);
            }
            "+COLGROUP" => {
                self.clear_to_context(&["TABLE", "TEMPLATE", "HTML"]);
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InColumnGroup;
                return done(true);
            }
            "+COL" => {
                self.clear_to_context(&["TABLE", "TEMPLATE", "HTML"]);
                self.insert_virtual_node("COLGROUP", None)?;
                self.state.insertion_mode = InsertionMode::InColumnGroup;
                return reprocess();
            }
            "+TBODY" | "+TFOOT" | "+THEAD" => {
                self.clear_to_context(&["TABLE", "TEMPLATE", "HTML"]);
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InTableBody;
                return done(true);
            }
            "+TD" | "+TH" | "+TR" => {
                self.clear_to_context(&["TABLE", "TEMPLATE", "HTML"]);
                self.insert_virtual_node("TBODY", None)?;
                self.state.insertion_mode = InsertionMode::InTableBody;
                return reprocess();
            }
            "+TABLE" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("TABLE")
                {
                    return next();
                }
                self.pop_until("TABLE");
                self.reset_insertion_mode_appropriately();
                return reprocess();
            }
            "-TABLE" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("TABLE")
                {
                    return next();
                }
                self.pop_until("TABLE");
                self.reset_insertion_mode_appropriately();
                return done(true);
            }
            "-BODY" | "-CAPTION" | "-COL" | "-COLGROUP" | "-HTML" | "-TBODY" | "-TD" | "-TFOOT"
            | "-TH" | "-THEAD" | "-TR" => return next(),
            "+STYLE" | "+SCRIPT" | "+TEMPLATE" | "-TEMPLATE" => return self.step_in_head(),
            "+INPUT" => {
                if let Some(AttributeValue::Str(t)) = self.get_attribute("type")
                    && t.eq_ignore_ascii_case("hidden") {
                        self.insert_current();
                        return done(true);
                    }
            }
            "+FORM" => {
                if self
                    .state
                    .stack_of_open_elements
                    .has_element_in_scope("TEMPLATE")
                    || self.state.form_element.is_some()
                {
                    return next();
                }
                self.insert_current();
                self.state.form_element = self.state.current_token.clone();
                self.pop_open();
                return done(true);
            }
            _ => {}
        }
        Err(self.bail("Foster parenting is not supported."))
    }

    fn step_in_table_text(&mut self) -> R {
        Err(self.bail(&format!(
            "No support for parsing in the {} state.",
            InsertionMode::InTableText.as_str()
        )))
    }

    fn step_in_caption(&mut self) -> R {
        let op = self.op_tag();
        match op.as_str() {
            "-CAPTION" | "+CAPTION" | "+COL" | "+COLGROUP" | "+TBODY" | "+TD" | "+TFOOT"
            | "+TH" | "+THEAD" | "+TR" | "-TABLE" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("CAPTION")
                {
                    return next();
                }
                self.generate_implied_end_tags(None);
                self.pop_until("CAPTION");
                self.state
                    .active_formatting_elements
                    .clear_up_to_last_marker();
                self.state.insertion_mode = InsertionMode::InTable;
                if op == "-CAPTION" {
                    return done(true);
                }
                reprocess()
            }
            "-BODY" | "-COL" | "-COLGROUP" | "-HTML" | "-TBODY" | "-TD" | "-TFOOT" | "-TH"
            | "-THEAD" | "-TR" => next(),
            _ => self.step_in_body(),
        }
    }

    fn step_in_column_group(&mut self) -> R {
        let op = self.op_parent();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    self.insert_current();
                    return done(true);
                }
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                return done(true);
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "+COL" => {
                self.insert_current();
                self.pop_open();
                return done(true);
            }
            "-COLGROUP" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .current_node_is("COLGROUP")
                {
                    return next();
                }
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTable;
                return done(true);
            }
            "-COL" => return next(),
            "+TEMPLATE" | "-TEMPLATE" => return self.step_in_head(),
            _ => {}
        }
        if !self
            .state
            .stack_of_open_elements
            .current_node_is("COLGROUP")
        {
            return next();
        }
        self.pop_open();
        self.state.insertion_mode = InsertionMode::InTable;
        reprocess()
    }

    fn step_in_table_body(&mut self) -> R {
        let tag_name = self.get_tag().unwrap_or_default();
        let op = self.op_tag();
        match op.as_str() {
            "+TR" => {
                self.clear_to_context(&["TBODY", "TFOOT", "THEAD", "TEMPLATE", "HTML"]);
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InRow;
                done(true)
            }
            "+TH" | "+TD" => {
                self.clear_to_context(&["TBODY", "TFOOT", "THEAD", "TEMPLATE", "HTML"]);
                self.insert_virtual_node("TR", None)?;
                self.state.insertion_mode = InsertionMode::InRow;
                reprocess()
            }
            "-TBODY" | "-TFOOT" | "-THEAD" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope(&tag_name)
                {
                    return next();
                }
                self.clear_to_context(&["TBODY", "TFOOT", "THEAD", "TEMPLATE", "HTML"]);
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTable;
                done(true)
            }
            "+CAPTION" | "+COL" | "+COLGROUP" | "+TBODY" | "+TFOOT" | "+THEAD" | "-TABLE" => {
                let soe = &self.state.stack_of_open_elements;
                if !soe.has_element_in_table_scope("TBODY")
                    && !soe.has_element_in_table_scope("THEAD")
                    && !soe.has_element_in_table_scope("TFOOT")
                {
                    return next();
                }
                self.clear_to_context(&["TBODY", "TFOOT", "THEAD", "TEMPLATE", "HTML"]);
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTable;
                reprocess()
            }
            "-BODY" | "-CAPTION" | "-COL" | "-COLGROUP" | "-HTML" | "-TD" | "-TH" | "-TR" => next(),
            _ => self.step_in_table(),
        }
    }

    fn step_in_row(&mut self) -> R {
        let tag_name = self.get_tag().unwrap_or_default();
        let op = self.op_tag();
        const ROW_CTX: &[&str] = &["TR", "TEMPLATE", "HTML"];
        match op.as_str() {
            "+TH" | "+TD" => {
                self.clear_to_context(ROW_CTX);
                self.insert_current();
                self.state.insertion_mode = InsertionMode::InCell;
                self.state.active_formatting_elements.insert_marker();
                done(true)
            }
            "-TR" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("TR")
                {
                    return next();
                }
                self.clear_to_context(ROW_CTX);
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTableBody;
                done(true)
            }
            "+CAPTION" | "+COL" | "+COLGROUP" | "+TBODY" | "+TFOOT" | "+THEAD" | "+TR"
            | "-TABLE" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("TR")
                {
                    return next();
                }
                self.clear_to_context(ROW_CTX);
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTableBody;
                reprocess()
            }
            "-TBODY" | "-TFOOT" | "-THEAD" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope(&tag_name)
                {
                    return next();
                }
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope("TR")
                {
                    return next();
                }
                self.clear_to_context(ROW_CTX);
                self.pop_open();
                self.state.insertion_mode = InsertionMode::InTableBody;
                reprocess()
            }
            "-BODY" | "-CAPTION" | "-COL" | "-COLGROUP" | "-HTML" | "-TD" | "-TH" => next(),
            _ => self.step_in_table(),
        }
    }

    fn step_in_cell(&mut self) -> R {
        let tag_name = self.get_tag().unwrap_or_default();
        let op = self.op_tag();
        match op.as_str() {
            "-TD" | "-TH" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope(&tag_name)
                {
                    return next();
                }
                self.generate_implied_end_tags(None);
                self.pop_until(&tag_name);
                self.state
                    .active_formatting_elements
                    .clear_up_to_last_marker();
                self.state.insertion_mode = InsertionMode::InRow;
                done(true)
            }
            "+CAPTION" | "+COL" | "+COLGROUP" | "+TBODY" | "+TD" | "+TFOOT" | "+TH" | "+THEAD"
            | "+TR" => {
                self.close_cell();
                reprocess()
            }
            "-BODY" | "-CAPTION" | "-COL" | "-COLGROUP" | "-HTML" => next(),
            "-TABLE" | "-TBODY" | "-TFOOT" | "-THEAD" | "-TR" => {
                if !self
                    .state
                    .stack_of_open_elements
                    .has_element_in_table_scope(&tag_name)
                {
                    return next();
                }
                self.close_cell();
                reprocess()
            }
            _ => self.step_in_body(),
        }
    }

    fn step_in_template(&mut self) -> R {
        let is_closer = self.is_tag_closer();
        let op = self.op_this();
        let swap = |s: &mut Self, m: InsertionMode| {
            s.state.stack_of_template_insertion_modes.pop();
            s.state.stack_of_template_insertion_modes.push(m);
            s.state.insertion_mode = m;
        };
        match op.as_str() {
            "#text"
            | "#comment"
            | "#funky-comment"
            | "#presumptuous-tag"
            | "#processing-instruction"
            | "html" => return self.step_in_body(),
            "+BASE" | "+BASEFONT" | "+BGSOUND" | "+LINK" | "+META" | "+NOFRAMES" | "+SCRIPT"
            | "+STYLE" | "+TEMPLATE" | "+TITLE" | "-TEMPLATE" => return self.step_in_head(),
            "+CAPTION" | "+COLGROUP" | "+TBODY" | "+TFOOT" | "+THEAD" => {
                swap(self, InsertionMode::InTable);
                return reprocess();
            }
            "+COL" => {
                swap(self, InsertionMode::InColumnGroup);
                return reprocess();
            }
            "+TR" => {
                swap(self, InsertionMode::InTableBody);
                return reprocess();
            }
            "+TD" | "+TH" => {
                swap(self, InsertionMode::InRow);
                return reprocess();
            }
            _ => {}
        }
        if !is_closer {
            swap(self, InsertionMode::InBody);
            return reprocess();
        }
        next()
    }

    fn step_after_body(&mut self) -> R {
        let op = self.op_this();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return self.step_in_body();
                }
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                return Err(self.bail("Content outside of BODY is unsupported."));
            }
            "html" => return next(),
            "+HTML" => return self.step_in_body(),
            "-HTML" => {
                if self.context_node.is_some() {
                    return next();
                }
                self.state.insertion_mode = InsertionMode::AfterAfterBody;
                return next();
            }
            _ => {}
        }
        self.state.insertion_mode = InsertionMode::InBody;
        reprocess()
    }

    fn step_in_frameset(&mut self) -> R {
        let op = self.op_this();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return self.step_in_body();
                }
                Err(self.bail("Non-whitespace characters cannot be handled in frameset."))
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                done(true)
            }
            "html" => next(),
            "+HTML" => self.step_in_body(),
            "+FRAMESET" => {
                self.insert_current();
                done(true)
            }
            "-FRAMESET" => {
                if self.state.stack_of_open_elements.current_node_is("HTML") {
                    return next();
                }
                self.pop_open();
                if self.context_node.is_none()
                    && !self
                        .state
                        .stack_of_open_elements
                        .current_node_is("FRAMESET")
                {
                    self.state.insertion_mode = InsertionMode::AfterFrameset;
                }
                done(true)
            }
            "+FRAME" => {
                self.insert_current();
                self.pop_open();
                done(true)
            }
            "+NOFRAMES" => self.step_in_head(),
            _ => next(),
        }
    }

    fn step_after_frameset(&mut self) -> R {
        let op = self.op_this();
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return self.step_in_body();
                }
                Err(self.bail("Non-whitespace characters cannot be handled in after frameset"))
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_current();
                done(true)
            }
            "html" => next(),
            "+HTML" => self.step_in_body(),
            "-HTML" => {
                self.state.insertion_mode = InsertionMode::AfterAfterFrameset;
                next()
            }
            "+NOFRAMES" => self.step_in_head(),
            _ => next(),
        }
    }

    fn step_after_after_body(&mut self) -> R {
        let op = self.op_this();
        match op.as_str() {
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                return Err(self.bail("Content outside of HTML is unsupported."));
            }
            "html" | "+HTML" => return self.step_in_body(),
            "#text"
                if self.text_is(TextNodeClassification::Whitespace) => {
                    return self.step_in_body();
                }
            _ => {}
        }
        self.state.insertion_mode = InsertionMode::InBody;
        reprocess()
    }

    fn step_after_after_frameset(&mut self) -> R {
        let op = self.op_this();
        match op.as_str() {
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                Err(self.bail("Content outside of HTML is unsupported."))
            }
            "html" | "+HTML" => self.step_in_body(),
            "#text" => {
                if self.text_is(TextNodeClassification::Whitespace) {
                    return self.step_in_body();
                }
                Err(self
                    .bail("Non-whitespace characters cannot be handled in after after frameset."))
            }
            "+NOFRAMES" => self.step_in_head(),
            _ => next(),
        }
    }

    fn step_in_foreign_content(&mut self) -> R {
        let tag_name = self.get_token_name().unwrap_or_default();
        let mut op = self.op_this();
        if op == "+FONT"
            && (self.get_attribute("color").is_some()
                || self.get_attribute("face").is_some()
                || self.get_attribute("size").is_some())
        {
            op = "+FONT with attributes".into();
        }
        match op.as_str() {
            "#text" => {
                if self.text_is(TextNodeClassification::Generic) {
                    self.state.frameset_ok = false;
                }
                self.insert_foreign_element()?;
                return done(true);
            }
            "#cdata-section" => {
                let ct = self.ct();
                if let Some(span) = ct
                    .bookmark_name
                    .as_ref()
                    .and_then(|b| self.tp.get_bookmark(b))
                {
                    let start = span.start + 9;
                    let len = span.length.saturating_sub(12);
                    if strspn_max(self.tp.html.as_bytes(), b"\0 \t\n\x0c\r", start, len) != len {
                        self.state.frameset_ok = false;
                    }
                }
                self.insert_foreign_element()?;
                return done(true);
            }
            "#comment" | "#funky-comment" | "#presumptuous-tag" | "#processing-instruction" => {
                self.insert_foreign_element()?;
                return done(true);
            }
            "html" => return next(),
            "+B"
            | "+BIG"
            | "+BLOCKQUOTE"
            | "+BODY"
            | "+BR"
            | "+CENTER"
            | "+CODE"
            | "+DD"
            | "+DIV"
            | "+DL"
            | "+DT"
            | "+EM"
            | "+EMBED"
            | "+H1"
            | "+H2"
            | "+H3"
            | "+H4"
            | "+H5"
            | "+H6"
            | "+HEAD"
            | "+HR"
            | "+I"
            | "+IMG"
            | "+LI"
            | "+LISTING"
            | "+MENU"
            | "+META"
            | "+NOBR"
            | "+OL"
            | "+P"
            | "+PRE"
            | "+RUBY"
            | "+S"
            | "+SMALL"
            | "+SPAN"
            | "+STRONG"
            | "+STRIKE"
            | "+SUB"
            | "+SUP"
            | "+TABLE"
            | "+TT"
            | "+U"
            | "+UL"
            | "+VAR"
            | "+FONT with attributes"
            | "-BR"
            | "-P" => {
                while let Some(current_node) = self.state.stack_of_open_elements.current_node() {
                    if current_node.integration_node_type().is_some()
                        || current_node.namespace() == Namespace::Html
                    {
                        break;
                    }
                    self.pop_open();
                }
                return self.dispatch_mode();
            }
            _ => {}
        }

        if !self.is_tag_closer() {
            self.insert_foreign_element()?;
            if self.ct().has_self_closing_flag {
                self.pop_open();
            }
            return done(true);
        }
        let ct = self.ct();
        if ct.node_name == "SCRIPT" && ct.namespace() == Namespace::Svg {
            self.pop_open();
            return done(true);
        }

        let Some(mut node) = self.state.stack_of_open_elements.current_node().cloned() else {
            return Err(self.bail("Should not have been able to reach end of IN FOREIGN CONTENT processing. Check HTML API code."));
        };
        loop {
            if self
                .state
                .stack_of_open_elements
                .at(1)
                .is_some_and(|b| Rc::ptr_eq(b, &node))
            {
                return done(true);
            }
            if node.node_name.eq_ignore_ascii_case(&tag_name) {
                while let Some(item) = self.state.stack_of_open_elements.current_node().cloned() {
                    self.pop_open();
                    if Rc::ptr_eq(&node, &item) {
                        return done(true);
                    }
                }
            }
            if let Some(b) = self.state.stack_of_open_elements.below(&node) {
                node = b;
            }
            if node.namespace() != Namespace::Html {
                continue;
            }
            return self.dispatch_mode();
        }
    }

    // ---------------------------------------------------------------------------------
    // Internal helpers.
    // ---------------------------------------------------------------------------------

    fn bail(&mut self, message: &str) -> Bail {
        let ct = self.state.current_token.clone();
        let here = ct
            .as_ref()
            .and_then(|t| t.bookmark_name.as_ref())
            .and_then(|b| self.tp.get_bookmark(b))
            .unwrap_or(Span::new(0, 0));
        let token = crate::tag_processor::sub(&self.tp.html, here.start, here.length).into_owned();
        self.last_error = Some(ERROR_UNSUPPORTED);
        self.unsupported_exception = Some(UnsupportedException {
            message: message.to_string(),
            token_name: ct.as_ref().map(|t| t.node_name.clone()).unwrap_or_default(),
            token_at: here.start,
            token,
            stack_of_open_elements: self
                .state
                .stack_of_open_elements
                .stack
                .iter()
                .map(|t| t.node_name.clone())
                .collect(),
            active_formatting_elements: self
                .state
                .active_formatting_elements
                .walk_down()
                .map(|t| t.node_name.clone())
                .collect(),
        });
        Bail
    }

    fn bookmark_token(&mut self) -> Result<String, Bail> {
        self.flush_released();
        self.bookmark_counter += 1;
        let name = self.bookmark_counter.to_string();
        if !self.tp.set_bookmark(&name) {
            self.last_error = Some(ERROR_EXCEEDED_MAX_BOOKMARKS);
            return Err(Bail);
        }
        Ok(name)
    }

    fn close_a_p_element(&mut self) {
        self.generate_implied_end_tags(Some("P"));
        self.pop_until("P");
    }

    fn generate_implied_end_tags(&mut self, except_for_this_element: Option<&str>) {
        const IMPLIED: &[&str] = &[
            "DD", "DT", "LI", "OPTGROUP", "OPTION", "P", "RB", "RP", "RT", "RTC",
        ];
        loop {
            let soe = &self.state.stack_of_open_elements;
            let excluded = except_for_this_element.is_some_and(|e| soe.current_node_is(e));
            if excluded
                || !soe
                    .current_node()
                    .is_some_and(|c| IMPLIED.contains(&c.node_name.as_str()))
            {
                break;
            }
            self.pop_open();
        }
    }

    fn generate_implied_end_tags_thoroughly(&mut self) {
        const IMPLIED: &[&str] = &[
            "CAPTION", "COLGROUP", "DD", "DT", "LI", "OPTGROUP", "OPTION", "P", "RB", "RP", "RT",
            "RTC", "TBODY", "TD", "TFOOT", "TH", "THEAD", "TR",
        ];
        while self
            .state
            .stack_of_open_elements
            .current_node()
            .is_some_and(|c| IMPLIED.contains(&c.node_name.as_str()))
        {
            self.pop_open();
        }
    }

    fn get_adjusted_current_node(&self) -> Option<TokenRef> {
        if self.context_node.is_some() && self.state.stack_of_open_elements.count() == 1 {
            return self.context_node.clone();
        }
        self.state.stack_of_open_elements.current_node().cloned()
    }

    fn reconstruct_active_formatting_elements(&mut self) -> Result<bool, Bail> {
        let Some(last_entry) = self
            .state
            .active_formatting_elements
            .current_node()
            .cloned()
        else {
            return Ok(false);
        };
        if last_entry.node_name == "marker"
            || self.state.stack_of_open_elements.contains_node(&last_entry)
        {
            return Ok(false);
        }
        Err(self.bail("Cannot reconstruct active formatting elements when advancing and rewinding is required."))
    }

    fn reset_insertion_mode_appropriately(&mut self) {
        let stack: Vec<TokenRef> = self.state.stack_of_open_elements.stack.clone();
        let first_node = stack.first().cloned();
        let mut last = false;
        for n in stack.iter().rev() {
            let mut node = n.clone();
            if first_node.as_ref().is_some_and(|f| Rc::ptr_eq(f, &node)) {
                last = true;
                if let Some(c) = &self.context_node {
                    node = c.clone();
                }
            }
            if node.namespace() != Namespace::Html {
                continue;
            }
            let mode = match node.node_name.as_str() {
                "TD" | "TH" if !last => Some(InsertionMode::InCell),
                "TR" => Some(InsertionMode::InRow),
                "TBODY" | "THEAD" | "TFOOT" => Some(InsertionMode::InTableBody),
                "CAPTION" => Some(InsertionMode::InCaption),
                "COLGROUP" => Some(InsertionMode::InColumnGroup),
                "TABLE" => Some(InsertionMode::InTable),
                "TEMPLATE" => Some(
                    self.state
                        .stack_of_template_insertion_modes
                        .last()
                        .copied()
                        .unwrap_or(InsertionMode::Unknown),
                ),
                "HEAD" if !last => Some(InsertionMode::InHead),
                "BODY" => Some(InsertionMode::InBody),
                "FRAMESET" => Some(InsertionMode::InFrameset),
                "HTML" => Some(if self.state.head_element.is_some() {
                    InsertionMode::AfterHead
                } else {
                    InsertionMode::BeforeHead
                }),
                _ => None,
            };
            if let Some(m) = mode {
                self.state.insertion_mode = m;
                return;
            }
        }
        self.state.insertion_mode = InsertionMode::InBody;
    }

    fn run_adoption_agency_algorithm(&mut self) -> Result<(), Bail> {
        let subject = self.get_tag();
        if let Some(current_node) = self.state.stack_of_open_elements.current_node().cloned()
            && subject.as_deref() == Some(current_node.node_name.as_str())
                && !self
                    .state
                    .active_formatting_elements
                    .contains_node(&current_node)
            {
                self.pop_open();
                return Ok(());
            }
        // PHP: `while ( $budget-- > 0 ) { if ( $outer_loop_counter++ >= 8 ) return; … }` — every
        // path through the loop body returns or bails, so it runs exactly once and the
        // trailing "looping required" bail is unreachable.
        {
            let mut formatting_element = None;
            for item in self.state.active_formatting_elements.walk_up() {
                if item.node_name == "marker" {
                    break;
                }
                if subject.as_deref() == Some(item.node_name.as_str()) {
                    formatting_element = Some(item.clone());
                    break;
                }
            }
            let Some(formatting_element) = formatting_element else {
                return Err(
                    self.bail("Cannot run adoption agency when \"any other end tag\" is required.")
                );
            };
            if !self
                .state
                .stack_of_open_elements
                .contains_node(&formatting_element)
            {
                self.state
                    .active_formatting_elements
                    .remove_node(&formatting_element);
                return Ok(());
            }
            if !self
                .state
                .stack_of_open_elements
                .has_element_in_scope(&formatting_element.node_name)
            {
                return Ok(());
            }
            let mut is_above_formatting_element = true;
            let mut furthest_block = None;
            for item in &self.state.stack_of_open_elements.stack {
                if is_above_formatting_element
                    && formatting_element.bookmark_name != item.bookmark_name
                {
                    continue;
                }
                if is_above_formatting_element {
                    is_above_formatting_element = false;
                    continue;
                }
                if is_special_token(item) {
                    furthest_block = Some(item.clone());
                    break;
                }
            }
            if furthest_block.is_none() {
                while let Some(item) = self.state.stack_of_open_elements.current_node().cloned() {
                    self.pop_open();
                    if formatting_element.bookmark_name == item.bookmark_name {
                        self.state
                            .active_formatting_elements
                            .remove_node(&formatting_element);
                        return Ok(());
                    }
                }
            }
            Err(self.bail("Cannot extract common ancestor in adoption agency algorithm."))
        }
    }

    fn close_cell(&mut self) {
        self.generate_implied_end_tags(None);
        while let Some(element) = self.state.stack_of_open_elements.current_node().cloned() {
            self.pop_open();
            if element.node_name == "TD" || element.node_name == "TH" {
                break;
            }
        }
        self.state
            .active_formatting_elements
            .clear_up_to_last_marker();
        self.state.insertion_mode = InsertionMode::InRow;
    }

    fn insert_foreign_element(&mut self) -> Result<(), Bail> {
        let token = self.ct();
        let ns = self
            .get_adjusted_current_node()
            .map(|n| n.namespace())
            .unwrap_or(Namespace::Html);
        token.namespace.set(ns);
        if self.is_mathml_integration_point() {
            token.integration_node_type.set(Some(Namespace::Math));
        } else if self.is_html_integration_point()? {
            token.integration_node_type.set(Some(Namespace::Html));
        }
        self.push_open(token);
        Ok(())
    }

    fn insert_virtual_node(
        &mut self,
        token_name: &str,
        bookmark_name: Option<&str>,
    ) -> Result<TokenRef, Bail> {
        let here = self
            .ct()
            .bookmark_name
            .as_ref()
            .and_then(|b| self.tp.get_bookmark(b))
            .unwrap_or(Span::new(0, 0));
        let name = match bookmark_name {
            Some(n) => n.to_string(),
            None => self.bookmark_token()?,
        };
        self.tp
            .insert_bookmark_span(&name, Span::new(here.start, 0));
        let token = HtmlToken::new(Some(name), token_name, false, None);
        self.push_open(token.clone());
        Ok(token)
    }

    fn is_mathml_integration_point(&self) -> bool {
        let Some(ct) = &self.state.current_token else {
            return false;
        };
        if ct.namespace() != Namespace::Math || !ct.node_name.starts_with('M') {
            return false;
        }
        matches!(ct.node_name.as_str(), "MI" | "MO" | "MN" | "MS" | "MTEXT")
    }

    fn is_html_integration_point(&mut self) -> Result<bool, Bail> {
        let Some(ct) = self.state.current_token.clone() else {
            return Ok(false);
        };
        match ct.namespace() {
            Namespace::Html => Ok(false),
            Namespace::Svg => Ok(matches!(
                ct.node_name.as_str(),
                "DESC" | "FOREIGNOBJECT" | "TITLE"
            )),
            Namespace::Math => {
                if ct.node_name != "ANNOTATION-XML" {
                    return Ok(false);
                }
                Ok(match self.get_attribute("encoding") {
                    Some(AttributeValue::Str(e)) => {
                        e.eq_ignore_ascii_case("application/xhtml+xml")
                            || e.eq_ignore_ascii_case("text/html")
                    }
                    _ => false,
                })
            }
        }
    }

    // ---------------------------------------------------------------------------------
    // Overridden Tag Processor methods.
    // ---------------------------------------------------------------------------------

    /// `get_namespace()`: the current element's namespace.
    pub fn get_namespace(&self) -> Namespace {
        match &self.current_element {
            Some(e) => e.token.namespace(),
            None => self.tp.get_namespace(),
        }
    }

    /// `get_tag()`: virtual nodes report their node name; `IMAGE` becomes `IMG`; `None` after
    /// an error.
    pub fn get_tag(&self) -> Option<String> {
        if self.last_error.is_some() {
            return None;
        }
        if self.is_virtual() {
            return self
                .current_element
                .as_ref()
                .map(|e| e.token.node_name.clone());
        }
        self.tp.get_tag()
    }

    /// `has_self_closing_flag()` (false for virtual nodes).
    pub fn has_self_closing_flag(&self) -> bool {
        !self.is_virtual() && self.tp.has_self_closing_flag()
    }

    /// `get_token_name()`.
    pub fn get_token_name(&self) -> Option<String> {
        if self.is_virtual() {
            return self
                .current_element
                .as_ref()
                .map(|e| e.token.node_name.clone());
        }
        if self.tp.parser_state == ParserState::MatchedTag {
            return self.get_tag();
        }
        self.tp.get_token_name()
    }

    /// `get_token_type()`.
    pub fn get_token_type(&self) -> Option<String> {
        if self.is_virtual() {
            let node_name = &self.current_element.as_ref()?.token.node_name;
            let c = node_name.as_bytes().first().copied().unwrap_or(0);
            if c.is_ascii_uppercase() {
                return Some("#tag".into());
            }
            if node_name == "html" {
                return Some("#doctype".into());
            }
            return Some(node_name.clone());
        }
        self.tp.get_token_type()
    }

    /// `get_attribute()` (`None` on virtual nodes).
    pub fn get_attribute(&mut self, name: &str) -> Option<AttributeValue> {
        if self.is_virtual() {
            None
        } else {
            self.tp.get_attribute(name)
        }
    }

    /// `set_attribute()` (false on virtual nodes).
    pub fn set_attribute(&mut self, name: &str, value: impl Into<SetAttributeValue>) -> bool {
        !self.is_virtual() && self.tp.set_attribute(name, value)
    }

    /// `set_attribute()` with the request's filter-aware URL escaping (see
    /// [`crate::TagProcessor::set_attribute_ctx`]; false on virtual nodes).
    pub fn set_attribute_ctx(&mut self, ctx: &rf_core::Ctx, name: &str, value: impl Into<SetAttributeValue>) -> bool {
        !self.is_virtual() && self.tp.set_attribute_ctx(ctx, name, value)
    }

    /// `remove_attribute()` (false on virtual nodes).
    pub fn remove_attribute(&mut self, name: &str) -> bool {
        !self.is_virtual() && self.tp.remove_attribute(name)
    }

    /// `get_attribute_names_with_prefix()` (`None` on virtual nodes).
    pub fn get_attribute_names_with_prefix(&mut self, prefix: &str) -> Option<Vec<String>> {
        if self.is_virtual() {
            None
        } else {
            self.tp.get_attribute_names_with_prefix(prefix)
        }
    }

    /// `add_class()` (false on virtual nodes).
    pub fn add_class(&mut self, class_name: &str) -> bool {
        !self.is_virtual() && self.tp.add_class(class_name)
    }

    /// `remove_class()` (false on virtual nodes).
    pub fn remove_class(&mut self, class_name: &str) -> bool {
        !self.is_virtual() && self.tp.remove_class(class_name)
    }

    /// `has_class()` (`None` on virtual nodes).
    pub fn has_class(&mut self, wanted_class: &str) -> Option<bool> {
        if self.is_virtual() {
            None
        } else {
            self.tp.has_class(wanted_class)
        }
    }

    /// `class_list()` (`None` on virtual nodes).
    pub fn class_list(&mut self) -> Option<Vec<String>> {
        if self.is_virtual() {
            None
        } else {
            Some(self.tp.class_list())
        }
    }

    /// `get_modifiable_text()` (empty on virtual nodes).
    pub fn get_modifiable_text(&self) -> String {
        if self.is_virtual() {
            String::new()
        } else {
            self.tp.get_modifiable_text()
        }
    }

    /// `set_modifiable_text()` (inherited). PHP's implementation switches on `$this->get_tag()`,
    /// which dispatches to this class: after a parse error, or on a virtual token, that name
    /// differs from the underlying tag and no atomic-element branch matches.
    pub fn set_modifiable_text(&mut self, text: &str) -> bool {
        if self.tp.parser_state == ParserState::MatchedTag
            && self.get_namespace() == Namespace::Html
            && self.get_tag() != self.tp.get_tag()
        {
            doing_it_wrong(
                "WP_HTML_Tag_Processor::set_modifiable_text",
                "Only the IFRAME, NOEMBED, NOFRAMES, SCRIPT, STYLE, TEXTAREA, TITLE, and XMP tags support setting modifiable text.",
                "7.1.0",
            );
            return false;
        }
        self.tp.set_modifiable_text(text)
    }

    /// `get_comment_type()` (`None` on virtual nodes).
    pub fn get_comment_type(&self) -> Option<CommentType> {
        if self.is_virtual() {
            None
        } else {
            self.tp.get_comment_type()
        }
    }

    /// `get_full_comment_text()` (inherited). PHP's inherited implementation dispatches to
    /// this class's `get_comment_type()`, `get_modifiable_text()` and `get_tag()`, so
    /// virtual (implied) tokens report no comment text even while the underlying tag
    /// processor is paused on a comment.
    pub fn get_full_comment_text(&self) -> Option<String> {
        if self.is_virtual() {
            return (self.tp.parser_state == ParserState::FunkyComment).then(String::new);
        }
        if self.tp.parser_state == ParserState::Comment
            && self.tp.get_comment_type() == Some(CommentType::PiNodeLookalike)
        {
            return Some(format!(
                "?{}{}?",
                self.get_tag().unwrap_or_default(),
                self.tp.get_modifiable_text()
            ));
        }
        self.tp.get_full_comment_text()
    }

    /// `get_doctype_info()` (inherited).
    pub fn get_doctype_info(&self) -> Option<DoctypeInfo> {
        self.tp.get_doctype_info()
    }

    /// `get_qualified_tag_name()` (inherited, dispatching to this class's `get_tag()`).
    pub fn get_qualified_tag_name(&self) -> Option<String> {
        let tag_name = self.get_tag()?;
        qualified_tag_name(&tag_name, self.get_namespace())
    }

    /// `get_qualified_attribute_name()` (inherited).
    pub fn get_qualified_attribute_name(&self, attribute_name: &str) -> Option<String> {
        if self.tp.parser_state != ParserState::MatchedTag {
            return None;
        }
        Some(qualified_attribute_name(
            attribute_name,
            self.get_namespace(),
        ))
    }

    /// `paused_at_incomplete_token()` (inherited).
    pub fn paused_at_incomplete_token(&self) -> bool {
        self.tp.paused_at_incomplete_token()
    }

    /// `get_updated_html()` (inherited).
    pub fn get_updated_html(&mut self) -> String {
        self.tp.get_updated_html()
    }

    /// `release_bookmark()` (user bookmarks are stored with a `_` prefix).
    pub fn release_bookmark(&mut self, bookmark_name: &str) -> bool {
        self.tp.release_bookmark(&format!("_{bookmark_name}"))
    }

    /// The byte span of bookmark `bookmark_name` in the input: what subclasses read as
    /// `$this->bookmarks[ '_' . $name ]` (e.g. `WP_Block`'s block-bindings processor).
    pub fn get_bookmark_span(&self, bookmark_name: &str) -> Option<crate::types::Span> {
        self.tp.get_bookmark(&format!("_{bookmark_name}"))
    }

    /// `has_bookmark()`.
    pub fn has_bookmark(&self, bookmark_name: &str) -> bool {
        self.tp.has_bookmark(&format!("_{bookmark_name}"))
    }

    /// `set_bookmark()` (refused on virtual nodes).
    pub fn set_bookmark(&mut self, bookmark_name: &str) -> bool {
        if self.is_virtual() {
            doing_it_wrong(
                "WP_HTML_Processor::set_bookmark",
                "Cannot set bookmarks on tokens that do no appear in the original HTML text.",
                "6.8.0",
            );
            return false;
        }
        self.flush_released();
        self.tp.set_bookmark(&format!("_{bookmark_name}"))
    }

    fn current_token_start(&self) -> Option<usize> {
        let ct = self.state.current_token.as_ref()?;
        Some(self.tp.get_bookmark(ct.bookmark_name.as_ref()?)?.start)
    }

    /// `seek()`: moves to a bookmark, re-parsing from the start (or the fragment context)
    /// when seeking backwards.
    pub fn seek(&mut self, bookmark_name: &str) -> bool {
        self.tp.get_updated_html();
        let actual_bookmark_name = format!("_{bookmark_name}");
        let processor_started_at = if self.state.current_token.is_some() {
            self.current_token_start()
        } else {
            Some(0)
        };
        let bookmark_starts_at = self.tp.get_bookmark(&actual_bookmark_name).map(|b| b.start);
        if bookmark_starts_at.is_none() {
            tracing::warn!(target: "rf_html", "WP_HTML_Processor::seek: unknown bookmark {bookmark_name:?}");
        }
        let forward = match (bookmark_starts_at, processor_started_at) {
            (Some(b), Some(p)) => b > p,
            (Some(b), None) => b > 0,
            _ => false,
        };

        if !forward {
            while let Some(item) = self.state.stack_of_open_elements.current_node().cloned() {
                if !self.remove_open_node(&item) {
                    break;
                }
            }
            self.state.active_formatting_elements.stack.clear();
            self.state.frameset_ok = true;
            self.state.stack_of_template_insertion_modes.clear();
            self.state.head_element = None;
            self.state.form_element = None;
            self.state.current_token = None;
            self.set_current_element(None);
            self.element_queue.clear();

            match self.context_node.clone() {
                None => {
                    self.tp.set_parsing_namespace(Namespace::Html);
                    self.state.insertion_mode = InsertionMode::Initial;
                    self.breadcrumbs.clear();
                    self.tp.insert_bookmark_span("initial", Span::new(0, 0));
                    if self.tp.seek_prepare("initial") == Some(false) {
                        self.next_token();
                    }
                    self.tp.release_bookmark("initial");
                }
                Some(context_node) => {
                    self.push_open(HtmlToken::new(
                        Some("root-node".into()),
                        "HTML",
                        false,
                        None,
                    ));
                    self.tp
                        .set_parsing_namespace(context_node.parsing_namespace());
                    if context_node.node_name == "TEMPLATE" {
                        self.state
                            .stack_of_template_insertion_modes
                            .push(InsertionMode::InTemplate);
                    }
                    self.reset_insertion_mode_appropriately();
                    self.breadcrumbs.truncate(2);
                    let name = context_node.bookmark_name.clone().unwrap_or_default();
                    if self.tp.seek_prepare(&name) == Some(false) {
                        self.next_token();
                    }
                }
            }
        }

        loop {
            // PHP compares `$bookmark_starts_at === $current->start`; for an unknown bookmark
            // both sides are `null` once the backward reset cleared the current token, so
            // WordPress rewinds and reports success. Mirror that exactly.
            if !self.is_virtual() && bookmark_starts_at == self.current_token_start() {
                return true;
            }
            if !self.next_token() {
                return false;
            }
        }
    }

    /// `WP_HTML_Processor::is_special( $tag_name )` for a plain tag name.
    pub fn is_special(tag_name: &str) -> bool {
        elements::is_special(tag_name)
    }

    /// `WP_HTML_Processor::is_void( $tag_name )`.
    pub fn is_void(tag_name: &str) -> bool {
        elements::is_void(tag_name)
    }
}

fn is_special_token(t: &TokenRef) -> bool {
    elements::is_special_token(t.namespace().as_str(), &t.node_name)
}

/// `WP_HTML_Processor::escape_text_for_serialization()`:
/// `htmlspecialchars( ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML5 )`, then `\r` → `&#xD;` and
/// NUL → U+FFFD.
pub fn escape_text_for_serialization(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#xD;"),
            '\0' => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    out
}

impl std::fmt::Display for HtmlProcessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.tp.html())
    }
}
