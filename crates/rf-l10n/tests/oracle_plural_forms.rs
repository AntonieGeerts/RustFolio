//! `Plural_Forms` parity with the reference PHP: ~340 expressions (every WordPress
//! locale's style plus random ones, malformed ones included) for 17 numbers each.

use rf_core::Value;
use rf_l10n::PluralForms;

#[test]
fn plural_forms_match_php() {
    let fx: Value = serde_json::from_str(include_str!("fixtures/plural_forms.json")).unwrap();
    let mut failures = Vec::new();
    for row in fx["cases"].as_array().unwrap() {
        let (expr, n) = (row[0].as_str().unwrap(), row[1].as_i64().unwrap());
        let got = match PluralForms::new(expr) {
            Ok(p) => match p.get(n) {
                Ok(v) => Value::from(v),
                Err(_) => Value::from("EXEC"),
            },
            Err(_) => Value::from("PARSE"),
        };
        if got != row[2] {
            failures.push(format!("Plural_Forms({expr:?})->get({n}) = {got}, want {}", row[2]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
