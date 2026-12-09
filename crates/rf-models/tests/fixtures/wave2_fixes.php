<?php
// Oracle side of tests/wave2_fixes.rs: run as user 1 (`WP_USER=1`) against a scratch copy
// of wp_ref prepared by `setup()` in that test (`RF_WP_DB=<db> wp-php -`). Prints one JSON
// object; the Rust side builds the same keys.
require_once ABSPATH . 'wp-admin/includes/post.php';
register_post_type( 'chapter', array( 'public' => true, 'hierarchical' => true ) );
$o = array();
foreach ( array( 10, 13, 14, 17, 20, 21, 22, 24, 25, 26, 27, 28, 29 ) as $id ) {
	$o["permalink_$id"] = get_permalink( $id );
}
foreach ( array( "Intro\n<!--more-->\n\nRest", "Intro<!--more Read on-->Body", "A<!--noteaser--> <!--more-->B", "Just text  \n\n  ", "  one\ntwo  <!--more-->\n  three  \n" ) as $i => $s ) {
	$o["extended_$i"] = array_values( get_extended( $s ) );
}
$o['slug_empty'] = wp_unique_post_slug( '', 30, 'publish', 'post', 0 );
$o['slug_zero'] = wp_unique_post_slug( '0', 30, 'publish', 'post', 0 );
$o['slug_dup'] = wp_unique_post_slug( 'second-post', 30, 'publish', 'post', 0 );
$o['slug_page_dup'] = wp_unique_post_slug( 'front', 30, 'publish', 'page', 0 );
$o['slug_empty_title_post'] = get_post( 13 )->post_name;
$queries = array(
	'tax_children' => array( 'tax_query' => array( array( 'taxonomy' => 'category', 'field' => 'slug', 'terms' => 'news' ) ) ),
	'tax_no_children' => array( 'tax_query' => array( array( 'taxonomy' => 'category', 'field' => 'slug', 'terms' => 'news', 'include_children' => false ) ) ),
	'tax_or' => array( 'tax_query' => array( 'relation' => 'OR', array( 'taxonomy' => 'category', 'terms' => array( 3 ) ), array( 'taxonomy' => 'post_tag', 'field' => 'slug', 'terms' => 'featured' ) ) ),
	'tax_and' => array( 'tax_query' => array( 'relation' => 'AND', array( 'taxonomy' => 'category', 'field' => 'name', 'terms' => 'Local' ), array( 'taxonomy' => 'post_tag', 'field' => 'slug', 'terms' => 'featured', 'operator' => 'NOT IN' ) ) ),
	'tax_not_exists' => array( 'tax_query' => array( array( 'taxonomy' => 'post_tag', 'operator' => 'NOT EXISTS' ) ) ),
	'tax_exists' => array( 'tax_query' => array( array( 'taxonomy' => 'post_tag', 'operator' => 'EXISTS' ) ) ),
	'tax_op_and' => array( 'tax_query' => array( array( 'taxonomy' => 'category', 'terms' => array( 2, 3 ), 'operator' => 'AND', 'include_children' => false ) ) ),
	'tax_nested' => array( 'tax_query' => array( 'relation' => 'OR', array( 'taxonomy' => 'category', 'terms' => array( 1 ) ), array( 'relation' => 'AND', array( 'taxonomy' => 'category', 'terms' => array( 2 ), 'include_children' => false ), array( 'taxonomy' => 'post_tag', 'terms' => array( 'featured' ), 'field' => 'slug' ) ) ) ),
	'tag' => array( 'tag' => 'featured' ),
	'tag_id' => array( 'tag_id' => 4 ),
	'category' => array( 'category' => 2 ),
	'search' => array( 's' => 'hello' ),
	'search_phrase' => array( 's' => '"second post"' ),
	'search_exclude' => array( 's' => 'post -second' ),
	'search_exact' => array( 's' => 'Third', 'exact' => true ),
	'search_sentence' => array( 's' => 'apple pie', 'sentence' => true ),
	'search_title_only' => array( 's' => 'apple', 'search_columns' => array( 'post_title' ) ),
	'search_relevance' => array( 's' => 'apple pie' ),
	'search_stopwords' => array( 's' => 'the apple' ),
	'search_and_tax' => array( 's' => 'apple', 'tax_query' => array( array( 'taxonomy' => 'post_tag', 'field' => 'slug', 'terms' => 'featured' ) ) ),
);
foreach ( $queries as $k => $q ) {
	$o["q_$k"] = get_posts( $q + array( 'fields' => 'ids', 'posts_per_page' => -1 ) );
}
$o['user_1'] = json_decode( json_encode( get_userdata( 1 ) ), true );
$o['user_2'] = json_decode( json_encode( get_userdata( 2 ) ), true );
$o['user_0'] = json_decode( json_encode( new WP_User( 0 ) ), true );
$o['member_1'] = is_user_member_of_blog( 1 );
$o['member_99'] = is_user_member_of_blog( 99 );
add_filter( 'gettext', function ( $t ) { return "[$t]"; } );
add_filter( 'gettext_with_context', function ( $t, $x, $c ) { return "[$t|$c]"; }, 10, 3 );
$o['statuses'] = get_post_statuses();
$o['page_statuses'] = get_page_statuses();
$o['formats'] = get_post_format_strings();
$o['format_aside'] = get_post_format_string( 'aside' );
$o['format_bogus'] = get_post_format_string( 'bogus' );
$o['role_editor'] = translate_user_role( 'Editor' );
$o['role_ctx'] = translate_user_role( 'Shop manager|User role' );
$o['format_term'] = get_term_by( 'slug', 'post-format-aside', 'post_format' )->name;
remove_all_filters( 'gettext' );
remove_all_filters( 'gettext_with_context' );
$o['resize'] = array(
	image_resize_dimensions( 1200, 800, 300, 300, true ),
	image_resize_dimensions( 1200, 800, 300, 0, false ),
	image_resize_dimensions( 100, 100, 300, 300, true ),
	image_resize_dimensions( 1200, 800, 300, 300, array( 'left', 'top' ) ),
	image_resize_dimensions( 800, 1200, 400, 300, array( 'right', 'bottom' ) ),
	image_resize_dimensions( 1200, 800, 1200, 800, false ),
	image_resize_dimensions( 1200, 800, 0, 400, false ),
);
$GLOBALS['content_width'] = 500;
add_image_size( 'wide', 900, 600 );
$o['constrain'] = array(
	image_constrain_size_for_editor( 2000, 1000, 'large', 'display' ),
	image_constrain_size_for_editor( 2000, 1000, 'medium_large', 'display' ),
	image_constrain_size_for_editor( 2000, 1000, 'wide', 'edit' ),
	image_constrain_size_for_editor( 2000, 1000, 'wide', 'display' ),
	image_constrain_size_for_editor( 2000, 1000, 'medium', 'edit' ),
	image_constrain_size_for_editor( 2000, 1000, 'large', 'edit' ),
);
$o['original_path_14'] = wp_get_original_image_path( 14 );
$o['original_path_17'] = wp_get_original_image_path( 17 );
foreach ( array( 1, 5, 6, 7 ) as $cid ) {
	$c = get_comment( $cid );
	$o["comment_$cid"] = array(
		'author' => get_comment_author( $c ),
		'author_url' => get_comment_author_url( $c ),
		'author_link' => get_comment_author_link( $c ),
		'excerpt' => get_comment_excerpt( $c ),
		'class' => get_comment_class( 'extra', $c, $c->comment_post_ID ),
		'type' => get_comment_type( $c ),
		'link' => get_comment_link( $c ),
	);
}
$o['comment_class_str'] = comment_class( 'a  b', 7, 10, false );
$o['comment_link_page'] = get_comment_link( 7, array( 'page' => 2 ) );
$t = get_term( 2, 'category', OBJECT, 'display' );
$o['term_display_filter'] = $t->filter;
$t2 = get_term( $t, '', OBJECT, 'raw' );
$o['term_from_object'] = array( $t2->filter, $t2->name, $t2->slug );
foreach ( array( "O'Reilly", 'back\\slash', 'quote"d' ) as $i => $name ) {
	$r = wp_insert_term( wp_slash( $name ), 'post_tag' );
	$term = get_term( $r['term_id'], 'post_tag' );
	$o["term_insert_$i"] = array( $term->name, $term->slug );
	wp_update_term( $r['term_id'], 'post_tag', wp_slash( array( 'name' => $name . ' 2', 'description' => "d\\e'f" ) ) );
	$term = get_term( $r['term_id'], 'post_tag' );
	$o["term_update_$i"] = array( $term->name, $term->slug, $term->description );
	wp_delete_term( $r['term_id'], 'post_tag' );
}
$o['bookmark'] = json_decode( json_encode( get_bookmark( 1 ) ), true );
remove_all_filters( 'link_name' );
add_filter( 'link_name', function ( $v, $id, $c ) { return "$v|$id|$c"; }, 10, 3 );
$o['bookmark_display_name'] = get_bookmark_field( 'link_name', 1, 'display' );
$o['bookmark_missing'] = get_bookmark( 99 );
$o['post_lock_10'] = wp_check_post_lock( 10 );
$o['post_lock_20'] = wp_check_post_lock( 20 );
$o['post_lock_11'] = wp_check_post_lock( 11 );
$o['template_20'] = get_page_template_slug( 20 );
$o['template_10'] = get_page_template_slug( 10 );
$o['template_999'] = get_page_template_slug( 999 );
add_filter( 'default_title', function () { return 'Default T'; } );
add_filter( 'default_content', function ( $c, $p ) { return 'C:' . $p->post_type . ':' . $p->post_status; }, 10, 2 );
$d = get_default_post_to_edit( 'post', false );
$o['default_post'] = array();
foreach ( array( 'ID', 'post_title', 'post_content', 'post_excerpt', 'post_name', 'post_status', 'post_type', 'comment_status', 'ping_status', 'post_pingback', 'post_category', 'page_template', 'post_parent', 'menu_order', 'post_password', 'filter' ) as $f ) {
	$o['default_post'][ $f ] = isset( $d->$f ) ? $d->$f : null;
}
$d = get_default_post_to_edit( 'page', false );
$o['default_page'] = array( $d->comment_status, $d->ping_status, $d->post_content );
$o['lazy_has'] = (bool) has_filter( 'get_term_metadata', array( wp_metadata_lazyloader(), 'lazyload_meta_callback' ) );
wp_queue_posts_for_term_meta_lazyload( array( get_post( 10 ) ) );
$o['lazy_has_cold'] = (bool) has_filter( 'get_term_metadata', array( wp_metadata_lazyloader(), 'lazyload_meta_callback' ) );
update_object_term_cache( array( 10 ), 'post' );
wp_queue_posts_for_term_meta_lazyload( array( get_post( 10 ) ) );
$o['lazy_has_after'] = (bool) has_filter( 'get_term_metadata', array( wp_metadata_lazyloader(), 'lazyload_meta_callback' ) );
wp_metadata_lazyloader()->reset_queue( 'term' );
$o['lazy_has_reset'] = (bool) has_filter( 'get_term_metadata', array( wp_metadata_lazyloader(), 'lazyload_meta_callback' ) );
$GLOBALS['fired'] = array();
add_action( 'xmlrpc_publish_post', function ( $id ) { $GLOBALS['fired'][] = $id; } );
_publish_post_hook( 11 );
$o['publish_hook_plain'] = $GLOBALS['fired'];
define( 'XMLRPC_REQUEST', true );
_publish_post_hook( 12 );
$o['publish_hook_xmlrpc'] = $GLOBALS['fired'];
$o['publish_hook_meta'] = array( get_post_meta( 12, '_encloseme', true ), get_post_meta( 12, '_pingme', true ), (bool) wp_next_scheduled( 'do_pings' ) );
$o['permalink_23'] = get_permalink( 23 );
wp_set_current_user( 0 );
$o['permalink_23_anon'] = get_permalink( 23 );
$o['force_plain_23_anon'] = wp_force_plain_post_permalink( 23 );
wp_set_current_user( 1 );
$o['force_plain_23'] = wp_force_plain_post_permalink( 23 );
$o['labels_post'] = get_post_type_object( 'post' )->labels;
$o['labels_chapter'] = get_post_type_object( 'chapter' )->labels;
$o['rewrite_chapter'] = get_post_type_object( 'chapter' )->rewrite;
$o['rewrite_page'] = get_post_type_object( 'page' )->rewrite;
$rev = _wp_put_post_revision( array( 'ID' => 10, 'post_title' => 'T2', 'post_content' => 'C2', 'post_excerpt' => '', 'post_author' => 2 ) );
$r = get_post( $rev );
$o['put_revision'] = array( $r->post_title, $r->post_content, $r->post_name, $r->post_type, $r->post_status, $r->post_parent, $r->post_author, $r->guid );
$o['put_revision_bad'] = _wp_put_post_revision( array( 'post_title' => 'x' ) )->get_error_code();
$o['put_revision_rev'] = _wp_put_post_revision( array( 'ID' => 24, 'post_type' => 'revision' ) )->get_error_code();
echo json_encode( $o );
