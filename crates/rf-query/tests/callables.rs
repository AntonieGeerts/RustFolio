//! Named callables / walkers (the stand-ins for PHP callbacks and walker objects passed as
//! argument values), compared with the reference WordPress using equivalent closures.

mod common;
use common::*;
use rf_core::{Ctx, Map, Value, json};
use rf_models::{Post, Term};
use rf_query::category_template as ct;
use rf_query::post_template as pt;
use rf_query::walker::{Walker, register_page_walker, register_term_walker};
use std::sync::Arc;

/// Lists elements as `[title]` / `(name)`, nesting with `{` `}`.
struct Brackets;

impl Walker for Brackets {
    type Elem = Post;
    fn id(&self, e: &Post) -> u64 {
        e.id
    }
    fn parent(&self, e: &Post) -> u64 {
        e.post_parent
    }
    fn start_lvl(
        &mut self,
        _: &Ctx,
        out: &mut String,
        _: i64,
        _: &Map<String, Value>,
        _: &[Value],
    ) {
        out.push('{');
    }
    fn end_lvl(&mut self, _: &Ctx, out: &mut String, _: i64, _: &Map<String, Value>, _: &[Value]) {
        out.push('}');
    }
    fn start_el(
        &mut self,
        _: &Ctx,
        out: &mut String,
        e: &Post,
        d: i64,
        _: &Map<String, Value>,
        _: &[Value],
    ) {
        out.push_str(&format!("[{}:{d}]", e.post_title));
    }
}

struct TermBrackets;

impl Walker for TermBrackets {
    type Elem = Term;
    fn id(&self, e: &Term) -> u64 {
        e.term_id
    }
    fn parent(&self, e: &Term) -> u64 {
        e.parent
    }
    fn start_el(
        &mut self,
        _: &Ctx,
        out: &mut String,
        e: &Term,
        d: i64,
        _: &Map<String, Value>,
        _: &[Value],
    ) {
        out.push_str(&format!("({}:{d})", e.name));
    }
}

const PHP_WALKERS: &str = r#"
class RF_Brackets extends Walker { public $db_fields = ['parent' => 'post_parent', 'id' => 'ID'];
  public function start_lvl(&$o, $d = 0, $a = []) { $o .= '{'; }
  public function end_lvl(&$o, $d = 0, $a = []) { $o .= '}'; }
  public function start_el(&$o, $e, $d = 0, $a = [], $id = 0) { $o .= '[' . $e->post_title . ':' . $d . ']'; } }
class RF_TermBrackets extends Walker { public $db_fields = ['parent' => 'parent', 'id' => 'term_id'];
  public function start_el(&$o, $e, $d = 0, $a = [], $id = 0) { $o .= '(' . $e->name . ':' . $d . ')'; } }
"#;

#[test]
fn named_callables_and_walkers_match_php() {
    let db = "rf_test_query_callables";
    if !db_available() || !php_available() {
        eprintln!("skipping: dev MySQL or PHP unavailable");
        return;
    }
    let mut b = rf_core::testing::test_builder(db);
    let _ids = php_json(db, 1, FIXTURE);
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_query::register(&mut b);
    register_page_walker(&mut b, "brackets", Arc::new(|| Box::new(Brackets)));
    register_term_walker(&mut b, "term_brackets", Arc::new(|| Box::new(TermBrackets)));
    rf_query::callables::register_callable(
        &mut b,
        "things",
        Arc::new(|_, a| json!(format!("{} things", rf_core::php::to_php_string(&a[0])))),
    );
    rf_query::callables::register_callable(
        &mut b,
        "x10",
        Arc::new(|_, a| json!(rf_core::php::value_intval(&a[0]) * 10)),
    );
    let app = b.build();
    let php_out = php_json(
        db,
        0,
        &format!(
            "{PHP_WALKERS} echo json_encode([
            wp_list_pages(['echo' => 0, 'walker' => new RF_Brackets(), 'title_li' => '']),
            wp_dropdown_pages(['echo' => 0, 'walker' => new RF_Brackets()]),
            wp_list_categories(['echo' => 0, 'walker' => new RF_TermBrackets(), 'hide_empty' => 0, 'title_li' => '']),
            wp_dropdown_categories(['echo' => 0, 'walker' => new RF_TermBrackets(), 'hide_empty' => 0, 'hierarchical' => 1]),
            wp_tag_cloud(['echo' => false, 'topic_count_text_callback' => fn($c) => \"$c things\", 'topic_count_scale_callback' => fn($c) => $c * 10]),
            wp_tag_cloud(['echo' => false, 'topic_count_text_callback' => 'default_topic_count_text']),
            wp_tag_cloud(['echo' => false, 'single_text' => '%s one', 'multiple_text' => '%s many']),
        ]);"
        ),
    );
    let ctx = ctx(&app, "/", 0);
    let got = json!([
        pt::wp_list_pages(
            &ctx,
            &json!({"echo": 0, "walker": "brackets", "title_li": ""})
        ),
        pt::wp_dropdown_pages(&ctx, &json!({"echo": 0, "walker": "brackets"})),
        ct::wp_list_categories(
            &ctx,
            &json!({"echo": 0, "walker": "term_brackets", "hide_empty": 0, "title_li": ""})
        ),
        ct::wp_dropdown_categories(
            &ctx,
            &json!({"echo": 0, "walker": "term_brackets", "hide_empty": 0, "hierarchical": 1})
        ),
        ct::wp_tag_cloud(
            &ctx,
            &json!({"echo": false, "topic_count_text_callback": "things", "topic_count_scale_callback": "x10"})
        ),
        ct::wp_tag_cloud(
            &ctx,
            &json!({"echo": false, "topic_count_text_callback": "default_topic_count_text"})
        ),
        ct::wp_tag_cloud(
            &ctx,
            &json!({"echo": false, "single_text": "%s one", "multiple_text": "%s many"})
        ),
    ]);
    for (n, (p, r)) in php_out
        .as_array()
        .unwrap()
        .iter()
        .zip(got.as_array().unwrap())
        .enumerate()
    {
        assert_eq!(p, r, "case {n}");
    }
}
