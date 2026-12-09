<?php
/**
 * gen-content.php — deterministic benchmark content for rf_bench_php (runs inside PHP WordPress 7.1.5,
 * loaded by scripts/setup.sh through php_in_bench). The database is then cloned to rf_bench_rs, so both
 * sides serve byte-identical data.
 *
 * Determinism: own PRNG (xorshift32, seeded by BENCH_SEED; WordPress' own randomness is not used for
 * content), fixed dates, fixed password hash. Running it twice on a fresh copy of wp_ref gives the same
 * rows except for values WordPress generates itself (session tokens are not created here).
 *
 * Prints a JSON object of "fixtures" (IDs/slugs the endpoint list refers to) on stdout.
 */

$cfg = array(
	'seed'       => (int) ( getenv( 'BENCH_SEED' ) ?: 20261208 ),
	'posts'      => (int) ( getenv( 'BENCH_POSTS' ) ?: 400 ),
	'pages'      => (int) ( getenv( 'BENCH_PAGES' ) ?: 40 ),
	'comments'   => (int) ( getenv( 'BENCH_COMMENTS' ) ?: 2000 ),
	'categories' => (int) ( getenv( 'BENCH_CATEGORIES' ) ?: 25 ),
	'tags'       => (int) ( getenv( 'BENCH_TAGS' ) ?: 150 ),
	'users'      => (int) ( getenv( 'BENCH_USERS' ) ?: 25 ),
);

// --- deterministic PRNG -------------------------------------------------------------------------
$GLOBALS['bench_rng'] = ( $cfg['seed'] & 0xffffffff ) ?: 1;
function brand( $min, $max ) {
	$x  = $GLOBALS['bench_rng'];
	$x ^= ( $x << 13 ) & 0xffffffff;
	$x ^= ( $x >> 17 );
	$x ^= ( $x << 5 ) & 0xffffffff;
	$GLOBALS['bench_rng'] = $x & 0xffffffff;
	return $min + ( $GLOBALS['bench_rng'] % ( $max - $min + 1 ) );
}
function bpick( array $a ) { return $a[ brand( 0, count( $a ) - 1 ) ]; }

$words = explode( ' ', 'lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore magna aliqua enim ad minim veniam quis nostrud exercitation ullamco laboris nisi aliquip ex ea commodo consequat duis aute irure in reprehenderit voluptate velit esse cillum fugiat nulla pariatur excepteur sint occaecat cupidatat non proident sunt culpa qui officia deserunt mollit anim id est laborum rust performance memory safety server request response database query cache template theme block editor plugin release garden coffee mountain river window journey morning evening library history science music kitchen travel review' );
function bwords( $n ) {
	global $words;
	$out = array();
	for ( $i = 0; $i < $n; $i++ ) { $out[] = bpick( $words ); }
	return implode( ' ', $out );
}
function bsentence() { return ucfirst( bwords( brand( 6, 18 ) ) ) . '.'; }
function bparagraph() {
	$s = array();
	for ( $i = brand( 2, 6 ); $i > 0; $i-- ) { $s[] = bsentence(); }
	return implode( ' ', $s );
}
function btitle() { return ucwords( bwords( brand( 2, 7 ) ) ); }
/** Block-editor content: paragraphs, headings, lists, a quote — like a typical post. */
function bcontent() {
	$blocks = array();
	for ( $i = brand( 3, 10 ); $i > 0; $i-- ) {
		$r = brand( 1, 10 );
		if ( $r === 1 ) {
			$blocks[] = "<!-- wp:heading -->\n<h2 class=\"wp-block-heading\">" . btitle() . "</h2>\n<!-- /wp:heading -->";
		} elseif ( $r === 2 ) {
			$li = '';
			for ( $j = brand( 2, 5 ); $j > 0; $j-- ) {
				$li .= "<!-- wp:list-item -->\n<li>" . ucfirst( bwords( brand( 3, 8 ) ) ) . "</li>\n<!-- /wp:list-item -->\n";
			}
			$blocks[] = "<!-- wp:list -->\n<ul class=\"wp-block-list\">" . $li . "</ul>\n<!-- /wp:list -->";
		} elseif ( $r === 3 ) {
			$blocks[] = "<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\"><!-- wp:paragraph -->\n<p>" . bsentence() . "</p>\n<!-- /wp:paragraph --></blockquote>\n<!-- /wp:quote -->";
		} else {
			$blocks[] = "<!-- wp:paragraph -->\n<p>" . bparagraph() . "</p>\n<!-- /wp:paragraph -->";
		}
	}
	return implode( "\n\n", $blocks );
}
function bdate( $from_ts, $to_ts ) { return gmdate( 'Y-m-d H:i:s', brand( $from_ts, $to_ts ) ); }

global $wpdb, $wp_rewrite;
wp_defer_term_counting( true );
wp_defer_comment_counting( true );
wp_suspend_cache_invalidation( true );
remove_all_actions( 'do_pings' );
remove_all_actions( 'publish_post' );
remove_all_actions( 'transition_post_status' ); // no pings/enclosures/mails; we fix counts at the end
add_filter( 'pre_wp_mail', '__return_false' );

// Fixed bcrypt hash of "password" (WordPress 7 `$wp$` format) for every generated user.
const BENCH_PASS_HASH = '$wp$2y$10$/2WuY/N0hZHrW4xfAJDmHOz/1gbavqmfLqySPpGM64kLuvlDyiF.K';

update_option( 'blogname', 'RustFolio Benchmark' );
update_option( 'blogdescription', 'Identical content on PHP WordPress and RustFolio' );
update_option( 'posts_per_page', 10 );
update_option( 'comments_per_page', 50 );
update_option( 'thread_comments', 1 );

// --- users ----------------------------------------------------------------------------------------
$roles  = array( 'editor', 'author', 'author', 'contributor', 'subscriber' );
$authors = array( 1 );
for ( $i = 1; $i <= $cfg['users']; $i++ ) {
	$role = $roles[ ( $i - 1 ) % count( $roles ) ];
	$id   = wp_insert_user( array(
		'user_login'      => sprintf( 'bench_user_%02d', $i ),
		'user_pass'       => 'password',
		'user_email'      => sprintf( 'bench_user_%02d@example.org', $i ),
		'display_name'    => ucwords( bwords( 2 ) ),
		'first_name'      => ucfirst( bpick( $words ) ),
		'last_name'       => ucfirst( bpick( $words ) ),
		'description'     => bsentence(),
		'role'            => $role,
		'user_registered' => bdate( 1640995200, 1672531199 ),
	) );
	if ( is_wp_error( $id ) ) { fwrite( STDERR, $id->get_error_message() . "\n" ); exit( 1 ); }
	$wpdb->update( $wpdb->users, array( 'user_pass' => BENCH_PASS_HASH ), array( 'ID' => $id ) );
	if ( in_array( $role, array( 'editor', 'author' ), true ) ) { $authors[] = $id; }
}

// --- terms ----------------------------------------------------------------------------------------
$cats = array( 1 ); // Uncategorized
for ( $i = 1; $i <= $cfg['categories']; $i++ ) {
	$parent = ( $i > 5 && $i % 3 === 0 ) ? $cats[ brand( 1, count( $cats ) - 1 ) ] : 0;
	$t      = wp_insert_term( sprintf( '%s %02d', ucwords( bwords( brand( 1, 2 ) ) ), $i ), 'category', array(
		'description' => bsentence(),
		'parent'      => $parent,
	) );
	$cats[] = $t['term_id'];
}
$tags = array();
for ( $i = 1; $i <= $cfg['tags']; $i++ ) {
	$t      = wp_insert_term( sprintf( '%s-%03d', bpick( $words ), $i ), 'post_tag' );
	$tags[] = $t['term_id'];
}

// --- posts ----------------------------------------------------------------------------------------
$from = 1640995200; // 2022-01-01
$to   = 1767225599; // 2025-12-31
$posts = array();
for ( $i = 1; $i <= $cfg['posts']; $i++ ) {
	$date   = bdate( $from, $to );
	$status = ( $i % 50 === 0 ) ? 'draft' : 'publish';
	$pc     = array();
	for ( $j = brand( 1, 3 ); $j > 0; $j-- ) { $pc[] = bpick( $cats ); }
	$pt = array();
	for ( $j = brand( 0, 6 ); $j > 0; $j-- ) { $pt[] = (int) bpick( $tags ); }
	$id = wp_insert_post( array(
		'post_title'    => btitle(),
		'post_content'  => bcontent(),
		'post_excerpt'  => brand( 1, 4 ) === 1 ? bsentence() : '',
		'post_status'   => $status,
		'post_author'   => bpick( $authors ),
		'post_date'     => $date,
		'post_date_gmt' => $date,
		'post_category' => array_values( array_unique( $pc ) ),
		'tags_input'    => array_values( array_unique( $pt ) ),
		'meta_input'    => array( 'bench_rating' => brand( 1, 5 ), 'bench_source' => bpick( $words ) ),
		'comment_status' => 'open',
	), true );
	if ( is_wp_error( $id ) ) { fwrite( STDERR, $id->get_error_message() . "\n" ); exit( 1 ); }
	if ( 'publish' === $status ) { $posts[] = array( $id, strtotime( $date ) ); }
}
update_option( 'sticky_posts', array( $posts[3][0], $posts[17][0], $posts[42][0] ) );

// --- pages ----------------------------------------------------------------------------------------
$pages = array();
for ( $i = 1; $i <= $cfg['pages']; $i++ ) {
	$parent  = ( $i > 4 && $i % 4 === 0 ) ? bpick( $pages ) : 0;
	$date    = bdate( $from, $to );
	$pages[] = wp_insert_post( array(
		'post_type'     => 'page',
		'post_title'    => btitle(),
		'post_content'  => bcontent(),
		'post_status'   => 'publish',
		'post_author'   => 1,
		'post_parent'   => $parent,
		'menu_order'    => $i,
		'post_date'     => $date,
		'post_date_gmt' => $date,
	) );
}

// --- comments (skewed: a few busy posts, a long tail) ------------------------------------------------
$by_post = array();
$users   = get_users( array( 'fields' => array( 'ID', 'display_name', 'user_email' ), 'orderby' => 'ID' ) );
$n_posts = count( $posts );
for ( $i = 1; $i <= $cfg['comments']; $i++ ) {
	$k        = (int) floor( $n_posts * pow( brand( 0, 10000 ) / 10000, 2.5 ) );
	$k        = min( $k, $n_posts - 1 );
	list( $pid, $pts ) = $posts[ $k ];
	$parent   = ( ! empty( $by_post[ $pid ] ) && brand( 1, 10 ) <= 3 ) ? bpick( $by_post[ $pid ] ) : 0;
	$r        = brand( 1, 100 );
	$approved = $r <= 90 ? '1' : ( $r <= 96 ? '0' : 'spam' );
	$u        = brand( 1, 4 ) === 1 ? bpick( $users ) : null;
	$date     = bdate( $pts, $pts + 86400 * 200 );
	$cid      = wp_insert_comment( array(
		'comment_post_ID'      => $pid,
		'comment_parent'       => $parent,
		'comment_author'       => $u ? $u->display_name : ucwords( bwords( 2 ) ),
		'comment_author_email' => $u ? $u->user_email : sprintf( 'guest%04d@example.net', $i ),
		'comment_author_url'   => brand( 1, 3 ) === 1 ? sprintf( 'https://example.com/~guest%d', $i ) : '',
		'comment_author_IP'    => sprintf( '192.0.2.%d', brand( 1, 254 ) ),
		'comment_agent'        => 'Mozilla/5.0 (X11; Linux x86_64) Benchmark',
		'comment_content'      => bparagraph(),
		'comment_approved'     => $approved,
		'comment_date'         => $date,
		'comment_date_gmt'     => $date,
		'user_id'              => $u ? $u->ID : 0,
	) );
	if ( '1' === $approved ) { $by_post[ $pid ][] = $cid; }
}

// --- counts, permalinks ---------------------------------------------------------------------------
wp_suspend_cache_invalidation( false );
wp_defer_term_counting( false );
wp_defer_comment_counting( false );
foreach ( array( 'category', 'post_tag' ) as $tax ) {
	$ids = get_terms( array( 'taxonomy' => $tax, 'hide_empty' => false, 'fields' => 'tt_ids' ) );
	wp_update_term_count_now( $ids, $tax );
}
foreach ( $posts as $p ) { wp_update_comment_count_now( $p[0] ); }
// permalink_structure was set by setup.sh in an earlier process (taxonomies register their permastructs
// at boot only when pretty permalinks are on); the rewrite rules are flushed in a later process.
delete_option( '_transient_doing_cron' );
wp_cache_flush();

// --- fixtures: a "typical" post (median comment count among commented posts), slugs for archives ----
$counts = array();
foreach ( $posts as $p ) { $counts[ $p[0] ] = (int) get_comments_number( $p[0] ); }
$commented = array_filter( $counts );
asort( $commented );
$ids      = array_keys( $commented );
$post_id  = $ids[ (int) floor( count( $ids ) / 2 ) ];
$post     = get_post( $post_id );
$cat      = get_term( $cats[5], 'category' );
$tag      = get_term( $tags[7], 'post_tag' );
$page     = get_post( $pages[7] );
echo json_encode( array(
	'post_id'        => $post_id,
	'post_slug'      => $post->post_name,
	'post_comments'  => $counts[ $post_id ],
	'post_path'      => wp_make_link_relative( get_permalink( $post_id ) ),
	'page_id'        => $page->ID,
	'page_path'      => wp_make_link_relative( get_permalink( $page ) ),
	'cat_id'         => $cat->term_id,
	'cat_slug'       => $cat->slug,
	'cat_path'       => wp_make_link_relative( get_term_link( $cat ) ),
	'tag_slug'       => $tag->slug,
	'tag_path'       => wp_make_link_relative( get_term_link( $tag ) ),
	'author_path'    => wp_make_link_relative( get_author_posts_url( $authors[1] ) ),
	'year'           => gmdate( 'Y', $posts[10][1] ),
	'search'         => 'rust',
	'counts'         => array(
		'posts'      => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->posts WHERE post_type='post' AND post_status='publish'" ),
		'pages'      => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->posts WHERE post_type='page' AND post_status='publish'" ),
		'comments'   => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->comments" ),
		'terms'      => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->terms" ),
		'users'      => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->users" ),
		'postmeta'   => (int) $wpdb->get_var( "SELECT COUNT(*) FROM $wpdb->postmeta" ),
	),
), JSON_UNESCAPED_SLASHES ) . "\n";
