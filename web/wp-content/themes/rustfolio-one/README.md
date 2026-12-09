# RustFolio One

RustFolio One is the default block theme of RustFolio. Its visual identity is a
warm cream canvas with rust and ember accents, charcoal text, Manrope headings,
Instrument Sans body text and Fira Code details. It needs no PHP to work. All
styling comes from `theme.json`, the JSON partials in `styles/`, the templates
and the patterns. Every pattern uses only the PHP subset that
`rf-theme/src/php_template.rs` interprets.

The theme is designed for both runtimes:

- **PHP WordPress 6.7 or newer**, verified on 7.1.5. `functions.php` registers
  one pattern category.
- **RustFolio**, which does not execute PHP. Nothing depends on
  `functions.php`. The only thing to port is the single item in the next
  section.

## What RustFolio must port natively (rf-theme `functions.rs`)

`functions.php` does exactly one thing. RustFolio must port that one item and
nothing else.

1. **Pattern category `rustfolio-one_page`.** The PHP source is
   `rustfolio_one_pattern_categories()` on `init`:

   ```php
   register_block_pattern_category( 'rustfolio-one_page', array(
       'label'       => __( 'Pages', 'rustfolio-one' ),
       'description' => __( 'Full page layouts for landing pages, portfolios and more.', 'rustfolio-one' ),
   ) );
   ```

   Port it as a `ThemeFunctions` impl, following the `TwentyTwentyFour` model in
   `crates/rf-theme/src/functions.rs`:

   ```rust
   pub struct RustFolioOne;

   fn rustfolio_one_categories(ctx: &Ctx) -> Vec<(&'static str, Map<String, Value>)> {
       vec![("rustfolio-one_page", props(json!({
           "label": rf_l10n::__(ctx, "Pages", "rustfolio-one"),
           "description": rf_l10n::__(ctx, "Full page layouts for landing pages, portfolios and more.", "rustfolio-one"),
       })))]
   }

   /// `rustfolio_one_pattern_categories()` (on `init`).
   pub fn rustfolio_one_pattern_categories(ctx: &Ctx) {
       for (name, p) in rustfolio_one_categories(ctx) {
           crate::patterns::register_block_pattern_category(ctx, name, p);
       }
   }

   impl ThemeFunctions for RustFolioOne {
       fn stylesheet(&self) -> &str { "rustfolio-one" }
       fn boot(&self, b: &mut AppBuilder) {
           let cats = b.with_ctx(rustfolio_one_categories);
           for (name, p) in cats { rf_blocks::register_block_pattern_category(b, name, p); }
       }
       fn load(&self, ctx: &Ctx) {
           add_action(ctx, "init", "rustfolio_one_pattern_categories", 10,
               |ctx, _| rustfolio_one_pattern_categories(ctx));
       }
   }
   ```

   Then add `register_theme_functions(b, Arc::new(RustFolioOne));` to
   `register_bundled_theme_functions()`.

   **Status:** ported (`RustFolioOne` in `crates/rf-theme/src/functions.rs`).

   If the category is not ported, the four `page-*` patterns still register,
   because WordPress keeps patterns whose categories are unknown. They show up
   under "Uncategorized" and are missing from the "Pages" category in the
   inserter and in the "Choose a pattern" modal for new pages.

These are **not** needed, unlike TT5 and TT4:

- No `wp_enqueue_style`. `style.css` holds only the theme header, and all CSS
  lives in `theme.json` under `styles.css` and per-block `css`.
- No `add_editor_style`, no post-format support, no block bindings source.
- No `register_block_style` calls. All block and section styles come from JSON
  partials:
  - `styles/blocks/*.json`: kicker, display, lead, checklist, pill, window.
  - `styles/sections/*.json`: section-sand, section-peach, section-ink,
    section-rust, section-card.

  WordPress registers these from their `blockTypes` in
  `wp_register_block_style_variations_from_theme_json_partials()`, which
  rf-themejson already ports. The `core/quote` "plain" style is the one declared
  in core's own `block.json`. The theme only styles it.

### Engine features the theme relies on (already ported, listed for regression testing)

| Feature | Used for |
| --- | --- |
| theme.json v3 `fontFace` with `file:./assets/fonts/...` | The four bundled OFL fonts. There are no external requests. |
| Top-level `styles.css` plus per-block and per-variation `css`, using `&` nesting as in `process_blocks_custom_css` | Global CSS (focus rings, skip link, reduced motion, details marker), checklist, window |
| Block style variations from `styles/blocks` and `styles/sections` partials, applied as `is-style-*` with per-instance `is-style-x--N` classes (WP 7.1) | Section styles, kicker, checklist and others |
| `styles.blocks.core/button.variations.outline` | Outline buttons, which use `currentColor` so they work on any section |
| Style variations `styles/0N-*.json` with `settings.custom.font.heading` | Forge, Patina, Ledger, Crate. They deliberately set no `css`, because user-origin css replaces the theme css. |
| Fluid typography, spacing presets, shadow, gradient and duotone presets | Everywhere |
| `customTemplates` and `templateParts` areas | page-no-title, page-wide, single-with-sidebar; header, footer, sidebar parts |
| Pattern headers: `Block Types`, `Post Types`, `Template Types`, `Inserter: no`, `Viewport width` | `core/template-part/header` and `footer`, `core/query`, `core/post-content`, `core/comments` |
| `php_template.rs` subset: `esc_html_e`, `esc_attr_e`, `esc_html_x`, `__`, `wp_kses_post`, `esc_url`, `get_template_directory_uri` | All 40 pattern files. They were checked byte for byte against PHP `include` output. |

### Optional (owners of the crates decide)

- Add `("rustfolio-one", "RustFolio One")` to the default-theme list in
  `crates/rf-theme/src/theme.rs` (`WP_Theme::$default_themes`), and add
  `"rustfolio-one"` to `CORE_DEFAULT_THEMES` in
  `crates/rf-schema/src/populate.rs`. This makes it count as a bundled default
  theme.
- Change the hard-coded fallback `unwrap_or("twentytwentyfive")` to
  `"rustfolio-one"` in `crates/rf-schema/src/populate.rs`
  (`default_theme()`) and `crates/rf-theme/src/themes.rs`
  (`WP_Theme::get_core_default_theme`).

## Making it the default theme

- **New installs:** in `web/wp-config.php`, before running the installer, add:

  ```php
  define( 'WP_DEFAULT_THEME', 'rustfolio-one' );
  ```

  RustFolio's `rf_schema::populate::default_theme()` reads `WP_DEFAULT_THEME`
  from wp-config.php and uses it when `wp-content/themes/rustfolio-one/style.css`
  exists. That sets the `template` and `stylesheet` options to
  `rustfolio-one`. PHP WordPress behaves the same way.
- **Existing installs:** go to Appearance > Themes > RustFolio One > Activate.
  Alternatively, set the options directly:

  ```sql
  UPDATE wp_options SET option_value = 'rustfolio-one' WHERE option_name IN ('template', 'stylesheet');
  UPDATE wp_options SET option_value = 'RustFolio One' WHERE option_name = 'current_theme';
  ```

- **Fallback default compiled into the binary:** see "Optional" above.

## Structure

```
style.css               theme header only (no CSS)
functions.php           optional for PHP WordPress: pattern category only
theme.json              settings + styles (palette, fonts, sizes, spacing, shadows, global CSS)
screenshot.png          1200x900, a real render of the landing page
templates/              index, home, single, single-with-sidebar, page, page-no-title,
                        page-wide, archive, search, 404
parts/                  header, header-centered, footer, footer-minimal, sidebar
patterns/               40 files: 30 in the inserter, 10 hidden template helpers
styles/                 01-forge (dark), 02-patina, 03-ledger, 04-crate
styles/blocks/          kicker, display, lead, checklist, pill, window
styles/sections/        section-sand, section-peach, section-ink, section-rust, section-card
assets/fonts/           Manrope, Instrument Sans, Fira Code, Literata (woff2 + OFL.txt each)
assets/images/          original webp illustrations
```

## Regenerating

`theme.json` and the patterns were written by small generator scripts during
development. The files in this folder are the source of truth, so edit them
directly.

## Site logo fallback (RustFolio branding)

With `RUSTFOLIO_BRANDING` on (the default), RustFolio shows the RustFolio mark in the
header's Site Logo block while the site has no custom logo (`render_block_core/site-logo`
in `crates/rustfolio/src/branding.rs`). Setting a logo in the Site Editor replaces it; PHP
WordPress and parity mode show no logo, as the block normally does.
