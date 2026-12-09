//! `prep_atom_text_construct()` (libxml2 well-formedness check through `xml_parse()`) and
//! the text SimpleXML's `addChild( $name, $value )` + `asXML()` writes (the sitemap
//! renderer) against PHP on 4,000 generated inputs: markup, comments, CDATA, processing
//! instructions, attributes, character / entity references (valid, out of range,
//! undeclared, unterminated), control characters and non-ASCII text.
//!
//! Fixture: `tests/fixtures/xml_oracle.json`, rows `[input, atom type, atom data,
//! "<c>…</c>" | "<c/>"]` captured with wp-php (`prep_atom_text_construct()` and
//! `new SimpleXMLElement( '<?xml version="1.0" encoding="UTF-8" ?><r/>' )->addChild( 'c',
//! $input )`).

use rf_feeds::feed::prep_atom_text_construct;
use rf_feeds::sitemaps::renderer::xml_text_content;

#[test]
fn xml_oracle() {
    let rows: Vec<(String, String, String, String)> =
        serde_json::from_str(include_str!("fixtures/xml_oracle.json")).expect("fixture");
    let mut failures = Vec::new();
    for (input, ty, data, sx) in &rows {
        let got = prep_atom_text_construct(input);
        if (&got.0, &got.1) != (ty, data) {
            failures.push(format!(
                "atom {input:?}: php ({ty}, {data:?}) rust ({}, {:?})",
                got.0, got.1
            ));
        }
        let text = xml_text_content(input);
        let rendered = if text.is_empty() {
            "<c/>".to_string()
        } else {
            format!("<c>{text}</c>")
        };
        if &rendered != sx {
            failures.push(format!("simplexml {input:?}: php {sx:?} rust {rendered:?}"));
        }
    }
    if let Ok(f) = std::env::var("RF_XML_ORACLE_OUT") {
        let _ = std::fs::write(f, failures.join("\n"));
    }
    assert!(
        failures.is_empty(),
        "{} of {} rows differ:\n{}",
        failures.len(),
        rows.len() * 2,
        failures[..failures.len().min(40)].join("\n")
    );
}
