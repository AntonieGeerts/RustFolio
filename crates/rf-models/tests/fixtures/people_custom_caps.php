// map_meta_cap()/user_can() with a custom post type and taxonomy. Run as
// `wp-php - < people_custom_caps.php` (rolled back); output: people_custom_caps_expected.txt.
global $wpdb; $wpdb->query('START TRANSACTION');
register_post_type('book', array('public'=>true, 'capability_type'=>array('book','books'), 'map_meta_cap'=>true, 'supports'=>array('title','author')));
register_post_type('memo', array('public'=>false, 'capability_type'=>'memo', 'map_meta_cap'=>false));
register_taxonomy('genre', 'book', array('hierarchical'=>true, 'capabilities'=>array('manage_terms'=>'manage_genres', 'edit_terms'=>'edit_genres', 'delete_terms'=>'delete_genres', 'assign_terms'=>'assign_genres'), 'default_term'=>array('name'=>'Fiction', 'slug'=>'fiction')));
register_taxonomy('topic', 'memo', array());
$out = array();
$ed = wp_insert_user(array('user_login'=>'bookie', 'user_pass'=>'x', 'role'=>'author'));
$u = new WP_User($ed); foreach (array('edit_books','edit_published_books','publish_books','read_private_books','manage_genres','assign_genres','edit_memo','read') as $c) $u->add_cap($c);
$other = wp_insert_user(array('user_login'=>'other', 'user_pass'=>'x', 'role'=>'editor'));
$b1 = wp_insert_post(array('post_type'=>'book','post_title'=>'B1','post_status'=>'publish','post_author'=>$ed));
$b2 = wp_insert_post(array('post_type'=>'book','post_title'=>'B2','post_status'=>'private','post_author'=>$other));
$b3 = wp_insert_post(array('post_type'=>'book','post_title'=>'B3','post_status'=>'draft','post_author'=>$other));
$m1 = wp_insert_post(array('post_type'=>'memo','post_title'=>'M1','post_status'=>'publish','post_author'=>$ed));
$fic = (int) get_option('default_term_genre');
$g = wp_insert_term('Sci', 'genre'); $g = $g['term_id'];
$t = wp_insert_term('T', 'topic'); $t = $t['term_id'];
$out[] = array('default_term', get_term($fic)->name, get_term($fic)->slug);
$out[] = array('tax', get_taxonomy('genre')->cap, get_taxonomy('topic')->cap);
$out[] = array('pt_cap', get_post_type_object('book')->cap, get_post_type_object('memo')->cap);
$L = array($b1=>'b1', $b2=>'b2', $b3=>'b3', $m1=>'m1', $g=>'g', $fic=>'fic', $t=>'t');
foreach (array(array('bookie',$ed),array('other',$other),array('admin',1)) as $who) {
	foreach (array(array('edit_post',$b1),array('edit_post',$b2),array('edit_post',$b3),array('delete_post',$b1),array('delete_post',$b2),array('read_post',$b2),array('read_post',$b3),array('publish_post',$b3),array('edit_book',$b1),array('delete_book',$b3),array('read_book',$b2),array('edit_post',$m1),array('read_post',$m1),array('delete_post',$m1),array('edit_memo',$m1),array('edit_term',$g),array('delete_term',$fic),array('delete_term',$g),array('assign_term',$g),array('edit_term',$t),array('edit_books'),array('edit_post_meta',$b1,'foo'),array('edit_block_binding',(object)array('post'=>(object)array('ID'=>$b1)))) as $c) {
		$args = array_slice($c, 1);
		$label = array_map(function($a) use ($L) { return is_object($a) ? 'obj' : (isset($L[$a]) ? $L[$a] : $a); }, $args);
		$out[] = array($who[0], $c[0], $label, map_meta_cap($c[0], $who[1], ...$args), user_can($who[1], $c[0], ...$args));
	}
}
$wpdb->query('ROLLBACK');
foreach ($out as $l) echo json_encode($l, JSON_UNESCAPED_SLASHES), "\n";
