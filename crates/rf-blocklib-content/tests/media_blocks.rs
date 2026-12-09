//! Media blocks vs the reference PHP WordPress: image (+ lightbox), gallery, cover, file,
//! video, media-text, playlist. Attachments are seeded with metadata only (no files).

mod common;
use common::*;

const U: &str = "http://127.0.0.1:8081/wp-content/uploads/2024/01";

const SEED: &str = r#"
$img = function ( $id, $name, $title, $alt, $caption ) {
	$aid = wp_insert_attachment( array(
		'import_id' => $id, 'post_mime_type' => 'image/jpeg', 'post_title' => $title,
		'post_excerpt' => $caption, 'post_content' => 'Description of ' . $title, 'post_status' => 'inherit',
		'post_date' => '2024-01-10 10:00:00', 'post_date_gmt' => '2024-01-10 10:00:00',
		'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/' . $name . '.jpg',
	), '2024/01/' . $name . '.jpg', 1 );
	update_post_meta( $aid, '_wp_attachment_image_alt', $alt );
	wp_update_attachment_metadata( $aid, array(
		'width' => 1200, 'height' => 800, 'file' => '2024/01/' . $name . '.jpg', 'filesize' => 12345,
		'sizes' => array(
			'medium' => array( 'file' => $name . '-300x200.jpg', 'width' => 300, 'height' => 200, 'mime-type' => 'image/jpeg', 'filesize' => 1000 ),
			'large' => array( 'file' => $name . '-1024x683.jpg', 'width' => 1024, 'height' => 683, 'mime-type' => 'image/jpeg', 'filesize' => 5000 ),
			'thumbnail' => array( 'file' => $name . '-150x150.jpg', 'width' => 150, 'height' => 150, 'mime-type' => 'image/jpeg', 'filesize' => 500 ),
			'medium_large' => array( 'file' => $name . '-768x512.jpg', 'width' => 768, 'height' => 512, 'mime-type' => 'image/jpeg', 'filesize' => 3000 ),
		),
		'image_meta' => array(),
	) );
	return $aid;
};
$img( 100, 'photo1', 'Photo one', 'Alt one', 'Caption one' );
$img( 101, 'photo2', 'Photo two', '', '' );
$img( 102, 'photo3', 'Photo "three"', 'Alt <b>three</b>', 'Caption three' );
$doc = wp_insert_attachment( array( 'import_id' => 110, 'post_mime_type' => 'application/pdf', 'post_title' => 'Doc', 'post_status' => 'inherit',
	'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/doc.pdf' ), '2024/01/doc.pdf', 1 );
$vid = wp_insert_attachment( array( 'import_id' => 120, 'post_mime_type' => 'video/mp4', 'post_title' => 'Clip', 'post_status' => 'inherit',
	'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/clip.mp4' ), '2024/01/clip.mp4', 1 );
wp_update_attachment_metadata( $vid, array( 'width' => 640, 'height' => 360, 'length' => 12, 'length_formatted' => '0:12', 'mime_type' => 'video/mp4', 'filesize' => 999 ) );
foreach ( array( 130 => array( 'Song A', 'Artist A', 'Album A', '3:01' ), 131 => array( 'Song "B"', '', '', '0:59' ) ) as $id => $t ) {
	$aid = wp_insert_attachment( array( 'import_id' => $id, 'post_mime_type' => 'audio/mpeg', 'post_title' => $t[0], 'post_status' => 'inherit',
		'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/song' . $id . '.mp3' ), '2024/01/song' . $id . '.mp3', 1 );
	wp_update_attachment_metadata( $aid, array( 'artist' => $t[1], 'album' => $t[2], 'length_formatted' => $t[3], 'length' => 60, 'mime_type' => 'audio/mpeg', 'filesize' => 100 ) );
}
set_post_thumbnail( 1, 100 );
"#;

fn image(id: u64, name: &str, attrs: &str, figure_extra: &str, caption: &str) -> String {
    let sep = if attrs.is_empty() { "" } else { "," };
    format!(
        r#"<!-- wp:image {{"id":{id},"sizeSlug":"large","linkDestination":"none"{sep}{attrs}}} --><figure class="wp-block-image size-large{figure_extra}"><img src="{U}/{name}-1024x683.jpg" alt="" class="wp-image-{id}"/>{caption}</figure><!-- /wp:image -->"#
    )
}

fn cases() -> Vec<String> {
    let mut c = vec![
        image(100, "photo1", "", "", ""),
        image(100, "photo1", r#""lightbox":{"enabled":true}"#, "", r#"<figcaption class="wp-element-caption">Cap</figcaption>"#),
        image(101, "photo2", r#""lightbox":{"enabled":true},"align":"center","width":"300px"}"#.trim_end_matches('}'), " aligncenter is-resized", ""),
        image(102, "photo3", "", "", r#"<figcaption class="wp-element-caption"></figcaption>"#),
        // No id: plain markup.
        r#"<!-- wp:image --><figure class="wp-block-image"><img src="https://example.org/a.png" alt="x"/></figure><!-- /wp:image -->"#.into(),
        // Empty src: removed.
        r#"<!-- wp:image {"id":100} --><figure class="wp-block-image"><img src="" alt=""/></figure><!-- /wp:image -->"#.into(),
        format!(
            r#"<!-- wp:gallery {{"linkTo":"none"}} --><figure class="wp-block-gallery has-nested-images columns-default is-cropped">{}{}</figure><!-- /wp:gallery -->"#,
            image(100, "photo1", "", "", ""),
            image(101, "photo2", "", "", "")
        ),
        format!(
            r#"<!-- wp:gallery {{"columns":2,"linkTo":"media","sizeSlug":"medium","style":{{"spacing":{{"blockGap":{{"top":"10px","left":"var:preset|spacing|30"}}}}}},"lightbox":{{"enabled":true}}}} --><figure class="wp-block-gallery has-nested-images columns-2 is-cropped">{}{}<figcaption class="blocks-gallery-caption wp-element-caption">Gal</figcaption></figure><!-- /wp:gallery -->"#,
            image(100, "photo1", r#""lightbox":{"enabled":true}"#, "", ""),
            image(102, "photo3", r#""lightbox":{"enabled":true}"#, "", "")
        ),
        format!(
            r#"<!-- wp:gallery {{"style":{{"spacing":{{"blockGap":"2em"}}}}}} --><figure class="wp-block-gallery has-nested-images columns-default is-cropped">{}</figure><!-- /wp:gallery -->"#,
            image(101, "photo2", "", "", "")
        ),
        format!(
            r#"<!-- wp:cover {{"url":"{U}/photo1.jpg","id":100,"dimRatio":50,"isDark":false}} --><div class="wp-block-cover is-light"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><img class="wp-block-cover__image-background wp-image-100" alt="" src="{U}/photo1.jpg" data-object-fit="cover"/><div class="wp-block-cover__inner-container"><!-- wp:paragraph {{"align":"center"}} --><p class="has-text-align-center">Hi</p><!-- /wp:paragraph --></div></div><!-- /wp:cover -->"#
        ),
        r#"<!-- wp:cover {"useFeaturedImage":true,"dimRatio":50} --><div class="wp-block-cover"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><div class="wp-block-cover__inner-container"><!-- wp:paragraph --><p>Featured</p><!-- /wp:paragraph --></div></div><!-- /wp:cover -->"#.into(),
        r#"<!-- wp:cover {"useFeaturedImage":true,"hasParallax":true,"focalPoint":{"x":0.25,"y":0.75},"alt":"Parallax alt"} --><div class="wp-block-cover has-parallax"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><div class="wp-block-cover__inner-container"><!-- wp:paragraph --><p>P</p><!-- /wp:paragraph --></div></div><!-- /wp:cover -->"#.into(),
        r#"<!-- wp:cover {"useFeaturedImage":true,"isRepeated":true,"sizeSlug":"medium"} --><div class="wp-block-cover is-repeated"><span aria-hidden="true" class="wp-block-cover__background has-background-dim"></span><div class="wp-block-cover__inner-container"></div></div><!-- /wp:cover -->"#.into(),
        format!(
            r#"<!-- wp:file {{"id":110,"href":"{U}/doc.pdf","displayPreview":true}} --><div class="wp-block-file"><object class="wp-block-file__embed" data="{U}/doc.pdf" type="application/pdf" style="width:100%;height:600px" aria-label="Embed of Doc."></object><a id="wp-block-file--media-abc" href="{U}/doc.pdf">Doc</a><a href="{U}/doc.pdf" class="wp-block-file__button wp-element-button" download aria-describedby="wp-block-file--media-abc">Download</a></div><!-- /wp:file -->"#
        ),
        format!(r#"<!-- wp:file {{"id":110,"href":"{U}/doc.pdf"}} --><div class="wp-block-file"><a id="wp-block-file--media-abc" href="{U}/doc.pdf">Doc</a></div><!-- /wp:file -->"#),
        format!(r#"<!-- wp:video {{"id":120}} --><figure class="wp-block-video"><video controls src="{U}/clip.mp4"></video></figure><!-- /wp:video -->"#),
        format!(r#"<!-- wp:video --><figure class="wp-block-video"><video controls src="{U}/clip.mp4"></video></figure><!-- /wp:video -->"#),
        format!(
            r#"<!-- wp:media-text {{"mediaId":100,"mediaLink":"{U}/photo1.jpg","mediaType":"image","imageFill":true,"focalPoint":{{"x":0.3,"y":0.6}}}} --><div class="wp-block-media-text is-stacked-on-mobile is-image-fill-element"><figure class="wp-block-media-text__media" style="background-image:url({U}/photo1.jpg);background-position:30% 60%"><img src="{U}/photo1.jpg" alt="" class="wp-image-100 size-full"/></figure><div class="wp-block-media-text__content"><!-- wp:paragraph --><p>Text</p><!-- /wp:paragraph --></div></div><!-- /wp:media-text -->"#
        ),
        r#"<!-- wp:media-text {"useFeaturedImage":true,"mediaType":"image"} --><div class="wp-block-media-text is-stacked-on-mobile"><figure class="wp-block-media-text__media"></figure><div class="wp-block-media-text__content"><!-- wp:paragraph --><p>F</p><!-- /wp:paragraph --></div></div><!-- /wp:media-text -->"#.into(),
        r#"<!-- wp:media-text {"useFeaturedImage":true,"mediaType":"image","imageFill":true,"mediaPosition":"right","mediaSizeSlug":"medium"} --><div class="wp-block-media-text has-media-on-the-right is-stacked-on-mobile is-image-fill-element"><div class="wp-block-media-text__content"><!-- wp:paragraph --><p>F</p><!-- /wp:paragraph --></div><figure class="wp-block-media-text__media"></figure></div><!-- /wp:media-text -->"#.into(),
        format!(
            r#"<!-- wp:playlist {{"showImages":true}} --><figure class="wp-block-playlist"><ol class="wp-block-playlist__tracklist"><!-- wp:playlist-track {{"id":130,"src":"{U}/song130.mp3","title":"Song A","artist":"Artist A","album":"Album A","length":"3:01"}} /--><!-- wp:playlist-track {{"id":131,"src":"{U}/song131.mp3","title":"Song \"B\"","length":"0:59"}} /--></ol></figure><!-- /wp:playlist -->"#
        ),
    ];
    c.push(r#"<!-- wp:playlist /-->"#.into());
    c
}

#[test]
fn media_blocks_match_php() {
    let db = "rf_test_blc_media";
    let Some(app) = app(db, SEED) else { return };
    let cases = cases();
    check("media", &app, db, "/?p=1", 0, &cases);
}

/// Dynamic galleries (`dynamicContent`, the post's attached images) and more image /
/// gallery variants.
fn dynamic_cases() -> Vec<String> {
    let dynamic = |attrs: &str, caption: &str| {
        format!(
            r#"<!-- wp:gallery {{"dynamicContent":{{"source":"core/attached-media"{attrs}}}}} -->{caption}<!-- /wp:gallery -->"#
        )
    };
    let mut c = vec![
        dynamic("", ""),
        dynamic(
            r#","args":{"orderBy":"title","order":"asc"}"#,
            r#"<figcaption class="blocks-gallery-caption wp-element-caption">Dyn</figcaption>"#,
        ),
        dynamic(r#","args":{"orderBy":"menu_order","order":"weird"}"#, ""),
        r#"<!-- wp:gallery {"dynamicContent":{"source":"core/unknown"}} --><!-- /wp:gallery -->"#
            .into(),
        r#"<!-- wp:gallery {"dynamicContent":"core/attached-media"} --><!-- /wp:gallery -->"#
            .into(),
    ];
    for extra in [
        r#","linkTo":"media","linkTarget":"_blank""#,
        r#","linkTo":"attachment","sizeSlug":"medium","columns":3,"imageCrop":false"#,
        r#","linkTo":"lightbox","aspectRatio":"4/3""#,
        r#","linkTo":"file","aspectRatio":"auto","navigationButtonType":"text","align":"wide""#,
    ] {
        c.push(format!(r#"<!-- wp:gallery {{"dynamicContent":{{"source":"core/attached-media"}}{extra}}} --><!-- /wp:gallery -->"#));
    }
    c.push(format!(
        r#"<!-- wp:gallery {{"randomOrder":false,"style":{{"spacing":{{"blockGap":"0"}}}}}} --><figure class="wp-block-gallery has-nested-images columns-default is-cropped">{}</figure><!-- /wp:gallery -->"#,
        image(100, "photo1", "", "", "")
    ));
    c.push(format!(
        r#"<!-- wp:gallery {{"style":{{"spacing":{{"blockGap":"1em;}}x{{"}}}}}} --><figure class="wp-block-gallery has-nested-images columns-default is-cropped">{}</figure><!-- /wp:gallery -->"#,
        image(101, "photo2", "", "", "")
    ));
    c.push(image(
        100,
        "photo1",
        r#""lightbox":{"enabled":false}"#,
        "",
        "",
    ));
    c.push(format!(
        r#"<!-- wp:image {{"id":100,"linkDestination":"media","lightbox":{{"enabled":true}}}} --><figure class="wp-block-image"><a href="{U}/photo1.jpg"><img src="{U}/photo1.jpg" alt="Alt" class="wp-image-100"/></a></figure><!-- /wp:image -->"#
    ));
    c.push(format!(
        r#"<!-- wp:image {{"id":102,"lightbox":{{"enabled":true}},"scale":"cover"}} --><figure class="wp-block-image"><img src="{U}/photo3.jpg" alt="A &quot;quoted&quot; alt" class="wp-image-102" style="object-fit:cover"/><figcaption class="wp-element-caption"><!-- note --></figcaption></figure><!-- /wp:image -->"#
    ));
    c
}

#[test]
fn media_dynamic_gallery_pretty_permalinks() {
    let db = "rf_test_blc_mdyn";
    let seed = format!(
        "{SEED}\nupdate_option( 'permalink_structure', '/%year%/%monthnum%/%postname%/' ); flush_rewrite_rules();"
    );
    let Some(app) = app(db, &seed) else { return };
    let dynamic = dynamic_cases();
    check("dynamic gallery, pretty", &app, db, "/?p=1", 0, &dynamic);
    check(
        "dynamic gallery, page without attachments",
        &app,
        db,
        "/?page_id=2",
        0,
        &dynamic,
    );
    let mut all = cases();
    all.extend(dynamic_cases());
    check("all media, logged in", &app, db, "/?p=1", 1, &all);
}

#[test]
fn media_other_themes() {
    for theme in ["twentytwentyfour", "twentytwentythree"] {
        let db = format!("rf_test_blc_m{}", &theme[10..]);
        let Some(app) = app(&db, &format!("{SEED}\nswitch_theme( '{theme}' );")) else {
            return;
        };
        let mut all = cases();
        all.extend(dynamic_cases());
        check(&format!("media {theme}"), &app, &db, "/?p=1", 0, &all);
    }
}
