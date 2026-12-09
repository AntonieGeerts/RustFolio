//! `wp_print_media_templates()` and the Underscore audio/video templates vs PHP.
mod support;

use support::*;

#[test]
fn media_templates_match_php() {
    if !available() {
        return;
    }
    let db = "rf_test_media_tpl";
    let dir = temp_dir("tpl");
    let app = build_app(clone_db(db, &dir), |_| {});
    let ctx = ctx(&app, "/", 1);
    let rs = rf_media::templates::wp_print_media_templates(&ctx);
    assert!(rs.len() > 30000 && rs.contains("tmpl-attachment-details-two-column"), "{}", rs.len());
    let php = php(db, "require_once ABSPATH . WPINC . '/media-template.php'; wp_print_media_templates();");
    if rs != php {
        let (a, b): (Vec<&str>, Vec<&str>) = (rs.lines().collect(), php.lines().collect());
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            assert_eq!(x, y, "line {}", i + 1);
        }
        assert_eq!(a.len(), b.len(), "line count");
        assert_eq!(rs, php);
    }
}
