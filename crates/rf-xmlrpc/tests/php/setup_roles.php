<?php
// Deterministic fixture for tests/roles.rs, run (through wp-php with RF_WP_DB) on both the
// Rust and the PHP copy of wp_ref so ids and content are identical.
$users = array(
	array( 'editor_u', 'editor' ),
	array( 'author_u', 'author' ),
	array( 'contrib_u', 'contributor' ),
	array( 'sub_u', 'subscriber' ),
);
foreach ( $users as $u ) {
	wp_insert_user(
		array(
			'user_login'      => $u[0],
			'user_pass'       => 'pass',
			'role'            => $u[1],
			'user_email'      => $u[0] . '@example.com',
			'user_registered' => '2024-01-01 00:00:00',
			'display_name'    => ucfirst( $u[0] ),
			'first_name'      => 'F' . $u[0],
			'last_name'       => 'L' . $u[0],
			'nickname'        => 'N' . $u[0],
			'description'     => 'Bio of ' . $u[0],
			'user_url'        => 'http://example.com/' . $u[0],
		)
	);
}
$p5 = wp_insert_post( array( 'post_title' => 'Author draft', 'post_content' => 'draft body', 'post_status' => 'draft', 'post_author' => 3, 'post_date' => '2024-02-01 10:00:00', 'post_name' => 'author-draft' ) );
$p6 = wp_insert_post( array( 'post_title' => 'Author pub', 'post_content' => "pub body\n\n<!--more-->\n\nrest & more", 'post_status' => 'publish', 'post_author' => 3, 'post_date' => '2024-02-02 10:00:00', 'tags_input' => array( 'alpha', 'beta' ), 'post_category' => array( 1 ) ) );
add_post_meta( $p6, 'color', 'red' );
add_post_meta( $p6, '_hidden', 'x' );
add_post_meta( $p6, 'enclosure', "http://example.invalid/a.mp3\n123\naudio/mpeg\n" );
$p7 = wp_insert_post( array( 'post_title' => 'Future', 'post_status' => 'future', 'post_author' => 2, 'post_date' => '2030-01-01 00:00:00' ) );
$p8 = wp_insert_post( array( 'post_title' => 'Private', 'post_status' => 'private', 'post_author' => 1, 'post_date' => '2024-03-01 00:00:00' ) );
$p9 = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'Child page', 'post_parent' => 2, 'post_status' => 'publish', 'post_author' => 2, 'menu_order' => 3, 'post_date' => '2024-03-02 00:00:00', 'post_password' => 'secret', 'comment_status' => 'closed' ) );
add_post_meta( $p9, '_wp_page_template', 'page-no-title' );
$p10 = wp_insert_post( array( 'post_title' => 'Contrib pending', 'post_status' => 'pending', 'post_author' => 4, 'post_date' => '2024-03-03 00:00:00' ) );
set_post_format( $p6, 'aside' );
stick_post( $p6 );
wp_insert_comment( array( 'comment_post_ID' => $p6, 'comment_author' => 'Bob', 'comment_author_email' => 'bob@example.com', 'comment_author_url' => 'http://bob.example', 'comment_content' => 'Hold me', 'comment_approved' => 0, 'comment_date' => '2024-02-03 00:00:00', 'comment_date_gmt' => '2024-02-03 00:00:00' ) );
wp_insert_comment( array( 'comment_post_ID' => $p6, 'comment_author' => 'Spammer', 'comment_content' => 'Buy', 'comment_approved' => 'spam', 'comment_date' => '2024-02-04 00:00:00', 'comment_date_gmt' => '2024-02-04 00:00:00' ) );
wp_insert_comment( array( 'comment_post_ID' => $p6, 'comment_author' => 'Other blog', 'comment_author_url' => 'http://other.example/post', 'comment_content' => '[...] ping [...]', 'comment_type' => 'pingback', 'comment_approved' => 1, 'comment_date' => '2024-02-05 00:00:00', 'comment_date_gmt' => '2024-02-05 00:00:00' ) );
wp_insert_comment( array( 'comment_post_ID' => $p6, 'comment_author' => 'TB blog', 'comment_author_url' => 'http://tb.example/post', 'comment_content' => '<strong>TB</strong> excerpt', 'comment_type' => 'trackback', 'comment_approved' => 1, 'comment_author_IP' => '10.0.0.1', 'comment_date' => '2024-02-06 00:00:00', 'comment_date_gmt' => '2024-02-06 00:00:00' ) );
wp_insert_comment( array( 'comment_post_ID' => $p6, 'comment_parent' => 3, 'user_id' => 2, 'comment_author' => 'Editor_u', 'comment_content' => 'Reply', 'comment_approved' => 1, 'comment_date' => '2024-02-07 00:00:00', 'comment_date_gmt' => '2024-02-07 00:00:00' ) );
$t = wp_insert_term( 'Child cat', 'category', array( 'parent' => 1, 'description' => 'A <b>child</b> desc', 'slug' => 'child-cat' ) );
add_term_meta( $t['term_id'], 'tm', 'v' );
wp_insert_term( 'Zeta', 'post_tag', array( 'description' => 'Z' ) );
wp_set_post_terms( $p5, array( $t['term_id'] ), 'category' );
echo 'ok';
