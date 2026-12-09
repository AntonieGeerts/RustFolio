// Action sequences fired by the people/taxonomy API. Run as
// `WP_USER=1 wp-php - < people_hooks.php` (rolled back); output: people_hooks_expected.txt.
global $wpdb; $wpdb->query('START TRANSACTION');
require_once ABSPATH . 'wp-admin/includes/user.php';
$out = array(); $hooks = array(); $rec = false;
function o($k,$v){ global $out; $out[]=array($k,$v); }
$static = array('add_term_relationship','add_user_role','added_term_relationship','clean_comment_cache','clean_object_term_cache','clean_taxonomy_cache','clean_term_cache','clean_user_cache','comment_post','create_term','created_term','delete_comment','delete_term','delete_term_relationships','delete_term_taxonomy','deleted_comment','deleted_term_relationships','deleted_term_taxonomy','edit_comment','edit_term','edit_term_taxonomies','edit_term_taxonomy','edit_terms','edited_term','edited_term_taxonomies','edited_term_taxonomy','edited_terms','pre_delete_term','profile_update','remove_user_role','saved_term','set_object_terms','set_user_role','spam_comment','spammed_comment','split_shared_term','transition_comment_status','trash_comment','trashed_comment','unspam_comment','unspammed_comment','untrash_comment','untrashed_comment','update_term_count','user_register','wp_insert_comment','wp_set_comment_status','wp_set_password','wp_update_comment_count','wp_update_user','delete_user','deleted_user','wp_delete_user','comment_duplicate_trigger','wp_check_comment_disallowed_list','pre_comment_on_post','delete_postmeta','deleted_postmeta');
add_action('all', function() use ($static) {
	global $hooks, $rec; if (!$rec) return;
	$h = current_filter();
	if (in_array($h, $static, true) || preg_match('/^((add|added|update|updated|delete|deleted)_(user|term|comment)_meta|(create|created|edit|edited|delete|saved)_(category|post_tag)|comment_[a-z]+_to_[a-z]+|comment_(approved|unapproved|spam|trash)_comment)$/', $h)) {
		// 'all' also runs for filters: keep only names that are actions.
		if (!in_array($h, array('edit_term', 'edit_comment'), true) || !doing_filter('pre_'.$h)) $hooks[] = $h;
	}
});
function hk($label){ global $hooks, $rec; o($label, implode(',', $hooks)); $hooks = array(); }
$rec = true;
$cat = wp_insert_term('HookCat', 'category'); hk('insert_cat');
$tag = wp_insert_term('HookTag', 'post_tag', array('description'=>'d')); hk('insert_tag');
wp_update_term($cat['term_id'], 'category', array('name'=>'HookCat2')); hk('update_cat');
add_term_meta($cat['term_id'], 'k', 'v'); update_term_meta($cat['term_id'], 'k', 'v2'); delete_term_meta($cat['term_id'], 'k'); hk('term_meta');
wp_set_object_terms(1, array((int)$tag['term_id']), 'post_tag'); hk('set_terms');
wp_set_object_terms(1, array((int)$tag['term_id']), 'post_tag', true); hk('set_terms_again');
wp_remove_object_terms(1, array((int)$tag['term_id']), 'post_tag'); hk('remove_terms');
wp_set_object_terms(1, array((int)$tag['term_id']), 'post_tag'); hk('set_terms2');
wp_delete_term($cat['term_id'], 'category'); hk('delete_cat');
wp_delete_term($tag['term_id'], 'post_tag'); hk('delete_tag');
$uid = wp_insert_user(array('user_login'=>'hooky', 'user_pass'=>'x', 'user_email'=>'hooky@example.com', 'role'=>'author')); hk('insert_user');
wp_update_user(array('ID'=>$uid, 'display_name'=>'Hooky')); hk('update_user');
$u = new WP_User($uid); $u->add_role('editor'); hk('add_role');
$u->remove_role('author'); hk('remove_role');
$u->set_role('subscriber'); hk('set_role');
$u->add_cap('xcap'); hk('add_cap');
update_user_meta($uid, 'foo', 'bar'); update_user_meta($uid, 'foo', 'baz'); delete_user_meta($uid, 'foo'); hk('user_meta');
$cid = wp_insert_comment(array('comment_post_ID'=>1, 'comment_author'=>'H', 'comment_content'=>'hook', 'comment_approved'=>0, 'comment_date'=>'2024-01-01 00:00:00', 'comment_date_gmt'=>'2024-01-01 00:00:00')); hk('insert_comment');
wp_set_comment_status($cid, 'approve'); hk('approve');
wp_set_comment_status($cid, 'hold'); hk('hold');
wp_update_comment(array('comment_ID'=>$cid, 'comment_content'=>'hook2')); hk('update_comment');
wp_trash_comment($cid); hk('trash');
wp_untrash_comment($cid); hk('untrash');
wp_spam_comment($cid); hk('spam');
wp_unspam_comment($cid); hk('unspam');
add_comment_meta($cid, 'a', 'b'); hk('comment_meta');
wp_delete_comment($cid, true); hk('delete_comment');
$nid = wp_new_comment(array('comment_post_ID'=>1, 'comment_author'=>'N', 'comment_author_email'=>'n@example.com', 'comment_author_url'=>'', 'comment_content'=>'new hook', 'comment_type'=>'', 'comment_parent'=>0, 'user_id'=>0, 'comment_author_IP'=>'127.0.0.1', 'comment_agent'=>'UA', 'comment_date'=>'2024-02-01 10:00:00', 'comment_date_gmt'=>'2024-02-01 10:00:00')); hk('new_comment');
wp_new_comment(array('comment_post_ID'=>1, 'comment_author'=>'N', 'comment_author_email'=>'n@example.com', 'comment_author_url'=>'', 'comment_content'=>'new hook', 'comment_type'=>'', 'comment_parent'=>0, 'user_id'=>0, 'comment_author_IP'=>'127.0.0.1', 'comment_agent'=>'UA'), true); hk('dup_comment');
wp_delete_comment($nid); hk('delete_comment_soft');
wp_delete_user($uid, 1); hk('delete_user');
$rec = false;
$wpdb->query('ROLLBACK');
foreach ($out as $l) echo json_encode($l, JSON_UNESCAPED_SLASHES|JSON_UNESCAPED_UNICODE), "\n";
