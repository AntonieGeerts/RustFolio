<?php
/**
 * Deterministic demo-content generator for RustFolio differential testing.
 *
 * Runs inside PHP WordPress (wp-cmp docroot) against a fresh copy of wp_ref:
 *   rf-cmp.sh build   (→ RF_WP_DB=rf_cmp_php php ... require generate.php)
 *
 * Everything is fixed: dates, passwords (hash of "password"), texts, image pixels.
 * Running it twice on a fresh copy of wp_ref yields the same database (except password
 * hashes of nothing — hashes are hard-coded — and the generated files' mtimes).
 */

if ( ! defined( 'ABSPATH' ) ) {
	exit( 1 );
}

require_once ABSPATH . 'wp-admin/includes/image.php';
require_once ABSPATH . 'wp-admin/includes/file.php';
require_once ABSPATH . 'wp-admin/includes/media.php';
require_once ABSPATH . 'wp-admin/includes/post.php';
require_once ABSPATH . 'wp-admin/includes/taxonomy.php';
require_once ABSPATH . 'wp-admin/includes/nav-menu.php';

global $wpdb;

// Act as the admin (unfiltered_html: content is stored verbatim, kses filters off).
wp_set_current_user( 1 );

// Hash of "password" (bcrypt, fixed so the generated DB is reproducible).
const RF_PASS_HASH = '$wp$2y$10$rtseLAu7965dC8lh/PoX3.eswg6JgKW.UqpnEI21IPq0fXd.WzWgm';

function rf_log( $msg ) {
	fwrite( STDERR, "generate: $msg\n" );
}

function rf_url( $path = '/' ) {
	return home_url( $path );
}

// ------------------------------------------------------------------------------------------------
// Settings.
// ------------------------------------------------------------------------------------------------
$options = array(
	'blogname'               => 'RustFolio Difftest',
	'blogdescription'        => 'A deterministic site for differential testing',
	'timezone_string'        => 'Europe/Amsterdam',
	'gmt_offset'             => '',
	'date_format'            => 'F j, Y',
	'time_format'            => 'g:i a',
	'start_of_week'          => '1',
	'posts_per_page'         => '5',
	'posts_per_rss'          => '10',
	'rss_use_excerpt'        => '0',
	'users_can_register'     => '1',
	'default_role'           => 'subscriber',
	'thread_comments'        => '1',
	'thread_comments_depth'  => '5',
	'page_comments'          => '1',
	'comments_per_page'      => '5',
	'default_comments_page'  => 'newest',
	'comment_order'          => 'asc',
	'show_avatars'           => '1',
	'comment_moderation'     => '0',
	'comment_previously_approved' => '1',
	'require_name_email'     => '1',
	'close_comments_for_old_posts' => '0',
	'default_pingback_flag'  => '0',
	'default_ping_status'    => 'closed',
	'admin_email'            => 'admin@example.org',
	'new_admin_email'        => 'admin@example.org',
	'blog_public'            => '1',
	'uploads_use_yearmonth_folders' => '1',
	'wp_page_for_privacy_policy' => '3',
);
foreach ( $options as $k => $v ) {
	update_option( $k, $v );
}

// Fixed dates for the objects that wp_ref created at install time.
$fixed = '2024-01-02 09:00:00';
$wpdb->query( $wpdb->prepare( "UPDATE {$wpdb->posts} SET post_date=%s, post_date_gmt=%s, post_modified=%s, post_modified_gmt=%s WHERE ID IN (1,2,3,4)", $fixed, '2024-01-02 08:00:00', $fixed, '2024-01-02 08:00:00' ) );
$wpdb->query( $wpdb->prepare( "UPDATE {$wpdb->comments} SET comment_date=%s, comment_date_gmt=%s WHERE comment_ID=1", '2024-01-02 10:00:00', '2024-01-02 09:00:00' ) );
$wpdb->query( $wpdb->prepare( "UPDATE {$wpdb->users} SET user_registered=%s, user_email=%s WHERE ID=1", '2024-01-01 00:00:00', 'admin@example.org' ) );
update_user_meta( 1, 'first_name', 'Ada' );
update_user_meta( 1, 'last_name', 'Admin' );
update_user_meta( 1, 'description', 'The administrator of this test site.' );
wp_update_post( array( 'ID' => 3, 'post_status' => 'publish' ) ); // privacy policy page
clean_post_cache( 1 );

// ------------------------------------------------------------------------------------------------
// Users (one per role) — password "password".
// ------------------------------------------------------------------------------------------------
$users = array();
$user_defs = array(
	array( 'editor', 'edith', 'Edith', 'Editor', 'Edits everything. Likes semicolons; dislikes "smart quotes".' ),
	array( 'author', 'arthur', 'Arthur', 'Author', 'Writes long posts about <em>Rust</em> & PHP.' ),
	array( 'contributor', 'connie', 'Connie', 'Contributor', '' ),
	array( 'subscriber', 'sam', 'Sam', 'Subscriber', '' ),
	array( 'administrator', 'root2', 'Rowan', 'Root', 'Second administrator.' ),
	array( 'author', 'zoe', 'Zoë', 'Ångström', 'Unicode name: Zoë Ångström — 日本語テキスト.' ),
);
foreach ( $user_defs as $i => $u ) {
	$id = wp_insert_user(
		array(
			'user_login'      => $u[1],
			'user_pass'       => 'password',
			'user_email'      => $u[1] . '@example.org',
			'user_url'        => 'https://example.org/~' . $u[1],
			'first_name'      => $u[2],
			'last_name'       => $u[3],
			'display_name'    => $u[2] . ' ' . $u[3],
			'nickname'        => $u[1],
			'description'     => $u[4],
			'role'            => $u[0],
			'user_registered' => sprintf( '2024-01-%02d 12:00:00', $i + 3 ),
		)
	);
	if ( is_wp_error( $id ) ) {
		rf_log( 'user error: ' . $id->get_error_message() );
		continue;
	}
	$wpdb->update( $wpdb->users, array( 'user_pass' => RF_PASS_HASH ), array( 'ID' => $id ) );
	$users[ $u[1] ] = $id;
}
foreach ( $users as $uid ) {
	clean_user_cache( $uid );
}

// ------------------------------------------------------------------------------------------------
// Taxonomies.
// ------------------------------------------------------------------------------------------------
function rf_cat( $name, $slug, $parent = 0, $desc = '' ) {
	$r = wp_insert_term( $name, 'category', array( 'slug' => $slug, 'parent' => $parent, 'description' => $desc ) );
	return is_wp_error( $r ) ? (int) $r->get_error_data() : (int) $r['term_id'];
}
$cat = array();
$cat['news']    = rf_cat( 'News', 'news', 0, 'Things that happened.' );
$cat['world']   = rf_cat( 'World', 'world', $cat['news'], 'News from around the world.' );
$cat['europe']  = rf_cat( 'Europe', 'europe', $cat['world'] );
$cat['tech']    = rf_cat( 'Technology', 'technology', 0, 'Bits & bytes.' );
$cat['rust']    = rf_cat( 'Rust', 'rust', $cat['tech'], 'The <strong>Rust</strong> language.' );
$cat['php']     = rf_cat( 'PHP', 'php', $cat['tech'] );
$cat['empty']   = rf_cat( 'Empty Category', 'empty-category', 0, 'Nothing here yet.' );
$cat['unicode'] = rf_cat( 'Café & Crème', 'cafe-creme' );
$cat['uncat']   = 1;

$tag_names = array( 'alpha', 'beta', 'gamma', 'delta', 'epsilon', 'zeta', 'eta', 'theta', 'iota', 'kappa', 'lambda', 'mu', 'Ünïcödé tag', 'multi word tag', 'C++' );
$tags      = array();
foreach ( $tag_names as $t ) {
	$r = wp_insert_term( $t, 'post_tag', array( 'description' => 'Tag ' . $t ) );
	$tags[ $t ] = is_wp_error( $r ) ? (int) $r->get_error_data() : (int) $r['term_id'];
}

// ------------------------------------------------------------------------------------------------
// Media (real image files, generated deterministically with GD).
// ------------------------------------------------------------------------------------------------
function rf_image_bits( $w, $h, $seed, $label, $type ) {
	$im = imagecreatetruecolor( $w, $h );
	if ( 'png' === $type ) {
		imagesavealpha( $im, true );
		imagealphablending( $im, false );
	}
	for ( $y = 0; $y < $h; $y++ ) {
		$r = ( $seed * 37 + (int) ( 200 * $y / $h ) ) % 256;
		$g = ( $seed * 91 + 60 ) % 256;
		$b = ( 255 - (int) ( 200 * $y / $h ) + $seed * 13 ) % 256;
		$a = 'png' === $type ? (int) ( 100 * $y / $h ) : 0;
		$c = imagecolorallocatealpha( $im, $r, $g, $b, min( 127, $a ) );
		imageline( $im, 0, $y, $w - 1, $y, $c );
	}
	$white = imagecolorallocate( $im, 255, 255, 255 );
	for ( $x = 0; $x < $w; $x += 40 ) {
		imageline( $im, $x, 0, $w - 1 - $x, $h - 1, $white );
	}
	imagestring( $im, 5, 10, 10, $label, $white );
	ob_start();
	switch ( $type ) {
		case 'png':
			imagepng( $im, null, 6 );
			break;
		case 'gif':
			imagegif( $im );
			break;
		case 'webp':
			imagewebp( $im, null, 80 );
			break;
		default:
			imagejpeg( $im, null, 85 );
	}
	imagedestroy( $im );
	return ob_get_clean();
}

function rf_wav_bits() {
	$rate    = 8000;
	$samples = '';
	for ( $i = 0; $i < $rate; $i++ ) { // one second, 440 Hz
		$samples .= pack( 'v', (int) ( 8000 * sin( 2 * M_PI * 440 * $i / $rate ) ) & 0xffff );
	}
	$len = strlen( $samples );
	return 'RIFF' . pack( 'V', 36 + $len ) . 'WAVEfmt ' . pack( 'VvvVVvv', 16, 1, 1, $rate, $rate * 2, 2, 16 ) . 'data' . pack( 'V', $len ) . $samples;
}

function rf_pdf_bits() {
	$objs   = array(
		'<< /Type /Catalog /Pages 2 0 R >>',
		'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
		'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
		"<< /Length 44 >>\nstream\nBT /F1 18 Tf 20 70 Td (RF difftest) Tj ET\nendstream",
		'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
	);
	$out    = "%PDF-1.4\n";
	$offset = array();
	foreach ( $objs as $i => $o ) {
		$offset[] = strlen( $out );
		$out     .= ( $i + 1 ) . " 0 obj\n$o\nendobj\n";
	}
	$xref = strlen( $out );
	$out .= 'xref' . "\n0 " . ( count( $objs ) + 1 ) . "\n0000000000 65535 f \n";
	foreach ( $offset as $o ) {
		$out .= sprintf( "%010d 00000 n \n", $o );
	}
	$out .= 'trailer << /Size ' . ( count( $objs ) + 1 ) . " /Root 1 0 R >>\nstartxref\n$xref\n%%EOF\n";
	return $out;
}

function rf_attach( $filename, $bits, $mime, $title, $date, $time_dir, $parent = 0, $extra = array() ) {
	$up = wp_upload_bits( $filename, null, $bits, $time_dir );
	if ( ! empty( $up['error'] ) ) {
		rf_log( "upload error $filename: " . $up['error'] );
		return 0;
	}
	$id = wp_insert_attachment(
		array_merge(
			array(
				'post_mime_type' => $mime,
				'post_title'     => $title,
				'post_content'   => $extra['description'] ?? '',
				'post_excerpt'   => $extra['caption'] ?? '',
				'post_status'    => 'inherit',
				'post_date'      => $date,
				'post_author'    => $extra['author'] ?? 1,
				'guid'           => $up['url'],
			)
		),
		$up['file'],
		$parent
	);
	wp_update_attachment_metadata( $id, wp_generate_attachment_metadata( $id, $up['file'] ) );
	if ( isset( $extra['alt'] ) ) {
		update_post_meta( $id, '_wp_attachment_image_alt', $extra['alt'] );
	}
	return $id;
}

$img = array();
$img['landscape'] = rf_attach( 'rf-landscape.jpg', rf_image_bits( 1600, 1000, 1, 'landscape 1600x1000', 'jpeg' ), 'image/jpeg', 'Landscape', '2024-02-01 10:00:00', '2024/02', 0, array( 'alt' => 'A gradient landscape', 'caption' => 'A landscape caption', 'description' => 'Landscape description.' ) );
$img['portrait']  = rf_attach( 'rf-portrait.jpg', rf_image_bits( 800, 1200, 2, 'portrait', 'jpeg' ), 'image/jpeg', 'Portrait', '2024-02-02 10:00:00', '2024/02', 0, array( 'alt' => 'A portrait' ) );
$img['huge']      = rf_attach( 'rf-huge.jpg', rf_image_bits( 3000, 2000, 3, 'huge (scaled)', 'jpeg' ), 'image/jpeg', 'Huge image', '2024-02-03 10:00:00', '2024/02', 0, array( 'alt' => 'Big', 'caption' => 'Scaled down by WordPress' ) );
$img['square']    = rf_attach( 'rf-square.png', rf_image_bits( 512, 512, 4, 'square png', 'png' ), 'image/png', 'Square PNG', '2024-02-04 10:00:00', '2024/02', 0, array( 'alt' => 'Square logo' ) );
$img['small']     = rf_attach( 'rf-small.gif', rf_image_bits( 120, 80, 5, 'gif', 'gif' ), 'image/gif', 'Small GIF', '2024-02-05 10:00:00', '2024/02', 0, array( 'alt' => '' ) );
$img['webp']      = rf_attach( 'rf-photo.webp', rf_image_bits( 1200, 800, 6, 'webp', 'webp' ), 'image/webp', 'WebP photo', '2024-03-01 10:00:00', '2024/03', 0, array( 'alt' => 'WebP' ) );
$img['g1']        = rf_attach( 'rf-gallery-1.jpg', rf_image_bits( 900, 600, 7, 'gallery 1', 'jpeg' ), 'image/jpeg', 'Gallery one', '2024-03-02 10:00:00', '2024/03', 0, array( 'alt' => 'Gallery one', 'caption' => 'First' ) );
$img['g2']        = rf_attach( 'rf-gallery-2.jpg', rf_image_bits( 900, 600, 8, 'gallery 2', 'jpeg' ), 'image/jpeg', 'Gallery two', '2024-03-03 10:00:00', '2024/03', 0, array( 'alt' => 'Gallery two' ) );
$img['g3']        = rf_attach( 'rf-gallery-3.jpg', rf_image_bits( 600, 900, 9, 'gallery 3', 'jpeg' ), 'image/jpeg', 'Gallery three', '2024-03-04 10:00:00', '2024/03', 0, array( 'alt' => 'Gallery three', 'caption' => 'Third' ) );
$media            = array();
$media['wav']     = rf_attach( 'rf-tone.wav', rf_wav_bits(), 'audio/wav', 'A tone', '2024-03-05 10:00:00', '2024/03', 0, array( 'description' => '440 Hz' ) );
$media['mp4']     = rf_attach( 'rf-clip.mp4', str_repeat( "\0", 64 ), 'video/mp4', 'A clip', '2024-03-06 10:00:00', '2024/03' );
$media['pdf']     = rf_attach( 'rf-document.pdf', rf_pdf_bits(), 'application/pdf', 'A document', '2024-03-07 10:00:00', '2024/03', 0, array( 'caption' => 'PDF caption' ) );

function rf_src( $id, $size = 'large' ) {
	$s = wp_get_attachment_image_src( $id, $size );
	return $s ? $s[0] : '';
}

update_option( 'site_logo', $img['square'] );
update_option( 'site_icon', $img['square'] );

// ------------------------------------------------------------------------------------------------
// Posts.
// ------------------------------------------------------------------------------------------------
$post_seq = 0;
function rf_post( $args ) {
	global $post_seq;
	$post_seq++;
	$defaults = array(
		'post_type'      => 'post',
		'post_status'    => 'publish',
		'post_author'    => 1,
		'comment_status' => 'open',
		'ping_status'    => 'closed',
		'post_date'      => sprintf( '2024-04-%02d 09:%02d:00', 1 + ( $post_seq % 28 ), $post_seq % 60 ),
	);
	$a        = array_merge( $defaults, $args );
	$meta     = $a['meta'] ?? array();
	$format   = $a['format'] ?? null;
	$sticky   = $a['sticky'] ?? false;
	$thumb    = $a['thumbnail'] ?? 0;
	unset( $a['meta'], $a['format'], $a['sticky'], $a['thumbnail'] );
	$id = wp_insert_post( wp_slash( $a ), true );
	if ( is_wp_error( $id ) ) {
		rf_log( 'post error: ' . $id->get_error_message() );
		return 0;
	}
	foreach ( $meta as $k => $v ) {
		update_post_meta( $id, $k, wp_slash( $v ) );
	}
	if ( $format ) {
		set_post_format( $id, $format );
	}
	if ( $sticky ) {
		stick_post( $id );
	}
	if ( $thumb ) {
		set_post_thumbnail( $id, $thumb );
	}
	return $id;
}

$lorem = array(
	'Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.',
	"It's a \"quoted\" sentence -- with dashes... and (c) symbols, 1/2 fractions and 'single quotes'.",
	'Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.',
	'Duis aute irure dolor in reprehenderit in <a href="https://example.org/">voluptate velit</a> esse cillum dolore eu fugiat nulla pariatur.',
	'Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.',
);
function rf_p( $text ) {
	return "<!-- wp:paragraph -->\n<p>$text</p>\n<!-- /wp:paragraph -->";
}
function rf_h( $text, $level = 2 ) {
	$attrs = 2 === $level ? '' : ' {"level":' . $level . '}';
	return "<!-- wp:heading$attrs -->\n<h$level class=\"wp-block-heading\">$text</h$level>\n<!-- /wp:heading -->";
}
function rf_img_block( $id, $size = 'large', $extra_attrs = '', $caption = '' ) {
	$src = rf_src( $id, $size );
	$alt = esc_attr( get_post_meta( $id, '_wp_attachment_image_alt', true ) );
	$cap = $caption ? '<figcaption class="wp-element-caption">' . $caption . '</figcaption>' : '';
	return "<!-- wp:image {\"id\":$id,\"sizeSlug\":\"$size\",\"linkDestination\":\"none\"$extra_attrs} -->\n<figure class=\"wp-block-image size-$size\"><img src=\"$src\" alt=\"$alt\" class=\"wp-image-$id\"/>$cap</figure>\n<!-- /wp:image -->";
}

$posts = array();

// Hierarchical dates: spread posts over 2023–2025 for date archives.
$filler_dates = array(
	'2023-01-15 08:00:00', '2023-03-20 12:30:00', '2023-03-21 18:45:00', '2023-07-04 07:15:00', '2023-11-30 23:59:00',
	'2024-01-10 10:10:10', '2024-02-29 14:00:00', '2024-05-05 05:05:05', '2024-08-15 16:20:00', '2024-12-24 20:00:00',
	'2025-01-01 00:00:01', '2025-02-14 09:30:00', '2025-06-21 12:00:00',
);
$authors_cycle = array( 1, $users['edith'], $users['arthur'], $users['zoe'], $users['root2'] );
$cats_cycle    = array( array( $cat['news'] ), array( $cat['world'] ), array( $cat['europe'] ), array( $cat['rust'], $cat['tech'] ), array( $cat['php'] ), array( $cat['unicode'] ), array( 1 ) );
foreach ( $filler_dates as $i => $d ) {
	$tagset = array_slice( array_values( $tags ), $i % 10, 1 + ( $i % 5 ) );
	$posts[ "filler$i" ] = rf_post(
		array(
			'post_title'    => sprintf( 'Filler post %02d', $i + 1 ),
			'post_name'     => sprintf( 'filler-post-%02d', $i + 1 ),
			'post_date'     => $d,
			'post_author'   => $authors_cycle[ $i % count( $authors_cycle ) ],
			'post_category' => $cats_cycle[ $i % count( $cats_cycle ) ],
			'tags_input'    => $tagset,
			'post_content'  => rf_p( $lorem[ $i % 5 ] ) . "\n\n" . rf_p( $lorem[ ( $i + 1 ) % 5 ] ),
			'post_excerpt'  => 0 === $i % 3 ? "Hand-written excerpt for filler $i." : '',
			'thumbnail'     => 0 === $i % 4 ? $img['landscape'] : 0,
		)
	);
}

// Long post with <!--more-->.
$posts['more'] = rf_post(
	array(
		'post_title'    => 'A long read with a more tag',
		'post_name'     => 'long-read',
		'post_date'     => '2025-03-01 10:00:00',
		'post_author'   => $users['arthur'],
		'post_category' => array( $cat['tech'] ),
		'tags_input'    => array( $tags['alpha'], $tags['beta'], $tags['C++'] ),
		'post_content'  => rf_p( $lorem[0] ) . "\n\n<!-- wp:more -->\n<!--more-->\n<!-- /wp:more -->\n\n" . implode( "\n\n", array_map( 'rf_p', $lorem ) ) . "\n\n" . rf_h( 'Second section' ) . "\n\n" . rf_p( str_repeat( $lorem[2] . ' ', 20 ) ),
		'thumbnail'     => $img['huge'],
	)
);

// Classic post with a custom more text.
$posts['more_custom'] = rf_post(
	array(
		'post_title'   => 'Classic post with custom more text',
		'post_name'    => 'classic-more-text',
		'post_date'    => '2025-03-02 10:00:00',
		'post_content' => "First paragraph of a classic post.\n\n<!--more Keep reading this one-->\n\nSecond paragraph, after the break.\n\nThird paragraph.",
	)
);

// Paginated post with <!--nextpage-->.
$posts['paged'] = rf_post(
	array(
		'post_title'    => 'A paginated post',
		'post_name'     => 'paginated-post',
		'post_date'     => '2025-03-03 10:00:00',
		'post_category' => array( $cat['news'] ),
		'post_content'  => rf_p( 'Page one content.' ) . "\n\n<!-- wp:nextpage -->\n<!--nextpage-->\n<!-- /wp:nextpage -->\n\n" . rf_p( 'Page two content.' ) . "\n\n<!-- wp:nextpage -->\n<!--nextpage-->\n<!-- /wp:nextpage -->\n\n" . rf_p( 'Page three content.' ),
	)
);

// Post formats.
$format_content = array(
	'aside'   => rf_p( 'Just a quick aside without a title being important.' ),
	'gallery' => "<!-- wp:gallery {\"linkTo\":\"none\"} -->\n<figure class=\"wp-block-gallery has-nested-images columns-default is-cropped\">" . rf_img_block( $img['g1'] ) . "\n\n" . rf_img_block( $img['g2'] ) . "\n\n" . rf_img_block( $img['g3'] ) . "</figure>\n<!-- /wp:gallery -->",
	'link'    => rf_p( '<a href="https://wordpress.org/">WordPress.org</a> is worth a visit.' ),
	'image'   => rf_img_block( $img['portrait'], 'large', '', 'An image post' ),
	'quote'   => "<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\">" . rf_p( 'Simplicity is prerequisite for reliability.' ) . "<cite>Edsger W. Dijkstra</cite></blockquote>\n<!-- /wp:quote -->",
	'status'  => rf_p( 'Feeling deterministic today.' ),
	'video'   => "<!-- wp:video {\"id\":{$media['mp4']}} -->\n<figure class=\"wp-block-video\"><video controls src=\"" . wp_get_attachment_url( $media['mp4'] ) . "\"></video></figure>\n<!-- /wp:video -->",
	'audio'   => "<!-- wp:audio {\"id\":{$media['wav']}} -->\n<figure class=\"wp-block-audio\"><audio controls src=\"" . wp_get_attachment_url( $media['wav'] ) . "\"></audio><figcaption class=\"wp-element-caption\">A 440 Hz tone</figcaption></figure>\n<!-- /wp:audio -->",
	'chat'    => rf_p( 'Alice: Hello?<br>Bob: Hi Alice.<br>Alice: Is this thing on?' ),
);
$d = 0;
foreach ( $format_content as $fmt => $content ) {
	$d++;
	$posts[ "format_$fmt" ] = rf_post(
		array(
			'post_title'    => 'aside' === $fmt || 'status' === $fmt ? '' : ucfirst( $fmt ) . ' format post',
			'post_name'     => "format-$fmt",
			'post_date'     => sprintf( '2025-04-%02d 11:00:00', $d ),
			'post_author'   => $users['edith'],
			'post_category' => array( $cat['news'] ),
			'tags_input'    => array( $tags['gamma'] ),
			'post_content'  => $content,
			'format'        => $fmt,
		)
	);
}

// Status variants.
$posts['sticky']    = rf_post( array( 'post_title' => 'A sticky post', 'post_name' => 'sticky-post', 'post_date' => '2023-02-02 10:00:00', 'post_content' => rf_p( 'I stick to the top of the blog.' ), 'sticky' => true, 'post_category' => array( $cat['news'] ) ) );
$posts['sticky2']   = rf_post( array( 'post_title' => 'Another sticky post', 'post_name' => 'sticky-post-2', 'post_date' => '2023-02-03 10:00:00', 'post_content' => rf_p( 'Me too.' ), 'sticky' => true ) );
$posts['private']   = rf_post( array( 'post_title' => 'A private post', 'post_name' => 'private-post', 'post_status' => 'private', 'post_date' => '2025-05-01 10:00:00', 'post_content' => rf_p( 'Only logged-in editors see this.' ) ) );
$posts['password']  = rf_post( array( 'post_title' => 'A password protected post', 'post_name' => 'protected-post', 'post_password' => 'secret', 'post_date' => '2025-05-02 10:00:00', 'post_content' => rf_p( 'The secret content.' ), 'post_excerpt' => 'Protected excerpt' ) );
$posts['future']    = rf_post( array( 'post_title' => 'A scheduled post', 'post_name' => 'scheduled-post', 'post_status' => 'future', 'post_date' => '2030-01-01 09:00:00', 'post_content' => rf_p( 'From the future.' ) ) );
$posts['draft']     = rf_post( array( 'post_title' => 'A draft post', 'post_name' => 'draft-post', 'post_status' => 'draft', 'post_date' => '2025-05-03 10:00:00', 'post_content' => rf_p( 'Work in progress.' ), 'post_author' => $users['connie'] ) );
$posts['pending']   = rf_post( array( 'post_title' => 'A pending post', 'post_name' => 'pending-post', 'post_status' => 'pending', 'post_date' => '2025-05-04 10:00:00', 'post_content' => rf_p( 'Awaiting review.' ), 'post_author' => $users['connie'] ) );
$posts['trash']     = rf_post( array( 'post_title' => 'A trashed post', 'post_name' => 'trashed-post', 'post_date' => '2025-05-05 10:00:00', 'post_content' => rf_p( 'Gone.' ) ) );
wp_trash_post( $posts['trash'] );
$posts['notitle']   = rf_post( array( 'post_title' => '', 'post_name' => 'untitled-post', 'post_date' => '2025-05-06 10:00:00', 'post_content' => rf_p( 'A post without a title.' ) ) );
$posts['unicode']   = rf_post( array( 'post_title' => 'Ünïcödé & <Entities> — “quotes” 日本語 🚀', 'post_name' => 'unicode-post', 'post_date' => '2025-05-07 10:00:00', 'post_content' => rf_p( 'Emoji 🚀, RTL: שלום עולם, CJK: 日本語, entities: &amp; &lt; &gt; &copy; &#8212;' ), 'tags_input' => array( $tags['Ünïcödé tag'], $tags['multi word tag'] ), 'post_category' => array( $cat['unicode'] ) ) );
$posts['closed']    = rf_post( array( 'post_title' => 'Comments closed', 'post_name' => 'comments-closed', 'comment_status' => 'closed', 'post_date' => '2025-05-08 10:00:00', 'post_content' => rf_p( 'No discussion here.' ) ) );

// ------------------------------------------------------------------------------------------------
// Block showcase posts.
// ------------------------------------------------------------------------------------------------
$text_blocks = implode(
	"\n\n",
	array(
		'<!-- wp:paragraph {"dropCap":true} -->' . "\n" . '<p class="has-drop-cap">' . $lorem[0] . '</p>' . "\n" . '<!-- /wp:paragraph -->',
		'<!-- wp:paragraph {"align":"center","style":{"typography":{"fontSize":"22px"},"color":{"text":"#a52a2a","background":"#fafad2"}}} -->' . "\n" . '<p class="has-text-align-center has-text-color has-background" style="color:#a52a2a;background-color:#fafad2;font-size:22px">Styled paragraph.</p>' . "\n" . '<!-- /wp:paragraph -->',
		'<!-- wp:paragraph {"fontSize":"large","textColor":"accent-1"} -->' . "\n" . '<p class="has-accent-1-color has-text-color has-large-font-size">Preset colour and size.</p>' . "\n" . '<!-- /wp:paragraph -->',
		rf_h( 'Heading level 2' ),
		rf_h( 'Heading level 3', 3 ),
		'<!-- wp:heading {"level":4,"style":{"typography":{"fontStyle":"italic"}},"className":"is-style-default"} -->' . "\n" . '<h4 class="wp-block-heading is-style-default" style="font-style:italic" id="anchor-h4">Heading level 4 with anchor</h4>' . "\n" . '<!-- /wp:heading -->',
		"<!-- wp:list -->\n<ul class=\"wp-block-list\"><!-- wp:list-item -->\n<li>First item</li>\n<!-- /wp:list-item -->\n\n<!-- wp:list-item -->\n<li>Second item<!-- wp:list -->\n<ul class=\"wp-block-list\"><!-- wp:list-item -->\n<li>Nested item</li>\n<!-- /wp:list-item --></ul>\n<!-- /wp:list --></li>\n<!-- /wp:list-item --></ul>\n<!-- /wp:list -->",
		"<!-- wp:list {\"ordered\":true,\"start\":3,\"reversed\":true} -->\n<ol reversed start=\"3\" class=\"wp-block-list\"><!-- wp:list-item -->\n<li>Three</li>\n<!-- /wp:list-item -->\n\n<!-- wp:list-item -->\n<li>Two</li>\n<!-- /wp:list-item --></ol>\n<!-- /wp:list -->",
		"<!-- wp:quote {\"className\":\"is-style-plain\"} -->\n<blockquote class=\"wp-block-quote is-style-plain\">" . rf_p( 'A plain quote.' ) . "<cite>Someone</cite></blockquote>\n<!-- /wp:quote -->",
		"<!-- wp:pullquote -->\n<figure class=\"wp-block-pullquote\"><blockquote><p>A pullquote that stands out.</p><cite>The Author</cite></blockquote></figure>\n<!-- /wp:pullquote -->",
		"<!-- wp:verse -->\n<pre class=\"wp-block-verse\">Roses are red,\n  violets are blue,\nRust is fast\n  and PHP too.</pre>\n<!-- /wp:verse -->",
		"<!-- wp:preformatted -->\n<pre class=\"wp-block-preformatted\">Preformatted   text\n\twith tabs &amp; spaces</pre>\n<!-- /wp:preformatted -->",
		"<!-- wp:code -->\n<pre class=\"wp-block-code\"><code>fn main() {\n    println!(\"Hello, &lt;world&gt;!\");\n}</code></pre>\n<!-- /wp:code -->",
		"<!-- wp:table {\"hasFixedLayout\":true,\"className\":\"is-style-stripes\"} -->\n<figure class=\"wp-block-table is-style-stripes\"><table class=\"has-fixed-layout\"><thead><tr><th>Language</th><th>Year</th></tr></thead><tbody><tr><td>PHP</td><td>1995</td></tr><tr><td>Rust</td><td>2015</td></tr></tbody><tfoot><tr><td>Total</td><td>2</td></tr></tfoot></table><figcaption class=\"wp-element-caption\">Languages</figcaption></figure>\n<!-- /wp:table -->",
		"<!-- wp:separator -->\n<hr class=\"wp-block-separator has-alpha-channel-opacity\"/>\n<!-- /wp:separator -->",
		"<!-- wp:separator {\"className\":\"is-style-dots\"} -->\n<hr class=\"wp-block-separator has-alpha-channel-opacity is-style-dots\"/>\n<!-- /wp:separator -->",
		"<!-- wp:spacer {\"height\":\"48px\"} -->\n<div style=\"height:48px\" aria-hidden=\"true\" class=\"wp-block-spacer\"></div>\n<!-- /wp:spacer -->",
		"<!-- wp:details -->\n<details class=\"wp-block-details\"><summary>Click to expand</summary>" . rf_p( 'Hidden details.' ) . "</details>\n<!-- /wp:details -->",
		"<!-- wp:details {\"showContent\":true} -->\n<details class=\"wp-block-details\" open><summary>Open by default</summary>" . rf_p( 'Visible details.' ) . "</details>\n<!-- /wp:details -->",
		"<!-- wp:html -->\n<div class=\"custom-html\"><strong>Custom</strong> HTML <span data-x=\"1\">block</span></div>\n<!-- /wp:html -->",
		"<!-- wp:shortcode -->\n[caption id=\"\" align=\"alignnone\" width=\"150\"]<img src=\"" . rf_src( $img['small'], 'full' ) . "\" width=\"120\" height=\"80\" /> Shortcode block caption[/caption]\n<!-- /wp:shortcode -->",
		'<!-- wp:paragraph -->' . "\n" . '<p>Footnote reference<sup data-fn="5a1b2c3d-0000-4000-8000-000000000001" class="fn"><a href="#5a1b2c3d-0000-4000-8000-000000000001" id="5a1b2c3d-0000-4000-8000-000000000001-link">1</a></sup> and another<sup data-fn="5a1b2c3d-0000-4000-8000-000000000002" class="fn"><a href="#5a1b2c3d-0000-4000-8000-000000000002" id="5a1b2c3d-0000-4000-8000-000000000002-link">2</a></sup>.</p>' . "\n" . '<!-- /wp:paragraph -->',
		'<!-- wp:footnotes /-->',
		'<!-- wp:math {"latex":"x^2+y^2=z^2","mathML":"<semantics><mrow><msup><mi>x</mi><mn>2</mn></msup><mo>+</mo><msup><mi>y</mi><mn>2</mn></msup><mo>=</mo><msup><mi>z</mi><mn>2</mn></msup></mrow><annotation encoding=\"application/x-tex\">x^2+y^2=z^2</annotation></semantics>"} -->' . "\n" . '<math display="block"><semantics><mrow><msup><mi>x</mi><mn>2</mn></msup><mo>+</mo><msup><mi>y</mi><mn>2</mn></msup><mo>=</mo><msup><mi>z</mi><mn>2</mn></msup></mrow><annotation encoding="application/x-tex">x^2+y^2=z^2</annotation></semantics></math>' . "\n" . '<!-- /wp:math -->',
		"<!-- wp:accordion -->\n<div role=\"group\" class=\"wp-block-accordion\"><!-- wp:accordion-item -->\n<div class=\"wp-block-accordion-item\"><!-- wp:accordion-heading {\"title\":\"First question\"} -->\n<h3 class=\"wp-block-accordion-heading\"><button class=\"wp-block-accordion-heading__toggle\"><span class=\"wp-block-accordion-heading__toggle-title\">First question</span><span class=\"wp-block-accordion-heading__toggle-icon\" aria-hidden=\"true\">+</span></button></h3>\n<!-- /wp:accordion-heading -->\n\n<!-- wp:accordion-panel -->\n<div role=\"region\" class=\"wp-block-accordion-panel\">" . rf_p( 'First answer.' ) . "</div>\n<!-- /wp:accordion-panel --></div>\n<!-- /wp:accordion-item -->\n\n<!-- wp:accordion-item {\"openByDefault\":true} -->\n<div class=\"wp-block-accordion-item\"><!-- wp:accordion-heading {\"openByDefault\":true,\"title\":\"Second question\"} -->\n<h3 class=\"wp-block-accordion-heading\"><button class=\"wp-block-accordion-heading__toggle\"><span class=\"wp-block-accordion-heading__toggle-title\">Second question</span><span class=\"wp-block-accordion-heading__toggle-icon\" aria-hidden=\"true\">+</span></button></h3>\n<!-- /wp:accordion-heading -->\n\n<!-- wp:accordion-panel -->\n<div role=\"region\" class=\"wp-block-accordion-panel\">" . rf_p( 'Second answer.' ) . "</div>\n<!-- /wp:accordion-panel --></div>\n<!-- /wp:accordion-item --></div>\n<!-- /wp:accordion -->",
		"<!-- wp:tabs -->\n<div class=\"wp-block-tabs\"><!-- wp:tab-list {\"tabs\":[{\"label\":\"Tab one\"},{\"label\":\"Tab two\"}]} /-->\n\n<!-- wp:tab-panels -->\n<div class=\"wp-block-tab-panels\"><!-- wp:tab-panel {\"label\":\"Tab one\"} -->\n<div class=\"wp-block-tab-panel\">" . rf_p( 'Tab one content.' ) . "</div>\n<!-- /wp:tab-panel -->\n\n<!-- wp:tab-panel {\"label\":\"Tab two\"} -->\n<div class=\"wp-block-tab-panel\">" . rf_p( 'Tab two content.' ) . "</div>\n<!-- /wp:tab-panel --></div>\n<!-- /wp:tab-panels --></div>\n<!-- /wp:tabs -->",
		'<!-- wp:icon {"icon":"core/star-filled"} /-->',
		'<!-- wp:freeform -->' . "\n" . '<p>Legacy <em>freeform</em> block content.</p>' . "\n" . '<!-- /wp:freeform -->',
		'<!-- wp:missing {"originalName":"acme/unknown-block","originalUndelimitedContent":"<div>Unknown</div>","originalContent":"<!-- wp:acme/unknown-block -->\n<div>Unknown</div>\n<!-- /wp:acme/unknown-block -->"} -->' . "\n" . '<!-- wp:acme/unknown-block -->' . "\n" . '<div>Unknown</div>' . "\n" . '<!-- /wp:acme/unknown-block -->' . "\n" . '<!-- /wp:missing -->',
		'<!-- wp:acme/unregistered {"foo":"bar"} -->' . "\n" . '<div class="acme">Unregistered block markup</div>' . "\n" . '<!-- /wp:acme/unregistered -->',
	)
);
$posts['blocks_text'] = rf_post(
	array(
		'post_title'    => 'Block showcase: text',
		'post_name'     => 'blocks-text',
		'post_date'     => '2025-06-01 10:00:00',
		'post_category' => array( $cat['tech'] ),
		'tags_input'    => array( $tags['delta'], $tags['epsilon'] ),
		'post_content'  => $text_blocks,
		'meta'          => array( 'footnotes' => '[{"content":"The first <em>footnote</em>.","id":"5a1b2c3d-0000-4000-8000-000000000001"},{"content":"The second footnote.","id":"5a1b2c3d-0000-4000-8000-000000000002"}]' ),
	)
);

$gallery_ids = array( $img['g1'], $img['g2'], $img['g3'] );
$media_blocks = implode(
	"\n\n",
	array(
		rf_img_block( $img['landscape'], 'large', ',"lightbox":{"enabled":true}', 'Image with lightbox' ),
		rf_img_block( $img['portrait'], 'medium', ',"align":"right"' ),
		"<!-- wp:image {\"id\":{$img['square']},\"width\":\"200px\",\"sizeSlug\":\"full\",\"linkDestination\":\"custom\",\"className\":\"is-style-rounded\"} -->\n<figure class=\"wp-block-image size-full is-resized is-style-rounded\"><a href=\"https://example.org/\"><img src=\"" . rf_src( $img['square'], 'full' ) . "\" alt=\"Square logo\" class=\"wp-image-{$img['square']}\" style=\"width:200px\"/></a></figure>\n<!-- /wp:image -->",
		"<!-- wp:image {\"sizeSlug\":\"large\"} -->\n<figure class=\"wp-block-image size-large\"><img src=\"https://example.org/external.jpg\" alt=\"External image\"/></figure>\n<!-- /wp:image -->",
		"<!-- wp:gallery {\"columns\":3,\"linkTo\":\"media\",\"sizeSlug\":\"thumbnail\"} -->\n<figure class=\"wp-block-gallery has-nested-images columns-3 is-cropped\">" . implode( "\n\n", array_map( fn( $id ) => rf_img_block( $id, 'thumbnail' ), $gallery_ids ) ) . "<figcaption class=\"blocks-gallery-caption wp-element-caption\">Gallery caption</figcaption></figure>\n<!-- /wp:gallery -->",
		"<!-- wp:cover {\"url\":\"" . rf_src( $img['landscape'], 'full' ) . "\",\"id\":{$img['landscape']},\"dimRatio\":50,\"overlayColor\":\"contrast\",\"isUserOverlayColor\":true,\"minHeight\":300,\"layout\":{\"type\":\"constrained\"}} -->\n<div class=\"wp-block-cover\" style=\"min-height:300px\"><img class=\"wp-block-cover__image-background wp-image-{$img['landscape']}\" alt=\"\" src=\"" . rf_src( $img['landscape'], 'full' ) . "\" data-object-fit=\"cover\"/><span aria-hidden=\"true\" class=\"wp-block-cover__background has-contrast-background-color has-background-dim\"></span><div class=\"wp-block-cover__inner-container\">" . '<!-- wp:paragraph {"align":"center","fontSize":"large"} -->' . "\n" . '<p class="has-text-align-center has-large-font-size">Cover with image</p>' . "\n<!-- /wp:paragraph --></div></div>\n<!-- /wp:cover -->",
		"<!-- wp:cover {\"customOverlayColor\":\"#3a5a40\",\"isUserOverlayColor\":true,\"isDark\":true} -->\n<div class=\"wp-block-cover is-dark\"><span aria-hidden=\"true\" class=\"wp-block-cover__background has-background-dim-100 has-background-dim\" style=\"background-color:#3a5a40\"></span><div class=\"wp-block-cover__inner-container\">" . rf_p( 'Colour-only cover' ) . "</div></div>\n<!-- /wp:cover -->",
		"<!-- wp:media-text {\"mediaId\":{$img['portrait']},\"mediaLink\":\"" . get_attachment_link( $img['portrait'] ) . "\",\"mediaType\":\"image\"} -->\n<div class=\"wp-block-media-text is-stacked-on-mobile\"><figure class=\"wp-block-media-text__media\"><img src=\"" . rf_src( $img['portrait'], 'full' ) . "\" alt=\"\" class=\"wp-image-{$img['portrait']} size-full\"/></figure><div class=\"wp-block-media-text__content\">" . rf_p( 'Media and text content.' ) . "</div></div>\n<!-- /wp:media-text -->",
		"<!-- wp:media-text {\"mediaPosition\":\"right\",\"mediaId\":{$img['g1']},\"mediaType\":\"image\",\"imageFill\":true} -->\n<div class=\"wp-block-media-text has-media-on-the-right is-stacked-on-mobile is-image-fill-element\"><div class=\"wp-block-media-text__content\">" . rf_p( 'Media on the right.' ) . "</div><figure class=\"wp-block-media-text__media\"><img src=\"" . rf_src( $img['g1'], 'full' ) . "\" alt=\"\" class=\"wp-image-{$img['g1']} size-full\" style=\"object-position:50% 50%\"/></figure></div>\n<!-- /wp:media-text -->",
		"<!-- wp:audio {\"id\":{$media['wav']}} -->\n<figure class=\"wp-block-audio\"><audio controls src=\"" . wp_get_attachment_url( $media['wav'] ) . "\"></audio></figure>\n<!-- /wp:audio -->",
		"<!-- wp:video {\"id\":{$media['mp4']}} -->\n<figure class=\"wp-block-video\"><video controls src=\"" . wp_get_attachment_url( $media['mp4'] ) . "\"></video><figcaption class=\"wp-element-caption\">Video caption</figcaption></figure>\n<!-- /wp:video -->",
		"<!-- wp:file {\"id\":{$media['pdf']},\"href\":\"" . wp_get_attachment_url( $media['pdf'] ) . "\",\"displayPreview\":true} -->\n<div class=\"wp-block-file\"><object class=\"wp-block-file__embed\" data=\"" . wp_get_attachment_url( $media['pdf'] ) . "\" type=\"application/pdf\" style=\"width:100%;height:600px\" aria-label=\"Embed of A document.\"></object><a id=\"wp-block-file--media-00000000-0000-4000-8000-00000000f11e\" href=\"" . wp_get_attachment_url( $media['pdf'] ) . "\">A document</a><a href=\"" . wp_get_attachment_url( $media['pdf'] ) . "\" class=\"wp-block-file__button wp-element-button\" download aria-describedby=\"wp-block-file--media-00000000-0000-4000-8000-00000000f11e\">Download</a></div>\n<!-- /wp:file -->",
		"<!-- wp:embed {\"url\":\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\",\"type\":\"video\",\"providerNameSlug\":\"youtube\",\"responsive\":true,\"className\":\"wp-embed-aspect-16-9 wp-has-aspect-ratio\"} -->\n<figure class=\"wp-block-embed is-type-video is-provider-youtube wp-block-embed-youtube wp-embed-aspect-16-9 wp-has-aspect-ratio\"><div class=\"wp-block-embed__wrapper\">\nhttps://www.youtube.com/watch?v=dQw4w9WgXcQ\n</div><figcaption class=\"wp-element-caption\">Embed placeholder (external HTTP is blocked)</figcaption></figure>\n<!-- /wp:embed -->",
		"<!-- wp:embed {\"url\":\"https://twitter.com/WordPress/status/1\",\"type\":\"rich\",\"providerNameSlug\":\"twitter\"} -->\n<figure class=\"wp-block-embed is-type-rich is-provider-twitter wp-block-embed-twitter\"><div class=\"wp-block-embed__wrapper\">\nhttps://twitter.com/WordPress/status/1\n</div></figure>\n<!-- /wp:embed -->",
		"<!-- wp:playlist {\"type\":\"audio\"} -->\n<figure class=\"wp-block-playlist\"><!-- wp:playlist-track {\"id\":{$media['wav']},\"src\":\"" . wp_get_attachment_url( $media['wav'] ) . "\",\"type\":\"audio\",\"title\":\"A tone\",\"artist\":\"RF\"} /--></figure>\n<!-- /wp:playlist -->",
	)
);
$posts['blocks_media'] = rf_post(
	array(
		'post_title'    => 'Block showcase: media',
		'post_name'     => 'blocks-media',
		'post_date'     => '2025-06-02 10:00:00',
		'post_category' => array( $cat['tech'] ),
		'post_content'  => $media_blocks,
		'thumbnail'     => $img['webp'],
	)
);
foreach ( array_merge( $gallery_ids, array( $img['landscape'], $media['wav'] ) ) as $att ) {
	// Attach some media to the showcase post (parent) for attachment pages / [gallery].
	$wpdb->update( $wpdb->posts, array( 'post_parent' => $posts['blocks_media'] ), array( 'ID' => $att ) );
}
clean_post_cache( $posts['blocks_media'] );

$design_blocks = implode(
	"\n\n",
	array(
		"<!-- wp:buttons -->\n<div class=\"wp-block-buttons\"><!-- wp:button -->\n<div class=\"wp-block-button\"><a class=\"wp-block-button__link wp-element-button\" href=\"" . rf_url( '/' ) . "\">Fill button</a></div>\n<!-- /wp:button -->\n\n<!-- wp:button {\"className\":\"is-style-outline\"} -->\n<div class=\"wp-block-button is-style-outline\"><a class=\"wp-block-button__link wp-element-button\" href=\"https://example.org\" target=\"_blank\" rel=\"noreferrer noopener\">Outline button</a></div>\n<!-- /wp:button --></div>\n<!-- /wp:buttons -->",
		"<!-- wp:buttons {\"layout\":{\"type\":\"flex\",\"justifyContent\":\"center\"}} -->\n<div class=\"wp-block-buttons\"><!-- wp:button {\"backgroundColor\":\"accent-2\",\"width\":50,\"style\":{\"border\":{\"radius\":\"0px\"}}} -->\n<div class=\"wp-block-button has-custom-width wp-block-button__width-50\"><a class=\"wp-block-button__link has-accent-2-background-color has-background wp-element-button\" style=\"border-radius:0px\">Centered</a></div>\n<!-- /wp:button --></div>\n<!-- /wp:buttons -->",
		"<!-- wp:columns -->\n<div class=\"wp-block-columns\"><!-- wp:column -->\n<div class=\"wp-block-column\">" . rf_p( 'Column one.' ) . "</div>\n<!-- /wp:column -->\n\n<!-- wp:column {\"width\":\"66.66%\"} -->\n<div class=\"wp-block-column\" style=\"flex-basis:66.66%\">" . rf_p( 'Column two (wide).' ) . "</div>\n<!-- /wp:column --></div>\n<!-- /wp:columns -->",
		"<!-- wp:columns {\"verticalAlignment\":\"center\",\"isStackedOnMobile\":false,\"style\":{\"spacing\":{\"blockGap\":{\"left\":\"40px\"}}}} -->\n<div class=\"wp-block-columns are-vertically-aligned-center is-not-stacked-on-mobile\"><!-- wp:column {\"verticalAlignment\":\"center\"} -->\n<div class=\"wp-block-column is-vertically-aligned-center\">" . rf_p( 'A' ) . "</div>\n<!-- /wp:column -->\n\n<!-- wp:column {\"verticalAlignment\":\"center\"} -->\n<div class=\"wp-block-column is-vertically-aligned-center\">" . rf_p( 'B' ) . "</div>\n<!-- /wp:column -->\n\n<!-- wp:column {\"verticalAlignment\":\"center\"} -->\n<div class=\"wp-block-column is-vertically-aligned-center\">" . rf_p( 'C' ) . "</div>\n<!-- /wp:column --></div>\n<!-- /wp:columns -->",
		"<!-- wp:group {\"layout\":{\"type\":\"constrained\",\"contentSize\":\"480px\"}} -->\n<div class=\"wp-block-group\">" . rf_p( 'Constrained group.' ) . "</div>\n<!-- /wp:group -->",
		"<!-- wp:group {\"style\":{\"spacing\":{\"padding\":{\"top\":\"var:preset|spacing|40\",\"bottom\":\"20px\"},\"margin\":{\"top\":\"0\"}},\"color\":{\"background\":\"#eeeeee\"},\"border\":{\"width\":\"2px\",\"style\":\"dashed\",\"color\":\"#999999\",\"radius\":\"8px\"}},\"layout\":{\"type\":\"flex\",\"flexWrap\":\"nowrap\",\"justifyContent\":\"space-between\"}} -->\n<div class=\"wp-block-group has-border-color has-background\" style=\"border-color:#999999;border-style:dashed;border-width:2px;border-radius:8px;background-color:#eeeeee;margin-top:0;padding-top:var(--wp--preset--spacing--40);padding-bottom:20px\">" . rf_p( 'Row left' ) . "\n\n" . rf_p( 'Row right' ) . "</div>\n<!-- /wp:group -->",
		"<!-- wp:group {\"layout\":{\"type\":\"flex\",\"orientation\":\"vertical\",\"justifyContent\":\"center\"}} -->\n<div class=\"wp-block-group\">" . rf_p( 'Stack one' ) . "\n\n" . rf_p( 'Stack two' ) . "</div>\n<!-- /wp:group -->",
		"<!-- wp:group {\"layout\":{\"type\":\"grid\",\"columnCount\":3,\"minimumColumnWidth\":null}} -->\n<div class=\"wp-block-group\">" . rf_p( 'Grid 1' ) . "\n\n" . rf_p( 'Grid 2' ) . "\n\n" . rf_p( 'Grid 3' ) . "\n\n" . rf_p( 'Grid 4' ) . "</div>\n<!-- /wp:group -->",
		"<!-- wp:group {\"tagName\":\"section\",\"align\":\"full\",\"style\":{\"elements\":{\"link\":{\"color\":{\"text\":\"#ff0000\"}}}},\"layout\":{\"type\":\"default\"}} -->\n<section class=\"wp-block-group alignfull has-link-color\">" . rf_p( 'Section with <a href="#">red links</a>.' ) . "</section>\n<!-- /wp:group -->",
		"<!-- wp:social-links {\"className\":\"is-style-logos-only\"} -->\n<ul class=\"wp-block-social-links is-style-logos-only\"><!-- wp:social-link {\"url\":\"https://wordpress.org\",\"service\":\"wordpress\"} /-->\n\n<!-- wp:social-link {\"url\":\"https://github.com/\",\"service\":\"github\",\"label\":\"Code\"} /-->\n\n<!-- wp:social-link {\"url\":\"mailto:hello@example.org\",\"service\":\"mail\"} /--></ul>\n<!-- /wp:social-links -->",
		'<!-- wp:block {"ref":__SYNCED__} /-->',
		'<!-- wp:pattern {"slug":"twentytwentyfive/cta-centered-heading"} /-->',
	)
);

// Synced pattern (wp_block) + a pattern category.
$synced = rf_post(
	array(
		'post_type'    => 'wp_block',
		'post_title'   => 'Synced call to action',
		'post_name'    => 'synced-call-to-action',
		'post_date'    => '2024-06-01 10:00:00',
		'post_content' => "<!-- wp:group {\"layout\":{\"type\":\"constrained\"}} -->\n<div class=\"wp-block-group\">" . rf_h( 'Synced pattern heading', 3 ) . "\n\n" . rf_p( 'This content lives in a wp_block post.' ) . "</div>\n<!-- /wp:group -->",
	)
);
$unsynced = rf_post(
	array(
		'post_type'    => 'wp_block',
		'post_title'   => 'Unsynced pattern',
		'post_name'    => 'unsynced-pattern',
		'post_date'    => '2024-06-02 10:00:00',
		'post_content' => rf_p( 'An unsynced pattern.' ),
		'meta'         => array( 'wp_pattern_sync_status' => 'unsynced' ),
	)
);
$pc = wp_insert_term( 'RF Patterns', 'wp_pattern_category' );
if ( ! is_wp_error( $pc ) ) {
	wp_set_object_terms( $synced, array( (int) $pc['term_id'] ), 'wp_pattern_category' );
}

$posts['blocks_design'] = rf_post(
	array(
		'post_title'    => 'Block showcase: design',
		'post_name'     => 'blocks-design',
		'post_date'     => '2025-06-03 10:00:00',
		'post_category' => array( $cat['tech'] ),
		'post_content'  => str_replace( '__SYNCED__', (string) $synced, $design_blocks ),
	)
);

// ------------------------------------------------------------------------------------------------
// Pages.
// ------------------------------------------------------------------------------------------------
$pages = array();
$pages['about']   = rf_post( array( 'post_type' => 'page', 'post_title' => 'About', 'post_name' => 'about', 'menu_order' => 1, 'post_date' => '2024-01-05 10:00:00', 'post_content' => rf_p( 'About this site.' ) . "\n\n<!-- wp:page-list {\"parentPageID\":0} /-->", 'thumbnail' => $img['landscape'] ) );
$pages['team']    = rf_post( array( 'post_type' => 'page', 'post_title' => 'Team', 'post_name' => 'team', 'post_parent' => $pages['about'], 'menu_order' => 1, 'post_date' => '2024-01-06 10:00:00', 'post_content' => rf_p( 'Our team.' ) . "\n\n<!-- wp:avatar {\"userId\":{$users['edith']},\"size\":64} /-->" ) );
$pages['member']  = rf_post( array( 'post_type' => 'page', 'post_title' => 'Team Member', 'post_name' => 'member', 'post_parent' => $pages['team'], 'post_date' => '2024-01-07 10:00:00', 'post_content' => rf_p( 'A deeply nested page.' ) ) );
$pages['history'] = rf_post( array( 'post_type' => 'page', 'post_title' => 'History', 'post_name' => 'history', 'post_parent' => $pages['about'], 'menu_order' => 2, 'post_date' => '2024-01-08 10:00:00', 'post_content' => rf_p( 'Our history.' ) ) );
$pages['contact'] = rf_post( array( 'post_type' => 'page', 'post_title' => 'Contact', 'post_name' => 'contact', 'menu_order' => 3, 'comment_status' => 'closed', 'post_date' => '2024-01-09 10:00:00', 'post_content' => rf_p( 'Write to <a href="mailto:hello@example.org">hello@example.org</a>.' ) . "\n\n<!-- wp:search {\"label\":\"Search\",\"buttonText\":\"Search\",\"buttonPosition\":\"button-inside\",\"buttonUseIcon\":true} /-->" ) );
$pages['front']   = rf_post( array( 'post_type' => 'page', 'post_title' => 'Front Page', 'post_name' => 'front-page', 'menu_order' => 0, 'comment_status' => 'closed', 'post_date' => '2024-01-10 10:00:00', 'post_content' => rf_h( 'Welcome' ) . "\n\n" . rf_p( 'This is the static front page variant.' ) . "\n\n<!-- wp:latest-posts {\"postsToShow\":3,\"displayPostDate\":true} /-->" ) );
$pages['blog']    = rf_post( array( 'post_type' => 'page', 'post_title' => 'Blog', 'post_name' => 'blog', 'menu_order' => 4, 'post_date' => '2024-01-11 10:00:00', 'post_content' => '' ) );
$pages['private'] = rf_post( array( 'post_type' => 'page', 'post_title' => 'Private Page', 'post_name' => 'private-page', 'post_status' => 'private', 'post_date' => '2024-01-12 10:00:00', 'post_content' => rf_p( 'Private page.' ) ) );
$pages['draft']   = rf_post( array( 'post_type' => 'page', 'post_title' => 'Draft Page', 'post_name' => 'draft-page', 'post_status' => 'draft', 'post_date' => '2024-01-13 10:00:00', 'post_content' => rf_p( 'Draft page.' ) ) );
$pages['locked']  = rf_post( array( 'post_type' => 'page', 'post_title' => 'Protected Page', 'post_name' => 'protected-page', 'post_password' => 'secret', 'post_date' => '2024-01-14 10:00:00', 'post_content' => rf_p( 'Protected page content.' ) ) );
$pages['notitle'] = rf_post( array( 'post_type' => 'page', 'post_title' => 'Page Without Title Template', 'post_name' => 'no-title-template', 'post_date' => '2024-01-15 10:00:00', 'post_content' => rf_p( 'Uses the page-no-title template.' ), 'meta' => array( '_wp_page_template' => 'page-no-title' ) ) );
$pages['landing'] = rf_post( array( 'post_type' => 'page', 'post_title' => 'Landing', 'post_name' => 'landing', 'post_date' => '2024-01-16 10:00:00', 'post_content' => rf_p( 'Uses a user-created custom template stored in the database.' ), 'meta' => array( '_wp_page_template' => 'wp-custom-template-rf-landing' ) ) );

// ------------------------------------------------------------------------------------------------
// Dynamic / widget / query blocks.
// ------------------------------------------------------------------------------------------------
$query_loop = '<!-- wp:query {"queryId":7,"query":{"perPage":3,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","author":"","search":"","exclude":[],"sticky":"","inherit":false},"layout":{"type":"default"}} -->' . "\n"
	. '<div class="wp-block-query"><!-- wp:post-template -->' . "\n"
	. '<!-- wp:post-title {"isLink":true,"level":3} /-->' . "\n\n"
	. '<!-- wp:post-date {"isLink":true} /-->' . "\n\n"
	. '<!-- wp:post-author-name /-->' . "\n\n"
	. '<!-- wp:post-excerpt {"moreText":"Read on","excerptLength":20} /-->' . "\n\n"
	. '<!-- wp:post-featured-image {"isLink":true,"aspectRatio":"16/9"} /-->' . "\n\n"
	. '<!-- wp:post-terms {"term":"category"} /-->' . "\n\n"
	. '<!-- wp:post-terms {"term":"post_tag","separator":" | "} /-->' . "\n\n"
	. '<!-- wp:post-comments-count /-->' . "\n\n"
	. '<!-- wp:post-comments-link /-->' . "\n\n"
	. '<!-- wp:post-time-to-read /-->' . "\n\n"
	. '<!-- wp:read-more /-->' . "\n"
	. '<!-- /wp:post-template -->' . "\n\n"
	. '<!-- wp:query-pagination -->' . "\n"
	. '<!-- wp:query-pagination-previous /-->' . "\n\n"
	. '<!-- wp:query-pagination-numbers /-->' . "\n\n"
	. '<!-- wp:query-pagination-next /-->' . "\n"
	. '<!-- /wp:query-pagination -->' . "\n\n"
	. '<!-- wp:query-total /-->' . "\n\n"
	. '<!-- wp:query-no-results -->' . "\n" . rf_p( 'No posts found.' ) . "\n" . '<!-- /wp:query-no-results --></div>' . "\n"
	. '<!-- /wp:query -->';
$query_grid = '<!-- wp:query {"queryId":8,"query":{"perPage":4,"pages":0,"offset":2,"postType":"post","order":"asc","orderBy":"title","author":"","search":"","exclude":[],"sticky":"exclude","inherit":false,"taxQuery":{"category":[' . $cat['news'] . ']}}} -->' . "\n"
	. '<div class="wp-block-query"><!-- wp:post-template {"layout":{"type":"grid","columnCount":2}} -->' . "\n"
	. '<!-- wp:post-title /-->' . "\n\n"
	. '<!-- wp:post-content /-->' . "\n"
	. '<!-- /wp:post-template --></div>' . "\n"
	. '<!-- /wp:query -->';
$terms_query = '<!-- wp:terms-query {"termQuery":{"perPage":10,"taxonomy":"category","order":"asc","orderBy":"name","include":[],"hideEmpty":true,"showNested":false,"inherit":false}} -->' . "\n"
	. '<div class="wp-block-terms-query"><!-- wp:term-template -->' . "\n"
	. '<!-- wp:term-name {"isLink":true} /-->' . "\n\n"
	. '<!-- wp:term-count /-->' . "\n\n"
	. '<!-- wp:term-description /-->' . "\n"
	. '<!-- /wp:term-template --></div>' . "\n"
	. '<!-- /wp:terms-query -->';
$widget_blocks = implode(
	"\n\n",
	array(
		'<!-- wp:latest-posts {"postsToShow":5,"displayPostContent":true,"excerptLength":10,"displayAuthor":true,"displayPostDate":true,"displayFeaturedImage":true,"featuredImageSizeSlug":"thumbnail"} /-->',
		'<!-- wp:latest-posts {"postLayout":"grid","columns":2,"categories":[{"id":' . $cat['news'] . '}],"order":"asc","orderBy":"title"} /-->',
		'<!-- wp:latest-comments {"commentsToShow":4,"displayAvatar":true,"displayDate":true,"displayExcerpt":true} /-->',
		'<!-- wp:archives {"showPostCounts":true} /-->',
		'<!-- wp:archives {"displayAsDropdown":true,"type":"yearly"} /-->',
		'<!-- wp:calendar {"month":4,"year":2025} /-->',
		'<!-- wp:calendar /-->',
		'<!-- wp:categories {"showHierarchy":true,"showPostCounts":true} /-->',
		'<!-- wp:categories {"displayAsDropdown":true,"showEmpty":true} /-->',
		'<!-- wp:categories {"taxonomy":"post_tag","showOnlyTopLevel":true} /-->',
		'<!-- wp:tag-cloud /-->',
		'<!-- wp:tag-cloud {"taxonomy":"category","numberOfTags":5,"smallestFontSize":"10pt","largestFontSize":"20pt","className":"is-style-outline"} /-->',
		'<!-- wp:page-list /-->',
		'<!-- wp:page-list {"parentPageID":' . $pages['about'] . ',"isNested":true} /-->',
		'<!-- wp:search {"label":"Search the site","showLabel":true,"placeholder":"Type…","buttonText":"Go"} /-->',
		'<!-- wp:rss {"feedURL":"https://wordpress.org/news/feed/","itemsToShow":3} /-->',
		'<!-- wp:loginout {"displayLoginAsForm":true} /-->',
		'<!-- wp:site-title {"level":2} /-->',
		'<!-- wp:site-tagline /-->',
		'<!-- wp:site-logo {"width":80} /-->',
		'<!-- wp:avatar {"userId":' . $users['arthur'] . ',"size":48,"isLink":true} /-->',
		'<!-- wp:navigation {"ref":__NAV__,"overlayMenu":"never"} /-->',
		'<!-- wp:breadcrumbs /-->',
		$query_loop,
		$query_grid,
		$terms_query,
	)
);
$posts['blocks_dynamic'] = rf_post(
	array(
		'post_title'    => 'Block showcase: dynamic',
		'post_name'     => 'blocks-dynamic',
		'post_date'     => '2025-06-04 10:00:00',
		'post_category' => array( $cat['tech'] ),
		'post_content'  => $widget_blocks,
	)
);

// Internal embed (oEmbed of a local post: no HTTP, but random data-secret).
$posts['embed_local'] = rf_post(
	array(
		'post_title'   => 'Embedding a local post',
		'post_name'    => 'embed-local',
		'post_date'    => '2025-06-05 10:00:00',
		'post_content' => "<!-- wp:embed {\"url\":\"" . get_permalink( $posts['more'] ) . "\",\"type\":\"wp-embed\",\"providerNameSlug\":\"rustfolio-difftest\"} -->\n<figure class=\"wp-block-embed is-type-wp-embed is-provider-rustfolio-difftest wp-block-embed-rustfolio-difftest\"><div class=\"wp-block-embed__wrapper\">\n" . get_permalink( $posts['more'] ) . "\n</div></figure>\n<!-- /wp:embed -->",
	)
);

// Classic (non-block) content with shortcodes.
$posts['classic'] = rf_post(
	array(
		'post_title'    => 'Classic content with shortcodes',
		'post_name'     => 'classic-shortcodes',
		'post_date'     => '2025-06-06 10:00:00',
		'post_author'   => $users['zoe'],
		'post_category' => array( $cat['php'] ),
		'tags_input'    => array( $tags['kappa'], $tags['lambda'] ),
		'post_content'  => "This is <strong>classic</strong> content. It's auto-paragraphed -- \"texturized\" too...\nA line break.\n\nA new paragraph :) with a smiley.\n\n"
			. '[gallery ids="' . implode( ',', $gallery_ids ) . "\" columns=\"3\" size=\"thumbnail\"]\n\n"
			. '[gallery]' . "\n\n"
			. '[caption id="attachment_' . $img['landscape'] . '" align="aligncenter" width="300"]<img class="size-medium wp-image-' . $img['landscape'] . '" src="' . rf_src( $img['landscape'], 'medium' ) . '" alt="A gradient landscape" width="300" height="188" /> A captioned image[/caption]' . "\n\n"
			. '<img class="alignleft size-thumbnail wp-image-' . $img['portrait'] . '" src="' . rf_src( $img['portrait'], 'thumbnail' ) . '" alt="" width="150" height="150" />' . "\n\n"
			. '[audio src="' . wp_get_attachment_url( $media['wav'] ) . '"]' . "\n\n"
			. '[video src="' . wp_get_attachment_url( $media['mp4'] ) . '" width="640" height="360"]' . "\n\n"
			. '[playlist ids="' . $media['wav'] . '"]' . "\n\n"
			. '[embed]https://www.youtube.com/watch?v=dQw4w9WgXcQ[/embed]' . "\n\n"
			. "https://vimeo.com/123456\n\n"
			. '[unknown_shortcode foo="bar"]stays as text[/unknown_shortcode]' . "\n\n"
			. "<ul>\n<li>Classic list</li>\n<li>Item <code>two</code></li>\n</ul>\n\n<blockquote>A classic blockquote.</blockquote>\n\n<pre>pre  formatted\n  text</pre>",
	)
);
$wpdb->update( $wpdb->posts, array( 'post_parent' => $posts['classic'] ), array( 'ID' => $img['portrait'] ) );
clean_post_cache( $img['portrait'] );

// Multiple categories/tags, custom fields, excerpt.
$posts['meta'] = rf_post(
	array(
		'post_title'    => 'Many terms and custom fields',
		'post_name'     => 'many-terms',
		'post_date'     => '2025-06-07 10:00:00',
		'post_author'   => $users['edith'],
		'post_category' => array( $cat['news'], $cat['world'], $cat['europe'], $cat['rust'], $cat['php'] ),
		'tags_input'    => array_values( $tags ),
		'post_excerpt'  => 'An explicit excerpt with <em>markup</em>.',
		'post_content'  => rf_p( 'Tagged with everything.' ),
		'meta'          => array( 'mood' => 'curious', 'rating' => '5' ),
		'thumbnail'     => $img['portrait'],
	)
);

// Busy discussion: threaded and paginated comments.
$posts['discussion'] = rf_post(
	array(
		'post_title'    => 'A busy discussion',
		'post_name'     => 'busy-discussion',
		'post_date'     => '2025-07-01 10:00:00',
		'post_author'   => $users['arthur'],
		'post_category' => array( $cat['news'] ),
		'post_content'  => rf_p( 'Please discuss.' ),
	)
);

// More filler so that archives paginate (posts_per_page = 5).
for ( $i = 1; $i <= 6; $i++ ) {
	$posts[ "rust$i" ] = rf_post(
		array(
			'post_title'    => "Rust note $i",
			'post_name'     => "rust-note-$i",
			'post_date'     => sprintf( '2025-08-%02d 08:00:00', $i ),
			'post_author'   => $users['arthur'],
			'post_category' => array( $cat['rust'] ),
			'tags_input'    => array( $tags['alpha'] ),
			'post_content'  => rf_p( "Rust note number $i. " . $lorem[ $i % 5 ] ),
		)
	);
}

// ------------------------------------------------------------------------------------------------
// Comments.
// ------------------------------------------------------------------------------------------------
$cseq = 0;
function rf_comment( $post_id, $args ) {
	global $cseq;
	$cseq++;
	$ts   = strtotime( '2025-07-02 10:00:00 UTC' ) + $cseq * 3600;
	$user = isset( $args['user_id'] ) ? get_userdata( $args['user_id'] ) : null;
	$c    = array_merge(
		array(
			'comment_post_ID'      => $post_id,
			'comment_author'       => $user ? $user->display_name : 'Guest ' . $cseq,
			'comment_author_email' => $user ? $user->user_email : "guest$cseq@example.net",
			'comment_author_url'   => $user ? $user->user_url : ( 0 === $cseq % 2 ? "https://guest$cseq.example.net" : '' ),
			'comment_author_IP'    => '192.0.2.' . ( $cseq % 250 ),
			'comment_agent'        => 'rf-difftest/1.0',
			'comment_content'      => "Comment number $cseq. " . ( 0 === $cseq % 3 ? "With <strong>markup</strong> and a link https://example.org/$cseq" : 'Plain text.' ),
			'comment_date'         => gmdate( 'Y-m-d H:i:s', $ts + 7200 ),
			'comment_date_gmt'     => gmdate( 'Y-m-d H:i:s', $ts ),
			'comment_approved'     => 1,
			'comment_type'         => 'comment',
			'comment_parent'       => 0,
			'user_id'              => 0,
		),
		$args
	);
	$id = wp_insert_comment( wp_slash( $c ) );
	return $id;
}
$dp = $posts['discussion'];
$c1 = rf_comment( $dp, array() );
$c2 = rf_comment( $dp, array( 'comment_parent' => $c1, 'user_id' => 1 ) );
$c3 = rf_comment( $dp, array( 'comment_parent' => $c2, 'user_id' => $users['edith'] ) );
$c4 = rf_comment( $dp, array( 'comment_parent' => $c3 ) );
$c5 = rf_comment( $dp, array( 'comment_parent' => $c4, 'user_id' => $users['arthur'] ) ); // post author
$c6 = rf_comment( $dp, array( 'comment_parent' => $c5, 'user_id' => $users['sam'] ) );   // depth 6 > max 5
for ( $i = 0; $i < 12; $i++ ) {
	$top = rf_comment( $dp, array( 'user_id' => 0 === $i % 4 ? $users['sam'] : 0 ) );
	if ( 0 === $i % 3 ) {
		rf_comment( $dp, array( 'comment_parent' => $top ) );
	}
}
rf_comment( $dp, array( 'comment_approved' => '0', 'comment_content' => 'A comment awaiting moderation.' ) );
rf_comment( $dp, array( 'comment_approved' => 'spam', 'comment_content' => 'Buy cheap stuff!!! spam spam' ) );
rf_comment( $dp, array( 'comment_approved' => 'trash', 'comment_content' => 'A trashed comment.' ) );
rf_comment( $dp, array( 'comment_type' => 'pingback', 'comment_author' => 'Some Blog', 'comment_author_url' => 'https://blog.example.net/post/', 'comment_content' => '[&#8230;] a pingback excerpt [&#8230;]' ) );
rf_comment( $dp, array( 'comment_type' => 'trackback', 'comment_author' => 'Other Blog', 'comment_author_url' => 'https://other.example.net/t/', 'comment_content' => '<strong>Trackback title</strong> trackback excerpt' ) );
foreach ( array( $posts['more'], $posts['blocks_text'], $posts['format_image'], $pages['about'], $posts['filler0'] ) as $i => $p ) {
	$a = rf_comment( $p, array() );
	rf_comment( $p, array( 'comment_parent' => $a, 'user_id' => $users['edith'] ) );
	if ( 0 === $i ) {
		rf_comment( $p, array( 'comment_approved' => '0' ) );
	}
}
update_comment_meta( $c1, 'rf_meta', 'x' );

// Theme/"site editing" blocks used inside post content (author, navigation links, query title,
// the comments block family, deprecated text columns, legacy comments) + comments to render.
$theme_blocks = implode(
	"\n\n",
	array(
		'<!-- wp:post-author {"showAvatar":true,"showBio":true,"byline":"Written by","isLink":true} /-->',
		'<!-- wp:post-author {"avatarSize":24,"showAvatar":false,"textAlign":"right"} /-->',
		'<!-- wp:post-author-biography /-->',
		'<!-- wp:post-date {"displayType":"modified","format":"Y-m-d"} /-->',
		'<!-- wp:post-navigation-link {"type":"previous","showTitle":true,"linkLabel":true,"arrow":"arrow"} /-->',
		'<!-- wp:post-navigation-link {"label":"Next one","arrow":"chevron","taxonomy":"category"} /-->',
		'<!-- wp:query-title {"type":"archive"} /-->',
		'<!-- wp:query-title {"type":"search"} /-->',
		'<!-- wp:query-title {"type":"post-type"} /-->',
		"<!-- wp:text-columns {\"columns\":2,\"content\":[{\"children\":\"Left text column.\"},{\"children\":\"Right text column.\"}]} -->\n<div class=\"wp-block-text-columns alignundefined columns-2\"><div class=\"wp-block-column\"><p>Left text column.</p></div><div class=\"wp-block-column\"><p>Right text column.</p></div></div>\n<!-- /wp:text-columns -->",
		'<!-- wp:comments -->' . "\n" . '<div class="wp-block-comments">'
			. '<!-- wp:comments-title {"level":3,"showPostTitle":true,"showCommentsCount":true} /-->' . "\n\n"
			. '<!-- wp:comment-template -->' . "\n"
			. '<!-- wp:avatar {"size":32} /-->' . "\n\n"
			. '<!-- wp:comment-author-name {"isLink":true} /-->' . "\n\n"
			. '<!-- wp:comment-date {"format":"Y-m-d H:i","isLink":true} /-->' . "\n\n"
			. '<!-- wp:comment-content /-->' . "\n\n"
			. '<!-- wp:comment-reply-link /-->' . "\n\n"
			. '<!-- wp:comment-edit-link /-->' . "\n"
			. '<!-- /wp:comment-template -->' . "\n\n"
			. '<!-- wp:comments-pagination -->' . "\n"
			. '<!-- wp:comments-pagination-previous /-->' . "\n\n"
			. '<!-- wp:comments-pagination-numbers /-->' . "\n\n"
			. '<!-- wp:comments-pagination-next /-->' . "\n"
			. '<!-- /wp:comments-pagination -->' . "\n\n"
			. '<!-- wp:post-comments-form /-->'
			. '</div>' . "\n" . '<!-- /wp:comments -->',
		'<!-- wp:comments {"legacy":true} /-->',
	)
);
$posts['blocks_theme'] = rf_post(
	array(
		'post_title'    => 'Block showcase: theme blocks',
		'post_name'     => 'blocks-theme',
		'post_date'     => '2025-06-08 10:00:00',
		'post_author'   => $users['arthur'],
		'post_category' => array( $cat['tech'] ),
		'tags_input'    => array( $tags['beta'] ),
		'post_content'  => $theme_blocks,
	)
);
$tb1 = rf_comment( $posts['blocks_theme'], array() );
rf_comment( $posts['blocks_theme'], array( 'comment_parent' => $tb1, 'user_id' => $users['arthur'] ) );
rf_comment( $posts['blocks_theme'], array( 'user_id' => $users['zoe'] ) );

// ------------------------------------------------------------------------------------------------
// Navigation (wp_navigation) + classic menu.
// ------------------------------------------------------------------------------------------------
$nav_content = implode(
	"\n",
	array(
		'<!-- wp:home-link {"label":"Start"} /-->',
		'<!-- wp:navigation-link {"label":"Home","url":"' . rf_url( '/' ) . '","kind":"custom","isTopLevelLink":true} /-->',
		'<!-- wp:navigation-link {"label":"About","type":"page","id":' . $pages['about'] . ',"url":"' . get_permalink( $pages['about'] ) . '","kind":"post-type","isTopLevelLink":true} /-->',
		'<!-- wp:navigation-submenu {"label":"Topics","type":"category","id":' . $cat['news'] . ',"url":"' . get_term_link( $cat['news'] ) . '","kind":"taxonomy"} -->',
		'<!-- wp:navigation-link {"label":"World","type":"category","id":' . $cat['world'] . ',"url":"' . get_term_link( $cat['world'] ) . '","kind":"taxonomy"} /-->',
		'<!-- wp:navigation-link {"label":"Rust","type":"category","id":' . $cat['rust'] . ',"url":"' . get_term_link( $cat['rust'] ) . '","kind":"taxonomy"} /-->',
		'<!-- wp:navigation-link {"label":"Long read","type":"post","id":' . $posts['more'] . ',"url":"' . get_permalink( $posts['more'] ) . '","kind":"post-type"} /-->',
		'<!-- /wp:navigation-submenu -->',
		'<!-- wp:navigation-link {"label":"Contact","type":"page","id":' . $pages['contact'] . ',"url":"' . get_permalink( $pages['contact'] ) . '","kind":"post-type","isTopLevelLink":true} /-->',
		'<!-- wp:navigation-link {"label":"External","url":"https://wordpress.org","kind":"custom","opensInNewTab":true,"isTopLevelLink":true} /-->',
	)
);
$nav = rf_post(
	array(
		'post_type'    => 'wp_navigation',
		'post_title'   => 'Main Menu',
		'post_name'    => 'main-menu',
		'post_date'    => '2024-06-10 10:00:00',
		'post_content' => $nav_content,
	)
);
$wpdb->query( $wpdb->prepare( "UPDATE {$wpdb->posts} SET post_content = REPLACE(post_content, '__NAV__', %s) WHERE ID = %d", (string) $nav, $posts['blocks_dynamic'] ) );
clean_post_cache( $posts['blocks_dynamic'] );

$menu_id = wp_create_nav_menu( 'Classic Menu' );
if ( ! is_wp_error( $menu_id ) ) {
	$top = wp_update_nav_menu_item( $menu_id, 0, array( 'menu-item-title' => 'Home', 'menu-item-url' => rf_url( '/' ), 'menu-item-status' => 'publish', 'menu-item-type' => 'custom' ) );
	wp_update_nav_menu_item( $menu_id, 0, array( 'menu-item-object-id' => $pages['about'], 'menu-item-object' => 'page', 'menu-item-type' => 'post_type', 'menu-item-status' => 'publish' ) );
	wp_update_nav_menu_item( $menu_id, 0, array( 'menu-item-object-id' => $cat['news'], 'menu-item-object' => 'category', 'menu-item-type' => 'taxonomy', 'menu-item-status' => 'publish', 'menu-item-parent-id' => $top ) );
}

// ------------------------------------------------------------------------------------------------
// Templates, template parts and global styles (for each bundled block theme).
// ------------------------------------------------------------------------------------------------
$theme_root = get_theme_root();
foreach ( array( 'twentytwentyfive', 'twentytwentyfour', 'twentytwentythree' ) as $ti => $theme ) {
	$tdate  = sprintf( '2024-07-%02d 10:00:00', $ti + 1 );
	$footer = file_get_contents( "$theme_root/$theme/parts/footer.html" );
	$part   = rf_post(
		array(
			'post_type'    => 'wp_template_part',
			'post_title'   => 'Footer',
			'post_name'    => 'footer',
			'post_date'    => $tdate,
			'post_content' => "<!-- wp:paragraph {\"align\":\"center\"} -->\n<p class=\"has-text-align-center\">Customized footer ($theme) stored in wp_template_part.</p>\n<!-- /wp:paragraph -->\n\n" . $footer,
		)
	);
	wp_set_post_terms( $part, array( $theme ), 'wp_theme' );
	wp_set_post_terms( $part, array( 'footer' ), 'wp_template_part_area' );

	$single = file_get_contents( "$theme_root/$theme/templates/single.html" );
	$tpl    = rf_post(
		array(
			'post_type'    => 'wp_template',
			'post_title'   => 'Single Posts',
			'post_name'    => 'single',
			'post_excerpt' => 'Displays a single post on your website unless a custom template has been applied to that post or a dedicated template exists.',
			'post_date'    => $tdate,
			'post_content' => "<!-- wp:paragraph -->\n<p>Customized single template ($theme).</p>\n<!-- /wp:paragraph -->\n\n" . $single,
		)
	);
	wp_set_post_terms( $tpl, array( $theme ), 'wp_theme' );

	$custom = rf_post(
		array(
			'post_type'    => 'wp_template',
			'post_title'   => 'RF Landing',
			'post_name'    => 'wp-custom-template-rf-landing',
			'post_date'    => $tdate,
			'post_content' => "<!-- wp:template-part {\"slug\":\"header\",\"theme\":\"$theme\",\"tagName\":\"header\"} /-->\n\n<!-- wp:group {\"tagName\":\"main\",\"layout\":{\"type\":\"constrained\"}} -->\n<main class=\"wp-block-group\"><!-- wp:post-title {\"level\":1} /-->\n\n<!-- wp:post-content {\"layout\":{\"type\":\"constrained\"}} /--></main>\n<!-- /wp:group -->\n\n<!-- wp:template-part {\"slug\":\"footer\",\"theme\":\"$theme\",\"tagName\":\"footer\"} /-->",
			'meta'         => array( 'is_wp_suggestion' => '' ),
		)
	);
	wp_set_post_terms( $custom, array( $theme ), 'wp_theme' );

	// Global styles user customizations.
	$gs = WP_Theme_JSON_Resolver::get_user_data_from_wp_global_styles( wp_get_theme( $theme ), true );
	if ( ! empty( $gs['ID'] ) ) {
		$user_json = array(
			'version'                     => 3,
			'isGlobalStylesUserThemeJSON' => true,
			'settings'                    => array(
				'color' => array(
					'palette' => array(
						'custom' => array(
							array( 'slug' => 'rf-brand', 'color' => '#c0392b', 'name' => 'RF Brand' ),
						),
					),
				),
			),
			'styles'                      => array(
				'color'    => array( 'background' => '#fbfaf5' ),
				'elements' => array(
					'link'    => array( 'color' => array( 'text' => 'var(--wp--preset--color--custom-rf-brand)' ) ),
					'heading' => array( 'typography' => array( 'letterSpacing' => '-0.01em' ) ),
				),
				'blocks'   => array(
					'core/paragraph' => array( 'typography' => array( 'lineHeight' => '1.7' ) ),
					'core/quote'     => array( 'border' => array( 'left' => array( 'width' => '4px', 'style' => 'solid', 'color' => '#c0392b' ) ) ),
				),
				'css'      => '.rf-difftest-marker{outline:1px dotted #c0392b}',
			),
		);
		$wpdb->update(
			$wpdb->posts,
			array(
				'post_content'      => wp_json_encode( $user_json ),
				'post_date'         => $tdate,
				'post_date_gmt'     => get_gmt_from_date( $tdate ),
				'post_modified'     => $tdate,
				'post_modified_gmt' => get_gmt_from_date( $tdate ),
			),
			array( 'ID' => $gs['ID'] )
		);
		clean_post_cache( $gs['ID'] );
	}
}

// ------------------------------------------------------------------------------------------------
// Finish: pretty permalinks, deterministic modified dates, no transients.
// ------------------------------------------------------------------------------------------------
global $wp_rewrite;
$wp_rewrite->set_permalink_structure( '/%postname%/' );
flush_rewrite_rules( false );

$wpdb->query( "UPDATE {$wpdb->posts} SET post_modified = post_date, post_modified_gmt = post_date_gmt WHERE post_date_gmt <> '0000-00-00 00:00:00'" );
$wpdb->query( "UPDATE {$wpdb->posts} SET post_modified = post_date, post_modified_gmt = post_date WHERE post_date_gmt = '0000-00-00 00:00:00'" );
$wpdb->query( "DELETE FROM {$wpdb->options} WHERE option_name LIKE '\\_transient\\_%' OR option_name LIKE '\\_site\\_transient\\_%'" );
$wpdb->query( "DELETE FROM {$wpdb->postmeta} WHERE meta_key IN ('_edit_lock','_edit_last','_pingme','_encloseme')" );
$wpdb->query( "DELETE FROM {$wpdb->usermeta} WHERE meta_key = 'session_tokens'" );
update_option( 'cron', array( 'version' => 2 ) );
wp_cache_flush();

rf_log( sprintf( 'done: %d posts, %d users, %d comments', (int) $wpdb->get_var( "SELECT COUNT(*) FROM {$wpdb->posts}" ), (int) $wpdb->get_var( "SELECT COUNT(*) FROM {$wpdb->users}" ), (int) $wpdb->get_var( "SELECT COUNT(*) FROM {$wpdb->comments}" ) ) );
