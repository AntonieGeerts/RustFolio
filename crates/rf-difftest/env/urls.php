<?php
/**
 * Prints the permalinks of every object of the comparison site, one request per line, in the
 * rf-difftest URL-file format:  [@anon|@admin|@both] [METHOD] <path> [body]
 * Run with: rf-cmp.sh urls  (PHP WordPress computes the links, so pretty permalinks are exact).
 */
$home  = home_url();
$lines = array();
$add   = function ( $url, $auth = '' ) use ( &$lines, $home ) {
	if ( ! is_string( $url ) || '' === $url ) {
		return;
	}
	if ( str_starts_with( $url, $home ) ) {
		$url = substr( $url, strlen( $home ) );
	}
	if ( '' === $url ) {
		$url = '/';
	}
	$line = ( $auth ? "$auth " : '' ) . $url;
	$lines[ $line ] = true;
};

$add( '/' );
$add( '/', '@admin' );
$posts = get_posts( array( 'post_type' => 'any', 'post_status' => array( 'publish', 'private', 'future', 'draft', 'pending', 'inherit' ), 'numberposts' => -1, 'orderby' => 'ID', 'order' => 'ASC' ) );
foreach ( $posts as $p ) {
	$auth = in_array( $p->post_status, array( 'publish', 'inherit' ), true ) ? '' : '@both';
	$add( get_permalink( $p ), $auth );
	if ( 'publish' === $p->post_status && in_array( $p->post_type, array( 'post', 'page' ), true ) ) {
		$add( get_post_comments_feed_link( $p->ID ) );
		$add( get_post_embed_url( $p ) );
		$pages = substr_count( $p->post_content, '<!--nextpage-->' );
		for ( $i = 2; $i <= $pages + 1; $i++ ) {
			$add( add_query_arg( array(), trailingslashit( get_permalink( $p ) ) . user_trailingslashit( (string) $i, 'single_paged' ) ) );
		}
		$cpages = get_comment_pages_count( get_comments( array( 'post_id' => $p->ID, 'status' => 'approve', 'type' => 'comment' ) ) );
		$GLOBALS['post'] = $p;
		for ( $i = 1; $i <= $cpages; $i++ ) {
			$add( strtok( get_comments_pagenum_link( $i, 0 ), '#' ) );
		}
	}
	if ( in_array( $p->post_status, array( 'draft', 'pending', 'future', 'private' ), true ) ) {
		$add( get_preview_post_link( $p ), '@admin' );
	}
}
foreach ( get_terms( array( 'taxonomy' => array( 'category', 'post_tag', 'post_format' ), 'hide_empty' => false ) ) as $t ) {
	$link = get_term_link( $t );
	$add( $link );
	$add( get_term_feed_link( $t->term_id, $t->taxonomy ) );
	$n = (int) ceil( $t->count / max( 1, (int) get_option( 'posts_per_page' ) ) );
	for ( $i = 2; $i <= $n; $i++ ) {
		$add( trailingslashit( $link ) . user_trailingslashit( "page/$i", 'paged' ) );
	}
}
foreach ( get_users() as $u ) {
	$add( get_author_posts_url( $u->ID ) );
	$add( get_author_feed_link( $u->ID ) );
}
global $wpdb;
foreach ( $wpdb->get_results( "SELECT DISTINCT YEAR(post_date) y, MONTH(post_date) m, DAYOFMONTH(post_date) d FROM {$wpdb->posts} WHERE post_type='post' AND post_status='publish' ORDER BY 1,2,3" ) as $r ) {
	$add( get_year_link( $r->y ) );
	$add( get_month_link( $r->y, $r->m ) );
	$add( get_day_link( $r->y, $r->m, $r->d ) );
}
$total = (int) wp_count_posts()->publish;
for ( $i = 2; $i <= (int) ceil( $total / max( 1, (int) get_option( 'posts_per_page' ) ) ) + 1; $i++ ) {
	$add( get_pagenum_link( $i, false ) );
}
$add( get_search_link( 'lorem' ) );
$add( get_search_link( 'nothing-matches-this' ) );
$add( add_query_arg( 's', 'rust', home_url( '/' ) ) );
$add( get_search_feed_link( 'lorem' ) );
foreach ( array( 'rss2', 'atom', 'rdf', 'rss' ) as $f ) {
	$add( get_feed_link( $f ) );
	$add( get_feed_link( 'comments_' . $f ) );
}
ksort( $lines, SORT_STRING );
echo implode( "\n", array_keys( $lines ) ), "\n";
