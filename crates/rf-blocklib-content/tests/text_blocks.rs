//! Text, design and interactive blocks vs the reference PHP WordPress: paragraph, heading,
//! list, details, button, shortcode, footnotes, icon, accordion, tabs.

mod common;
use common::*;

const SEED: &str = r#"
update_post_meta( 1, 'footnotes', wp_slash( '[{"content":"Note <em>one</em> & more","id":"fn-1"},{"content":"Second <script>x</script>note","id":"fn-\"2"}]' ) );
wp_insert_post( array( 'import_id' => 50, 'post_title' => 'Locked', 'post_status' => 'publish', 'post_password' => 'secret', 'post_content' => 'x' ) );
update_post_meta( 50, 'footnotes', '[{"content":"Hidden","id":"fn-h"}]' );
"#;

fn cases() -> Vec<String> {
    [
        r#"<!-- wp:paragraph --><p>Hello</p><!-- /wp:paragraph -->"#,
        r#"<!-- wp:paragraph {"className":"x","style":{"typography":{"fontSize":"20px"}}} --><p class="x" style="font-size:20px">Hi</p><!-- /wp:paragraph -->"#,
        r#"<!-- wp:paragraph --><!-- /wp:paragraph -->"#,
        r#"<!-- wp:heading --><h2 class="wp-block-heading">Title</h2><!-- /wp:heading -->"#,
        r#"<!-- wp:heading {"level":4} --><h4>Four</h4><!-- /wp:heading -->"#,
        r#"<!-- wp:list --><ul class="wp-block-list"><!-- wp:list-item --><li>A</li><!-- /wp:list-item --></ul><!-- /wp:list -->"#,
        r#"<!-- wp:list {"ordered":true} --><ol><li>B</li></ol><!-- /wp:list -->"#,
        r#"<!-- wp:details --><details class="wp-block-details"><summary>S</summary><!-- wp:image --><figure class="wp-block-image"><img src="https://example.org/a.png" alt=""/></figure><!-- /wp:image --></details><!-- /wp:details -->"#,
        r#"<!-- wp:details {"showContent":true} --><details class="wp-block-details" open><summary>S</summary><!-- wp:paragraph --><p><img src="https://example.org/b.png" alt=""/></p><!-- /wp:paragraph --></details><!-- /wp:details -->"#,
        r#"<!-- wp:buttons --><div class="wp-block-buttons"><!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">Go</a></div><!-- /wp:button --></div><!-- /wp:buttons -->"#,
        r#"<!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button"></a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button"><!-- c --></a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"50%"}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">Half</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"33.5%"}}} --><div class="wp-block-button" style="margin:0"><a class="wp-block-button__link wp-element-button">Third</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"240px"}}} --><div class="wp-block-button"><button type="button" class="wp-block-button__link wp-element-button">Px</button></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"var:preset|dimension|large-ish"}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">Preset</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"var:preset|dimension|50"}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">P50</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"var:preset|dimension|100"}}} --><div class="wp-block-button" style="color:red"><a class="wp-block-button__link wp-element-button">P100</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button {"style":{"dimensions":{"width":"100%"}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">Full</a></div><!-- /wp:button -->"#,
        r#"<!-- wp:button --><div class="wp-block-button"><button type="button" class="wp-block-button__link wp-element-button"> </button></div><!-- /wp:button -->"#,
        r#"<!-- wp:button --><div class="wp-block-button">text only</div><!-- /wp:button -->"#,
        r#"<!-- wp:heading {"level":3} --><div><h3 class="x">In div</h3></div><!-- /wp:heading -->"#,
        r#"<!-- wp:list --><div><ol><li>x</li></ol></div><!-- /wp:list -->"#,
        "<!-- wp:shortcode -->\nLine one\nLine two\n\nPara [unknown_sc]\n<!-- /wp:shortcode -->",
        r#"<!-- wp:footnotes /-->"#,
        r#"<!-- wp:icon {"icon":"core/arrow-down"} /-->"#,
        r##"<!-- wp:icon {"icon":"core/arrow-down-left","ariaLabel":"Go <b>down</b>","flipHorizontal":true,"rotation":90,"textColor":"accent-1","style":{"color":{"background":"#ff0000"},"border":{"radius":"4px","width":"1px","color":"#000"},"spacing":{"padding":"4px"},"dimensions":{"width":"48px"}}} /-->"##,
        r#"<!-- wp:icon {"icon":"core/does-not-exist"} /-->"#,
        r#"<!-- wp:icon /-->"#,
        r#"<!-- wp:accordion --><div role="group" class="wp-block-accordion"><!-- wp:accordion-item --><div class="wp-block-accordion-item"><!-- wp:accordion-heading --><h3 class="wp-block-accordion-heading"><button class="wp-block-accordion-heading__toggle"><span class="wp-block-accordion-heading__toggle-title">Q1</span><span class="wp-block-accordion-heading__toggle-icon" aria-hidden="true">+</span></button></h3><!-- /wp:accordion-heading --><!-- wp:accordion-panel --><div role="region" class="wp-block-accordion-panel"><!-- wp:paragraph --><p>A1 <img src="https://example.org/c.png" alt=""/></p><!-- /wp:paragraph --></div><!-- /wp:accordion-panel --></div><!-- /wp:accordion-item --><!-- wp:accordion-item {"openByDefault":true} --><div class="wp-block-accordion-item is-open"><!-- wp:accordion-heading --><h3 class="wp-block-accordion-heading"><button class="wp-block-accordion-heading__toggle"><span class="wp-block-accordion-heading__toggle-title">Q2</span></button></h3><!-- /wp:accordion-heading --><!-- wp:accordion-panel --><div role="region" class="wp-block-accordion-panel"><!-- wp:paragraph --><p>A2 <img src="https://example.org/d.png" alt=""/></p><!-- /wp:paragraph --></div><!-- /wp:accordion-panel --></div><!-- /wp:accordion-item --></div><!-- /wp:accordion -->"#,
        r#"<!-- wp:accordion {"autoclose":true} --><div role="group" class="wp-block-accordion"></div><!-- /wp:accordion -->"#,
        r#"<!-- wp:tabs --><div class="wp-block-tabs"><!-- wp:tab-list --><div role="tablist" class="wp-block-tab-list"><button role="tab" class="wp-block-tab">One</button><button role="tab" class="wp-block-tab">Two</button><button role="tab" class="wp-block-tab">Extra</button></div><!-- /wp:tab-list --><!-- wp:tab-panels --><div class="wp-block-tab-panels"><!-- wp:tab-panel --><div role="tabpanel" class="wp-block-tab-panel"><!-- wp:paragraph --><p>1</p><!-- /wp:paragraph --></div><!-- /wp:tab-panel --><!-- wp:tab-panel {"anchor":"custom"} --><div role="tabpanel" class="wp-block-tab-panel" id="custom"><!-- wp:paragraph --><p>2</p><!-- /wp:paragraph --></div><!-- /wp:tab-panel --></div><!-- /wp:tab-panels --></div><!-- /wp:tabs -->"#,
        r#"<!-- wp:tabs {"anchor":"mytabs","activeTabIndex":1} --><div class="wp-block-tabs" id="mytabs"><!-- wp:tab-list {"ariaLabel":"My <i>tabs</i>"} --><div role="tablist" class="wp-block-tab-list"><button role="tab" class="wp-block-tab">A</button></div><!-- /wp:tab-list --><!-- wp:tab-panels --><div class="wp-block-tab-panels"><!-- wp:tab-panel --><div role="tabpanel" class="wp-block-tab-panel"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:tab-panel --></div><!-- /wp:tab-panels --></div><!-- /wp:tabs -->"#,
        r#"<!-- wp:tab-panel --><div role="tabpanel" class="wp-block-tab-panel"><p>orphan</p></div><!-- /wp:tab-panel -->"#,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[test]
fn text_blocks_match_php() {
    let db = "rf_test_blc_text";
    let Some(app) = app(db, SEED) else { return };
    let cases = cases();
    let (rust, php) = check("text", &app, db, "/?p=1", 0, &cases);
    assert_eq!(
        rust.tabs_state, php.tabs_state,
        "wp_interactivity_state( 'core/tabs' )"
    );
    // Password-protected post: no footnotes.
    let cases = vec![r#"<!-- wp:footnotes /-->"#.to_string()];
    check("footnotes protected", &app, db, "/?p=50", 0, &cases);
}

#[test]
fn icon_registry_has_core_collection() {
    let db = "rf_test_blc_icons";
    let Some(app) = app(db, "") else { return };
    let reg = app
        .get::<rf_blocklib_content::text::IconsRegistry>()
        .expect("icons registry");
    let php_count = php_eval(
        db,
        "$m = include ABSPATH . WPINC . '/assets/icon-library-manifest.php'; echo count( $m );",
    );
    assert_eq!(reg.icons.len().to_string(), php_count.trim());
    let ctx = front_ctx(&app, "/", 0);
    let names: Vec<String> = reg.icons.keys().cloned().collect();
    let mut php_code = String::from("$out = array();");
    for n in &names {
        php_code.push_str(&format!(
            "$out[] = wp_get_icon( '{n}', array( 'size' => 32, 'class' => 'a b', 'label' => '' ) );"
        ));
    }
    php_code.push_str("echo implode( \"\\n@@\\n\", $out );");
    let php_out = php_eval(db, &php_code);
    let rust_out: Vec<String> = names
        .iter()
        .map(|n| rf_blocklib_content::text::wp_get_icon(&ctx, n, Some(32), "a b", ""))
        .collect();
    let php_list: Vec<&str> = php_out.split("\n@@\n").collect();
    assert_eq!(rust_out.len(), php_list.len());
    for ((n, r), p) in names.iter().zip(&rust_out).zip(php_list) {
        assert_eq!(r, p, "wp_get_icon({n})");
    }
}

#[test]
fn text_blocks_other_theme() {
    let db = "rf_test_blc_text24";
    let Some(app) = app(db, &format!("{SEED}\nswitch_theme( 'twentytwentyfour' );")) else {
        return;
    };
    let cases = cases();
    let (rust, php) = check("text twentytwentyfour", &app, db, "/?p=1", 1, &cases);
    assert_eq!(
        rust.tabs_state, php.tabs_state,
        "wp_interactivity_state( 'core/tabs' )"
    );
}
