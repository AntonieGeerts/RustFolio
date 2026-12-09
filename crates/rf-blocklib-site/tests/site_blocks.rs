//! Differential tests: site-title / site-tagline / site-logo vs PHP on the same DB copy.

mod common;
use common::*;

fn cases(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn site_title_and_tagline() {
    let db = "rf_test_blsite_title";
    let Some(app) = app(db, &["UPDATE wp_options SET option_value='A tag & <line>' WHERE option_name='blogdescription'"]) else { return };
    let cases = cases(&[
        "<!-- wp:site-title /-->",
        "<!-- wp:site-title {\"level\":0} /-->",
        "<!-- wp:site-title {\"level\":3,\"isLink\":false} /-->",
        "<!-- wp:site-title {\"linkTarget\":\"_blank\",\"textAlign\":\"center\"} /-->",
        "<!-- wp:site-title {\"style\":{\"elements\":{\"link\":{\"color\":{\"text\":\"#f00\"}}}},\"textColor\":\"contrast\"} /-->",
        "<!-- wp:site-title {\"style\":{\"typography\":{\"fontSize\":\"2rem\",\"textTransform\":\"uppercase\"}},\"fontSize\":\"large\",\"align\":\"wide\",\"className\":\"foo bar\"} /-->",
        "<!-- wp:site-tagline /-->",
        "<!-- wp:site-tagline {\"level\":2,\"textAlign\":\"right\"} /-->",
        "<!-- wp:site-tagline {\"level\":0,\"backgroundColor\":\"base\"} /-->",
        "<!-- wp:site-logo /-->",
        "<!-- wp:site-logo {\"width\":120,\"isLink\":false} /-->",
    ]);
    let ctx = front_ctx(&app, "/", 0);
    let rust = rust_render_all(&ctx, &cases);
    let php = php_render_all(db, 0, "", &cases);
    compare_batch("site", &rust, &php, &cases);
}
