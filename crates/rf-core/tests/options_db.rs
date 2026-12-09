use rf_core::options::*;
use rf_core::{Ctx, json, testing};

#[test]
fn options_roundtrip_against_reference_install() {
    let app = testing::test_app("rf_test_core_options");
    let ctx = Ctx::cli(app);
    assert_eq!(get_option_str(&ctx, "blogname"), "RustFolio Reference");
    assert_eq!(get_option_str(&ctx, "template"), "twentytwentyfive");
    let roles = get_option(&ctx, "wp_user_roles");
    assert_eq!(roles["administrator"]["capabilities"]["manage_options"], json!(true));
    assert!(update_option(&ctx, "rf_test", json!({"a":[1,2]}), None).unwrap());
    assert_eq!(get_option(&ctx, "rf_test"), json!({"a":[1,2]}));
    let ctx2 = Ctx::cli(ctx.app.clone());
    assert_eq!(get_option(&ctx2, "rf_test"), json!({"a":[1,2]}));
    assert!(delete_option(&ctx2, "rf_test").unwrap());
    assert_eq!(get_option(&ctx2, "rf_test"), json!(false));
    set_transient(&ctx2, "rf_t", json!("v"), 60).unwrap();
    assert_eq!(get_transient(&ctx2, "rf_t"), json!("v"));
    assert!(rf_core::links::home_url(&ctx2, "/x").ends_with("127.0.0.1:8081/x"));
}
