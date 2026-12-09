// People/taxonomy scenario: run as `WP_USER=1 wp-php - < people_scenario.php`
// inside a rolled-back transaction; output saved as people_scenario_expected.txt.
// Ids are replaced by labels so that auto-increment differences do not matter.
global $wpdb; $wpdb->query('START TRANSACTION');
$out = array(); $L = array();
function o($k,$v){ global $out; $out[]=array($k,$v); }
function lab($kind,$id,$label){ global $L; $L[$kind.$id]=$label; return $id; }
function nm($kind,$id){ global $L; if(!$id) return 0; return isset($L[$kind.$id]) ? $L[$kind.$id] : $kind.'?'.$id; }
function u($id){ return nm('u',(int)$id); }
function t($id){ return nm('t',(int)$id); }
function cm($id){ return nm('c',(int)$id); }
function pp($id){ return nm('p',(int)$id); }
function err($r){ return is_wp_error($r) ? array('ERR', $r->get_error_code(), $r->get_error_message()) : $r; }
function tl($terms){ if (is_wp_error($terms)) return err($terms); if(!is_array($terms)) return $terms; return array_values(array_map(function($x){ return is_object($x) ? array($x->name,$x->slug,t($x->term_id),t($x->parent),(int)$x->count,$x->term_group) : $x; }, $terms)); }
function cl($cs){ return array_values(array_map(function($c){ return array(cm($c->comment_ID), $c->comment_author, $c->comment_approved, cm($c->comment_parent)); }, $cs)); }
lab('u',1,'admin'); lab('t',1,'uncat'); lab('c',1,'c1'); lab('p',1,'hello'); lab('p',2,'sample'); lab('p',3,'privacy');

// ---------------------------------------------------------------- users
foreach (array(
	array('user_login'=>'', 'user_pass'=>'x'),
	array('user_login'=>str_repeat('a',61), 'user_pass'=>'x'),
	array('user_login'=>'admin', 'user_pass'=>'x'),
	array('user_login'=>'newbie', 'user_pass'=>'x', 'user_email'=>'admin@example.com'),
	array('user_login'=>'newbie', 'user_pass'=>'x', 'user_nicename'=>str_repeat('n',51)),
	array('user_login'=>'newbie', 'user_pass'=>'x', 'user_url'=>'http://'.str_repeat('u',100).'.com'),
	array('user_login'=>'newbie', 'user_pass'=>'x', 'user_email'=>str_repeat('e',95).'@example.com'),
	array('user_login'=>'!!!', 'user_pass'=>'x'),
) as $i => $ud) {
	o("insert_err$i", err(wp_insert_user($ud)));
}
$john = lab('u', wp_insert_user(array('user_login'=>'john', 'user_pass'=>'pw', 'user_email'=>'john@example.com', 'first_name'=>'John', 'last_name'=>'Doe', 'role'=>'editor', 'user_registered'=>'2021-02-03 04:05:06')), 'john');
$u = get_userdata($john);
o('john', array($u->user_login, $u->user_nicename, $u->display_name, $u->user_email, $u->user_url, $u->user_registered, $u->roles, $u->caps, (int)$u->user_level));
$m = get_user_meta($john); ksort($m); unset($m['session_tokens']);
o('john_meta', $m);
$jane = lab('u', wp_insert_user(array('user_login'=>'Jane Smith', 'user_pass'=>'pw', 'user_email'=>'jane@example.com', 'nickname'=>'JJ', 'display_name'=>'Jane S', 'user_url'=>'example.org/jane', 'role'=>'author', 'user_registered'=>'2022-02-03 04:05:06')), 'jane');
$u = get_userdata($jane);
o('jane', array($u->user_login, $u->user_nicename, $u->display_name, $u->user_url, $u->nickname, $u->roles));
$jane2 = lab('u', wp_insert_user(array('user_login'=>'jane-smith', 'user_pass'=>'pw', 'role'=>'subscriber', 'user_registered'=>'2023-02-03 04:05:06')), 'jane2');
$u = get_userdata($jane2);
o('jane2', array($u->user_login, $u->user_nicename, $u->display_name, $u->user_email, $u->roles));
$bob = lab('u', wp_create_user('bob', 'pw', 'bob@example.com'), 'bob');
$u = get_userdata($bob);
o('bob', array($u->user_login, $u->display_name, $u->roles, (int)$u->user_level, get_user_meta($bob, 'wp_user_level', true)));
o('exists', array(u(username_exists('john')), username_exists('nobody'), u(email_exists('jane@example.com')), email_exists('no@example.com')));
o('validate', array(validate_username('ok_name'), validate_username('bad<name>'), validate_username(''), sanitize_user('Héllo <b>W</b>!  x', false), sanitize_user('Héllo <b>W</b>!  x', true), sanitize_user('a&amp;b%20c', false)));
o('by', array(u(get_user_by('login','john')->ID), u(get_user_by('email','jane@example.com')->ID), u(get_user_by('slug','jane-smith-2')->ID), u(get_user_by('id',$bob)->ID), get_user_by('login','zzz')));
// update
o('upd', err(wp_update_user(array('ID'=>$bob, 'user_email'=>'john@example.com'))));
o('upd2', u(wp_update_user(array('ID'=>$bob, 'display_name'=>'Bobby', 'role'=>'contributor', 'description'=>'Hi'))));
$u = get_userdata($bob);
o('bob2', array($u->display_name, $u->roles, $u->description, (int)$u->user_level));
o('upd3', err(wp_update_user(array('ID'=>99999, 'display_name'=>'x'))));
// role/cap mutation
$u = new WP_User($bob);
$u->add_role('author'); o('bob_roles1', array($u->roles, array_keys(array_filter($u->caps)), (int)get_user_meta($bob,'wp_user_level',true)));
$u->add_cap('do_stuff'); $u->add_cap('no_stuff', false);
o('bob_caps', array($u->caps, $u->has_cap('do_stuff'), $u->has_cap('no_stuff'), $u->has_cap('publish_posts'), $u->has_cap('edit_others_posts')));
$u->remove_role('contributor'); $u->remove_cap('do_stuff');
o('bob_caps2', array($u->roles, $u->caps));
$u->set_role('editor'); o('bob_caps3', array($u->roles, $u->caps, (int)get_user_meta($bob,'wp_user_level',true)));
$u->set_role(''); o('bob_caps4', array($u->roles, $u->caps, get_user_meta($bob,'wp_user_level',true)));
$u->set_role('subscriber');
// roles
add_role('tester', 'Tester', array('read'=>true, 'test_things'=>true));
o('role_add_dup', add_role('tester', 'Tester 2'));
$r = get_role('tester'); o('role', array($r->name, $r->capabilities));
$r->add_cap('more'); $r->remove_cap('read');
o('role2', get_role('tester')->capabilities);
o('role_names', wp_roles()->get_names());
o('role_editor', get_role('editor')->capabilities);
remove_role('tester'); o('role_removed', get_role('tester'));
// options / meta
update_user_option($john, 'my_opt', 'val1'); update_user_option($john, 'glob_opt', 'g', true);
o('uopt', array(get_user_option('my_opt', $john), get_user_option('glob_opt', $john), get_user_meta($john,'wp_my_opt',true), get_user_option('nope', $john)));
add_user_meta($john, 'multi', 'a'); add_user_meta($john, 'multi', 'b'); add_user_meta($john, 'arr', array('x'=>1));
o('umeta', array(get_user_meta($john,'multi'), get_user_meta($john,'arr',true), add_user_meta($john,'arr',2,true), delete_user_meta($john,'multi','a'), get_user_meta($john,'multi')));
o('contact', wp_get_user_contact_methods());
// posts
$wpdb->query("UPDATE {$wpdb->posts} SET post_author = $jane WHERE ID = 2");
foreach (array(array('p1','publish','post',$jane),array('p2','draft','post',$jane),array('p3','private','post',$jane),array('p4','publish','page',$john)) as $p) {
	lab('p', wp_insert_post(array('post_title'=>$p[0], 'post_status'=>$p[1], 'post_type'=>$p[2], 'post_author'=>$p[3])), $p[0]);
}
o('count_posts', array(count_user_posts($jane), count_user_posts($jane, array('post','page')), count_user_posts($jane, 'post', true), count_user_posts($john, 'page')));
$cm = count_many_users_posts(array(1, $jane, $john, $bob)); $cm2 = array(); foreach ($cm as $k=>$v) $cm2[u($k)] = $v;
o('count_many', $cm2);
o('count_users_time', count_users('time'));
o('count_users_memory', count_users('memory'));
// queries
$uq = function($args){ $q = new WP_User_Query($args); $r = $q->get_results(); return array(array_map(function($x){ return is_object($x) ? u($x->ID) : u($x); }, $r), (int)$q->get_total()); };
o('uq1', $uq(array('search'=>'jane*', 'orderby'=>'login')));
o('uq2', $uq(array('search'=>'*example.com', 'search_columns'=>array('user_email'), 'orderby'=>'email', 'order'=>'DESC')));
o('uq3', $uq(array('role__not_in'=>array('subscriber'), 'orderby'=>'nicename')));
o('uq4', $uq(array('has_published_posts'=>array('page'), 'orderby'=>'ID')));
o('uq5', $uq(array('capability__in'=>array('publish_posts'), 'orderby'=>'ID')));
o('uq6', $uq(array('meta_query'=>array(array('key'=>'first_name','value'=>'Jo','compare'=>'LIKE')))));
o('uq7', $uq(array('exclude'=>array(1), 'number'=>2, 'offset'=>1, 'orderby'=>'user_registered')));
o('uq8', $uq(array('orderby'=>'display_name', 'order'=>'DESC')));
o('uq9', $uq(array('nicename__in'=>array('john','bob'), 'orderby'=>'nicename__in')));
o('uq10', $uq(array('search'=>'john', 'search_columns'=>array('user_login','display_name'))));
o('uq11', $uq(array('role'=>array('editor','administrator'))));
o('uq12', $uq(array('orderby'=>'post_count', 'order'=>'DESC', 'number'=>3)));
$gu = get_users(array('fields'=>'all_with_meta', 'orderby'=>'ID', 'number'=>2)); o('get_users_meta', array(array_map('u', array_keys($gu)), $gu[1]->user_login, $gu[1]->first_name));
$gu = get_users(array('fields'=>array('ID','user_login'), 'orderby'=>'login', 'number'=>2)); o('get_users_fields', array_map(function($x){ return array(u($x->ID), $x->user_login, isset($x->id) ? u($x->id) : null); }, $gu));
o('get_users_col', get_users(array('fields'=>'user_email', 'orderby'=>'email', 'order'=>'DESC', 'number'=>2)));
o('get_users', array_map(function($x){ return $x->display_name; }, get_users(array('fields'=>array('ID','display_name'), 'orderby'=>'ID'))));
// delete
require_once ABSPATH . 'wp-admin/includes/user.php'; require_once ABSPATH . 'wp-admin/includes/bookmark.php';
o('delete_reassign', wp_delete_user($jane, $john));
o('after_delete', array(get_userdata($jane), u(get_post(2)->post_author), count_user_posts($john, array('post','page')), get_user_meta($jane,'nickname')));
o('delete_plain', wp_delete_user($jane2));
$del = wp_insert_user(array('user_login'=>'deleteme', 'user_pass'=>'x', 'role'=>'author'));
$dp = array();
foreach (array(array('publish','post'),array('draft','post'),array('publish','page'),array('publish','wp_block'),array('inherit','revision')) as $x) $dp[] = wp_insert_post(array('post_title'=>'d '.$x[1], 'post_status'=>$x[0], 'post_type'=>$x[1], 'post_author'=>$del));
$wpdb->insert($wpdb->links, array('link_url'=>'http://l.example', 'link_name'=>'L', 'link_owner'=>$del));
o('delete_noreassign', array(wp_delete_user($del), array_map(function($id){ $p = get_post($id); return $p ? array($p->post_status, (int)$p->post_author > 0) : null; }, $dp), (int)$wpdb->get_var("SELECT COUNT(*) FROM $wpdb->links")));

// ---------------------------------------------------------------- terms
$tt = function($r) { return is_wp_error($r) ? err($r) : array(t($r['term_id'])); };
$fruit = wp_insert_term('Fruit', 'category', array('description'=>'Food')); lab('t',$fruit['term_id'],'fruit'); $fruit = $fruit['term_id'];
$apple = wp_insert_term('Apple', 'category', array('parent'=>$fruit)); lab('t',$apple['term_id'],'apple'); $apple = $apple['term_id'];
$gala = wp_insert_term('Gala', 'category', array('parent'=>$apple, 'slug'=>'gala')); lab('t',$gala['term_id'],'gala'); $gala = $gala['term_id'];
$veg = wp_insert_term('Veg', 'category', array()); lab('t',$veg['term_id'],'veg'); $veg = $veg['term_id'];
$apple2 = wp_insert_term('Apple', 'category', array('parent'=>$veg)); lab('t',$apple2['term_id'],'apple2'); $apple2 = $apple2['term_id'];
o('t_apple2', array(get_term($apple2)->slug, get_term($apple2)->name));
o('t_dup', err(wp_insert_term('Apple', 'category', array('parent'=>$fruit))));
$other = wp_insert_term('Other', 'category', array('slug'=>'fruit')); lab('t',$other['term_id'],'other'); o('t_dup_slug', array(get_term($other['term_id'])->slug));
o('t_parent', err(wp_insert_term('Orphan', 'category', array('parent'=>999999))));
o('t_ws', err(wp_insert_term('   ', 'category')));
$red = wp_insert_term('Red', 'post_tag'); lab('t',$red['term_id'],'red'); $red = $red['term_id'];
$red2 = wp_insert_term('Red', 'genre_x'); o('t_badtax', err($red2));
$fruit_tag = wp_insert_term('Fruit', 'post_tag'); lab('t',$fruit_tag['term_id'],'fruit_tag'); o('fruit_tag', array(get_term($fruit_tag['term_id'])->slug)); $fruit_tag = $fruit_tag['term_id'];
$alias = wp_insert_term('Crimson', 'post_tag', array('alias_of'=>'red')); lab('t',$alias['term_id'],'crimson');
o('alias', array(get_term($red)->term_group, get_term($alias['term_id'])->term_group > 0, get_term($red)->term_group === get_term($alias['term_id'])->term_group));
o('t_upd_dup', err(wp_update_term($veg, 'category', array('slug'=>'fruit'))));
o('t_upd', tl(array(get_term(wp_update_term($veg, 'category', array('name'=>'Vegetables', 'parent'=>$fruit, 'description'=>'Greens'))['term_id']))));
o('t_upd_self', $tt(wp_update_term($veg, 'category', array('parent'=>$veg))));
o('t_upd_self2', t(get_term($veg)->parent));
o('t_upd_empty', err(wp_update_term($veg, 'category', array('name'=>''))));
o('t_upd_missing', err(wp_update_term(999999, 'category', array('name'=>'x'))));
o('t_by', array(t(get_term_by('slug','apple','category')->term_id), t(get_term_by('name','Apple','category')->term_id), t(get_term_by('id',$gala,'category')->term_id), t(get_term_by('term_taxonomy_id', get_term($gala)->term_taxonomy_id)->term_id), get_term_by('slug','nope','category'), get_term_by('name','Fruit','post_tag')->taxonomy));
$te = term_exists('Apple', 'category', $veg); o('t_exists', array(t($te['term_id']), t(term_exists('apple')), term_exists('Nope', 'category'), t(term_exists($gala)), t(term_exists('gala','category')['term_id'])));
o('t_children', array_map('t', get_term_children($fruit, 'category')));
o('t_ancestors', array_map('t', get_ancestors($gala, 'category', 'taxonomy')));
o('t_is_anc', array(term_is_ancestor_of($fruit, $gala, 'category'), cat_is_ancestor_of($gala, $fruit), cat_is_ancestor_of($apple, $gala)));
o('t_hier', array_map(function($a){ return array_map('t',$a); }, array_combine(array_map('t', array_keys(_get_term_hierarchy('category'))), array_values(_get_term_hierarchy('category')))));
o('cat_path', array(t(get_category_by_path('fruit/apple/gala')->term_id), t(get_category_by_path('gala', false)->term_id), get_category_by_path('apple/gala'), t(get_category_by_path('/fruit/apple/')->term_id)));
o('cat_misc', array(t(get_cat_ID('Gala')), get_cat_ID('Nope'), get_cat_name($apple), get_cat_name(999999), t(get_category_by_slug('gala')->term_id)));
// object terms
$p1 = wp_insert_post(array('post_title'=>'tp1','post_status'=>'publish','post_category'=>array($apple))); lab('p',$p1,'tp1');
$p2 = wp_insert_post(array('post_title'=>'tp2','post_status'=>'draft','post_category'=>array($gala, $apple))); lab('p',$p2,'tp2');
$p3 = wp_insert_post(array('post_title'=>'tp3','post_status'=>'publish','post_category'=>array($gala))); lab('p',$p3,'tp3');
o('set1', count(wp_set_object_terms($p1, array('Red', 'blue', $fruit_tag, 'Green Leaf'), 'post_tag')));
foreach (array('green-leaf'=>'green','blue'=>'blue') as $s=>$l) lab('t', get_term_by('slug',$s,'post_tag')->term_id, $l);
o('set1_terms', tl(wp_get_object_terms($p1, 'post_tag')));
o('set_append', count(wp_set_object_terms($p3, array('red'), 'post_tag', true)));
o('remove', wp_remove_object_terms($p1, array('blue', $red), 'post_tag'));
o('after_remove', tl(wp_get_object_terms($p1, 'post_tag', array('orderby'=>'term_id'))));
o('add', count(wp_add_object_terms($p1, 'red', 'post_tag')));
o('counts', array(get_term($red)->count, get_term(get_term_by('slug','blue','post_tag')->term_id)->count, get_term($apple)->count, get_term($gala)->count, get_term($fruit)->count));
o('obj_terms_multi', tl(wp_get_object_terms(array($p1,$p3), array('post_tag','category'), array('orderby'=>'name'))));
o('obj_terms_fields', array(array_map('t', wp_get_object_terms(array($p1,$p3), 'post_tag', array('fields'=>'ids'))), wp_get_object_terms($p1, 'post_tag', array('fields'=>'names','orderby'=>'name','order'=>'DESC')), wp_get_object_terms($p1, 'post_tag', array('fields'=>'slugs')), count(wp_get_object_terms(array($p1,$p3), 'post_tag', array('fields'=>'all_with_object_id')))));
o('is_in', array(is_object_in_term($p1, 'post_tag', 'red'), is_object_in_term($p1, 'post_tag', array('blue')), is_object_in_term($p1, 'post_tag'), is_object_in_term($p2, 'post_tag'), has_term('Red', 'post_tag', $p1), has_term($gala, 'category', $p3), has_category('apple', $p1), has_tag('', $p3)));
o('the_terms', array(tl(get_the_terms($p3, 'category')), get_the_terms($p2, 'post_tag'), tl(get_the_terms($p1, 'nope'))));
o('post_terms', array(wp_get_post_terms($p1, 'post_tag', array('fields'=>'names')), array_map('t', wp_get_post_categories($p2))));
// queries
$tq = function($args){ $r = get_terms($args); if (is_wp_error($r)) return err($r); if (!is_array($r)) return $r; $f = isset($args['fields']) ? $args['fields'] : 'all'; $o = array();
	foreach ($r as $k => $x) { $v = is_object($x) ? t($x->term_id) : (in_array($f, array('ids','id=>parent'), true) ? t($x) : ($f === 'tt_ids' ? 'tt' : $x)); if (in_array($f, array('id=>parent','id=>slug','id=>name'), true)) $o[] = array(t($k), $v); else $o[] = $v; }
	return $o; };
o('tq1', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'orderby'=>'name')));
o('tq2', $tq(array('taxonomy'=>'category', 'hide_empty'=>true, 'orderby'=>'name')));
o('tq3', $tq(array('taxonomy'=>'category', 'hide_empty'=>true, 'hierarchical'=>true, 'orderby'=>'name')));
o('tq4', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'childless'=>true, 'orderby'=>'name')));
o('tq5', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'exclude_tree'=>array($apple), 'orderby'=>'name')));
o('tq6', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'parent'=>$fruit, 'orderby'=>'name')));
o('tq7', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'fields'=>'id=>parent', 'orderby'=>'term_id')));
o('tq8', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'fields'=>'id=>slug', 'orderby'=>'slug', 'order'=>'DESC')));
o('tq9', $tq(array('taxonomy'=>'post_tag', 'hide_empty'=>false, 'fields'=>'slugs', 'orderby'=>'count', 'order'=>'DESC', 'number'=>2)));
o('tq10', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'include'=>array($gala,$fruit,$apple), 'orderby'=>'include')));
o('tq11', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'exclude'=>array($gala, 1), 'orderby'=>'name')));
o('tq12', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'description__like'=>'ree')));
o('tq13', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'name'=>array('Apple','Gala'), 'orderby'=>'term_id')));
o('tq14', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'child_of'=>$fruit, 'hierarchical'=>false, 'orderby'=>'name')));
o('tq15', $tq(array('taxonomy'=>'category', 'pad_counts'=>true, 'orderby'=>'name', 'fields'=>'all')));
$pc = get_terms(array('taxonomy'=>'category', 'pad_counts'=>true, 'orderby'=>'name', 'hide_empty'=>false)); o('tq15c', array_map(function($x){return array(t($x->term_id), $x->count);}, $pc));
o('tq16', $tq(array('taxonomy'=>'post_tag', 'object_ids'=>array($p1,$p3), 'orderby'=>'name')));
o('tq17', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'fields'=>'tt_ids', 'orderby'=>'none')));
o('tq18', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'get'=>'all', 'parent'=>$fruit)));
o('tq19', $tq(array('taxonomy'=>array('category','post_tag'), 'hide_empty'=>false, 'search'=>'re', 'orderby'=>'name')));
o('tq20', $tq(array('taxonomy'=>'nope')));
o('tq21', $tq(array('taxonomy'=>'category', 'hide_empty'=>true, 'number'=>2, 'orderby'=>'name')));
o('tq22', $tq(array('taxonomy'=>'category', 'hide_empty'=>true, 'child_of'=>$fruit, 'orderby'=>'name')));
o('tq23', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'number'=>2, 'offset'=>1, 'hierarchical'=>true, 'orderby'=>'name')));
o('tq24', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'parent'=>$fruit, 'pad_counts'=>true, 'fields'=>'id=>name')));
o('tq25', $tq(array('taxonomy'=>'category', 'hide_empty'=>true, 'child_of'=>$fruit, 'fields'=>'count')));
o('tq26', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'childless'=>true, 'child_of'=>$fruit, 'fields'=>'names')));
o('count_terms', array(wp_count_terms(array('taxonomy'=>'category','hide_empty'=>false)), wp_count_terms(array('taxonomy'=>'post_tag')), wp_count_terms('category')));
o('get_categories', array_map(function($c){ return array($c->name, $c->cat_ID === $c->term_id, $c->category_count, $c->cat_name); }, get_categories(array('hide_empty'=>false, 'parent'=>$fruit))));
o('get_tags', array_map(function($c){ return $c->name; }, get_tags(array('orderby'=>'name'))));
// term meta
add_term_meta($apple, 'color', 'red'); add_term_meta($apple, 'color', 'green'); update_term_meta($gala, 'color', 'red');
o('tmeta', array(get_term_meta($apple,'color'), get_term_meta($gala,'color',true), delete_term_meta($apple,'color','red'), get_term_meta($apple,'color'), add_term_meta($gala,'color','x',true)));
o('tq_meta', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'meta_query'=>array(array('key'=>'color','value'=>array('red','green'),'compare'=>'IN')), 'orderby'=>'name')));
o('tq_meta2', $tq(array('taxonomy'=>'category', 'hide_empty'=>false, 'meta_key'=>'color', 'orderby'=>'meta_value', 'order'=>'DESC')));
// delete: default category reassignment
$p4 = wp_insert_post(array('post_title'=>'tp4','post_status'=>'publish','post_category'=>array($veg))); lab('p',$p4,'tp4');
o('del_default', err(wp_delete_term(1, 'category')));
o('del_veg', wp_delete_term($veg, 'category'));
o('after_del', array(tl(wp_get_object_terms($p4, 'category')), get_term(1)->count));
o('del_apple', wp_delete_term($apple, 'category'));
o('after_del2', array(t(get_term($gala)->parent), tl(wp_get_object_terms($p2, 'category')), get_term($gala)->count));
o('del_missing', wp_delete_term(999999, 'category'));
o('del_force', wp_delete_term($fruit, 'category', array('default'=>$gala, 'force_default'=>true)));
o('after_del3', array(tl(wp_get_object_terms($p1, 'category'))));
o('del_tag', wp_delete_term($red, 'post_tag'));
o('after_del4', array(tl(wp_get_object_terms($p1, 'post_tag', array('orderby'=>'name'))), get_term($red)));

// ---------------------------------------------------------------- comments
update_option('comment_previously_approved', '0');
$cpost = wp_insert_post(array('post_title'=>'cpost','post_status'=>'publish','post_author'=>$john)); lab('p',$cpost,'cpost');
$base = array('comment_post_ID'=>$cpost, 'comment_author_IP'=>'127.0.0.1', 'comment_agent'=>'UA', 'comment_type'=>'comment', 'comment_parent'=>0, 'user_id'=>0);
$ins = function($label,$extra) use ($base) { $id = wp_insert_comment(array_merge($base, $extra)); lab('c',$id,$label); return $id; };
$ca = $ins('ca', array('comment_author'=>'Ann','comment_author_email'=>'ann@example.com','comment_content'=>'A1','comment_date'=>'2024-01-01 10:00:00','comment_date_gmt'=>'2024-01-01 10:00:00','comment_approved'=>1));
$cb = $ins('cb', array('comment_author'=>'Ben','comment_author_email'=>'ben@example.com','comment_content'=>'B1','comment_date'=>'2024-01-02 10:00:00','comment_date_gmt'=>'2024-01-02 10:00:00','comment_approved'=>1,'comment_parent'=>$ca));
$cc = $ins('cc', array('comment_author'=>'Cat','comment_author_email'=>'cat@example.com','comment_content'=>'C1','comment_date'=>'2024-01-03 10:00:00','comment_date_gmt'=>'2024-01-03 10:00:00','comment_approved'=>1,'comment_parent'=>$cb));
$cd = $ins('cd', array('comment_author'=>'Dan','comment_author_email'=>'dan@example.com','comment_content'=>'D1','comment_date'=>'2024-01-04 10:00:00','comment_date_gmt'=>'2024-01-04 10:00:00','comment_approved'=>1));
$ce = $ins('ce', array('comment_author'=>'Eve','comment_author_email'=>'eve@example.com','comment_content'=>'E1','comment_date'=>'2024-01-05 10:00:00','comment_date_gmt'=>'2024-01-05 10:00:00','comment_approved'=>0));
$cf = $ins('cf', array('comment_author'=>'Fay','comment_author_email'=>'fay@example.com','comment_content'=>'F1','comment_date'=>'2024-01-06 10:00:00','comment_date_gmt'=>'2024-01-06 10:00:00','comment_approved'=>1,'comment_type'=>'pingback'));
$cg = $ins('cg', array('comment_author'=>'Gus','comment_author_email'=>'gus@example.com','comment_content'=>'G1','comment_date'=>'2024-01-07 10:00:00','comment_date_gmt'=>'2024-01-07 10:00:00','comment_approved'=>1,'user_id'=>$john));
o('ccount', array(get_comment_count($cpost), (array)wp_count_comments($cpost), get_post($cpost)->comment_count));
foreach (array(array('per_page'=>2), array('per_page'=>2,'type'=>'comment'), array('per_page'=>1,'max_depth'=>1), array('per_page'=>3,'type'=>'pings'), array()) as $i=>$a) {
	$r = array(); foreach (array($ca,$cb,$cc,$cd,$ce,$cf,$cg) as $id) $r[] = get_page_of_comment($id, $a);
	o("page_of$i", $r);
}
update_option('default_comments_page', 'oldest'); update_option('comment_order', 'desc');
$r = array(); foreach (array($ca,$cd,$cg) as $id) $r[] = get_page_of_comment($id, array('per_page'=>1)); o('page_of_desc', $r);
update_option('default_comments_page', 'newest'); update_option('comment_order', 'asc');
$all = get_comments(array('post_id'=>$cpost, 'status'=>'approve', 'order'=>'ASC'));
o('pages_count', array(get_comment_pages_count($all, 2, true), get_comment_pages_count($all, 2, false), get_comment_pages_count($all, 0, false), get_comment_pages_count(array(), 5, false)));
$sep = separate_comments($all); o('separate', array_map('cl', $sep));
$cq = function($args){ $q = new WP_Comment_Query(); $r = $q->query($args); if (is_array($r)) { $r = array_values(array_map(function($c){ return is_object($c) ? cm($c->comment_ID).(isset($c->populated_children) ? '' : '').':'.count($c->get_children(array('format'=>'flat','status'=>'all'))) : cm($c); }, $r)); } return array($r, (int)$q->found_comments, (int)$q->max_num_pages); };
o('cq1', $cq(array('post_id'=>$cpost, 'hierarchical'=>'threaded', 'orderby'=>'comment_date_gmt', 'order'=>'ASC')));
o('cq2', $cq(array('post_id'=>$cpost, 'hierarchical'=>'flat', 'orderby'=>'comment_date_gmt', 'order'=>'ASC')));
o('cq3', $cq(array('post_id'=>$cpost, 'parent__in'=>array($ca,$cb), 'orderby'=>'comment_ID', 'order'=>'ASC')));
o('cq4', $cq(array('post_id'=>$cpost, 'status'=>'all', 'number'=>2, 'offset'=>1, 'orderby'=>'comment_date_gmt', 'order'=>'ASC')));
o('cq5', $cq(array('post_id'=>$cpost, 'author__in'=>array($john))));
o('cq6', $cq(array('post_id'=>$cpost, 'type__in'=>array('pingback','comment'), 'parent'=>0, 'orderby'=>'comment_ID', 'order'=>'ASC')));
o('cq7', $cq(array('post__in'=>array($cpost, 1), 'status'=>'hold')));
o('cq8', $cq(array('post_id'=>$cpost, 'number'=>2, 'paged'=>2, 'orderby'=>'comment_ID', 'order'=>'ASC', 'hierarchical'=>'threaded')));
o('cq9', $cq(array('post_id'=>$cpost, 'count'=>true, 'status'=>'all')));
o('cq10', $cq(array('post_id'=>$cpost, 'search'=>'ben@', 'status'=>'all')));
o('cq11', $cq(array('post_author'=>$john, 'orderby'=>'comment_ID', 'order'=>'ASC', 'fields'=>'ids')));
o('cq12', $cq(array('post_id'=>$cpost, 'comment__not_in'=>array($ca,$cb), 'author_url'=>'', 'orderby'=>'comment_ID', 'order'=>'ASC')));
o('cq13', $cq(array('post_id'=>$cpost, 'include_unapproved'=>array('eve@example.com'), 'orderby'=>'comment_ID', 'order'=>'ASC')));
o('cq14', $cq(array('post_id'=>$cpost, 'date_query'=>array(array('after'=>'2024-01-03', 'before'=>array('year'=>2024,'month'=>1,'day'=>6), 'inclusive'=>true)), 'orderby'=>'comment_ID', 'order'=>'ASC')));
o('cq15', $cq(array('post_id'=>$cpost, 'author_email'=>'ann@example.com', 'status'=>'approve')));
o('cq17', $cq(array('post_id'=>$cpost, 'hierarchical'=>'threaded', 'number'=>1, 'orderby'=>'comment_ID', 'order'=>'ASC', 'status'=>'approve')));
o('cq18', $cq(array('post_id'=>$cpost, 'hierarchical'=>'flat', 'number'=>2, 'paged'=>2, 'orderby'=>'comment_ID', 'order'=>'ASC', 'no_found_rows'=>false)));
o('cq19', $cq(array('post_id'=>$cpost, 'parent'=>$ca, 'hierarchical'=>'threaded')));
o('cq16', $cq(array('post_id'=>$cpost, 'meta_query'=>array(array('key'=>'nokey','compare'=>'NOT EXISTS')), 'number'=>1, 'orderby'=>'comment_ID', 'order'=>'ASC')));
// status changes
o('status', array(wp_get_comment_status($ca), wp_get_comment_status($ce), wp_get_comment_status(999999)));
o('set_status', array(wp_set_comment_status($ce, 'approve'), wp_get_comment_status($ce), get_post($cpost)->comment_count, err(wp_set_comment_status($ce, 'bogus', true)), wp_set_comment_status($ce, 'hold'), get_post($cpost)->comment_count));
o('spam', array(wp_spam_comment($cd), wp_get_comment_status($cd), get_comment_meta($cd,'_wp_trash_meta_status',true), get_post($cpost)->comment_count, wp_unspam_comment($cd), wp_get_comment_status($cd), get_comment_meta($cd,'_wp_trash_meta_status',true)));
o('trash', array(wp_trash_comment($cb), wp_get_comment_status($cb), get_comment($cc)->comment_parent == $cb, wp_untrash_comment($cb), wp_get_comment_status($cb)));
o('upd_err', array(err(wp_update_comment(array('comment_ID'=>999999, 'comment_content'=>'x'), true)), err(wp_update_comment(array('comment_ID'=>$cd, 'comment_post_ID'=>999999), true)), err(wp_update_comment(array('comment_ID'=>$cd, 'comment_date'=>'2024-13-45 99:00:00'), true)), wp_update_comment(array('comment_ID'=>$cd, 'comment_content'=>'D1'))));
o('upd_ok', array(wp_update_comment(array('comment_ID'=>$cd, 'comment_content'=>'D2', 'comment_author_url'=>'http://dan.example')), get_comment($cd)->comment_content, get_comment($cd)->comment_author_url));
o('delete_parent', array(wp_delete_comment($cb, true), cm(get_comment($cc)->comment_parent), get_comment($cb), get_post($cpost)->comment_count));
o('delete_trash', array(wp_delete_comment($cd), wp_get_comment_status($cd), wp_delete_comment($cd), get_comment($cd)));
o('ccount2', array(get_comment_count($cpost), (array)wp_count_comments($cpost), (array)wp_count_comments()));
// check_comment / allow
update_option('moderation_keys', "viagra\nbadword"); update_option('disallowed_keys', "evilword\n10.0.0.");
o('check_comment', array(
	check_comment('Ann', 'ann@example.com', '', 'Hello', '127.0.0.1', 'UA', 'comment'),
	check_comment('Ann', 'ann@example.com', '', 'Buy VIAGRA now', '127.0.0.1', 'UA', 'comment'),
	check_comment('Ann', 'ann@example.com', '', 'a <a href="x">1</a> <a href="y">2</a>', '127.0.0.1', 'UA', 'comment'),
	check_comment('Ann', 'ann@example.com', 'http://badword.com', 'x', '127.0.0.1', 'UA', 'comment'),
	check_comment('Ann', 'new@example.com', '', 'Hello', '127.0.0.1', 'UA', 'comment'),
	wp_check_comment_disallowed_list('Ann', 'a@b.c', '', 'xx EVILWORD yy', '1.1.1.1', 'UA'),
	wp_check_comment_disallowed_list('Ann', 'a@b.c', '', 'clean', '10.0.0.5', 'UA'),
	wp_check_comment_disallowed_list('Ann', 'a@b.c', '', 'clean', '1.1.1.1', 'UA'),
));
update_option('comment_previously_approved', '1');
$new = function($label, $d) use ($cpost) { $r = wp_new_comment(array_merge(array('comment_post_ID'=>$cpost, 'comment_author'=>'Zed', 'comment_author_email'=>'zed@example.com', 'comment_author_url'=>'', 'comment_content'=>'Hello', 'comment_type'=>'', 'comment_parent'=>0, 'user_id'=>0, 'comment_author_IP'=>'127.0.0.1', 'comment_agent'=>'UA', 'comment_date'=>'2024-02-01 10:00:00', 'comment_date_gmt'=>'2024-02-01 10:00:00'), $d), true); if (is_wp_error($r)) return err($r); lab('c',$r,$label); $c = get_comment($r); return array($c->comment_approved, $c->comment_type, $c->comment_author, strlen($c->comment_content) > 100 ? strlen($c->comment_content) : $c->comment_content, $c->comment_date, $c->comment_karma); };
o('new1', $new('n1', array()));
o('new_dup', $new('n_dup', array()));
o('new_mod', $new('n2', array('comment_content'=>'please badword here', 'comment_author_email'=>'ann@example.com')));
o('new_spam', $new('n3', array('comment_content'=>'evilword')));
o('new_prev', $new('n4', array('comment_content'=>'Hi again', 'comment_author_email'=>'ann@example.com', 'comment_author'=>'Ann', 'comment_date_gmt'=>'2024-02-01 10:05:00')));
o('new_user', $new('n5', array('comment_content'=>'From john', 'user_id'=>$john, 'comment_author'=>'john', 'comment_date_gmt'=>'2024-02-01 10:10:00')));
o('new_long', $new('n6', array('comment_content'=>str_repeat('x', 65530))));
o('new_flood', $new('n7', array('comment_content'=>'Flood?', 'comment_date_gmt'=>gmdate('Y-m-d H:i:s'), 'comment_author_email'=>'ann@example.com', 'comment_author'=>'Ann')));
o('new_flood2', $new('n8', array('comment_content'=>'Flood again', 'comment_date_gmt'=>gmdate('Y-m-d H:i:s'), 'comment_author_email'=>'ann@example.com', 'comment_author'=>'Ann')));
o('approved', array_map('cm', wp_list_pluck(get_approved_comments($cpost), 'comment_ID')));
o('commenter', wp_get_current_commenter());
o('open', array(comments_open($cpost), pings_open($cpost), comments_open(999999), comments_open(2)));
update_option('close_comments_for_old_posts', 1); update_option('close_comments_days_old', 1);
$old = wp_insert_post(array('post_title'=>'old','post_status'=>'publish','post_date'=>'2001-01-01 00:00:00')); lab('p',$old,'old');
o('open_old', array(comments_open($old), pings_open($old), comments_open($cpost), get_default_comment_status('post'), get_default_comment_status('page'), get_default_comment_status('post','pingback')));
update_option('close_comments_for_old_posts', 0);
// flood check as an anonymous visitor
wp_set_current_user(0);
$fl = function($c) use ($cpost) { $r = wp_new_comment(array('comment_post_ID'=>$cpost, 'comment_author'=>'Flo', 'comment_author_email'=>'flo@example.com', 'comment_author_url'=>'', 'comment_content'=>$c, 'comment_type'=>'', 'comment_parent'=>0, 'user_id'=>0, 'comment_author_IP'=>'10.9.8.7', 'comment_agent'=>'UA'), true); return is_wp_error($r) ? array($r->get_error_code(), $r->get_error_message(), $r->get_error_data()) : get_comment($r)->comment_approved; };
o('flood', array($fl('first flood'), $fl('second flood')));
o('handle', array_map(function($d){ $r = wp_handle_comment_submission($d); return is_wp_error($r) ? array($r->get_error_code(), $r->get_error_message(), $r->get_error_data()) : $r->comment_approved; }, array(
	array('comment_post_ID'=>$cpost, 'author'=>'X', 'email'=>'bad', 'comment'=>'hi'),
	array('comment_post_ID'=>$cpost, 'author'=>'X', 'email'=>'x@example.com', 'comment'=>''),
	array('comment_post_ID'=>$cpost, 'author'=>str_repeat('a', 250), 'email'=>'x@example.com', 'comment'=>'hi'),
	array('comment_post_ID'=>$cpost, 'author'=>'X', 'email'=>'x@example.com', 'comment'=>'hi', 'comment_parent'=>$ce),
	array('comment_post_ID'=>999999, 'author'=>'X', 'email'=>'x@example.com', 'comment'=>'hi'),
	array('comment_post_ID'=>3, 'author'=>'X', 'email'=>'x@example.com', 'comment'=>'hi'),
)));
wp_set_current_user(1);

// ---------------------------------------------------------------- caps on new objects
$capcases = array();
foreach (array(array('john',$john),array('bob',$bob),array('admin',1),array('anon',0)) as $uu) {
	foreach (array(array('edit_post',$p2),array('delete_post',$p2),array('read_post',$p2),array('edit_post',$p3),array('publish_post',$p3),array('edit_comment',$cg),array('edit_comment',$ca),array('edit_term',$gala),array('delete_term',1),array('assign_term',$gala),array('edit_user',$bob),array('promote_user',$bob),array('remove_user',$uu[1]),array('edit_user_meta',$bob,'description'),array('edit_term_meta',$gala,'color'),array('edit_comment_meta',$ca,'k'),array('edit_post_meta',$p3,'_edit_lock'),array('edit_others_posts'),array('edit_blocks'),array('read_private_blocks'),array('edit_block_binding', (object)array('name'=>'core/edit-site'))) as $c) {
		$args = array_slice($c, 1);
		$capcases[] = array($uu[0], $c[0], array_map(function($a){ return is_object($a) ? 'obj' : $a; }, $args), map_meta_cap($c[0], $uu[1], ...$args), user_can($uu[1], $c[0], ...$args));
	}
}
o('caps', array_map(function($c){ return array($c[0], $c[1], $c[3], $c[4]); }, $capcases));
o('super', array(is_super_admin(1), is_super_admin($john), is_super_admin(0), get_super_admins()));
o('author_can', array(author_can($p3, 'edit_post', $p3), author_can($cpost, 'edit_others_posts'), author_can(999999, 'read')));

$wpdb->query('ROLLBACK');
foreach ($out as $l) echo json_encode($l, JSON_UNESCAPED_SLASHES|JSON_UNESCAPED_UNICODE), "\n";
