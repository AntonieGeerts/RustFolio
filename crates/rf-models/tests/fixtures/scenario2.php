global $wpdb; $wpdb->query('START TRANSACTION');
$out = array(); $L = array();
function nm($id){ global $L; if(isset($L[$id])) return $L[$id]; $p=get_post($id); return $p? 'x:'.$p->post_name : 'missing:'.$id; }
function o($k,$v){ global $out; $out[]=array($k,$v); }
function nd($d){ return substr($d,0,10)===current_time('Y-m-d') || substr($d,0,10)===gmdate('Y-m-d') ? 'NOW' : $d; }
function ins($label,$arr){ global $L; $id = wp_insert_post($arr, true); if (is_wp_error($id)) { o("err:$label",$id->get_error_code()); return 0;} $L[$id]=$label; return $id; }
function terms_of($id,$tax){ $t = wp_get_object_terms($id,$tax,array('orderby'=>'name')); return array_map(function($x){return array($x->name,$x->slug,(int)$x->count);}, $t); }
$hooks = array();
foreach (array('transition_post_status','save_post','wp_insert_post','post_updated','edit_post','wp_after_insert_post','publish_post','draft_to_publish','future_to_publish','new_to_publish','new_to_draft','publish_page','pre_post_update','trashed_post','untrashed_post','wp_trash_post','before_delete_post','delete_post','deleted_post','after_delete_post','added_post_meta','deleted_post_meta','wp_delete_post_revision','_wp_put_post_revision','clean_post_cache','set_object_terms') as $h) {
  add_action($h, function() use ($h) { global $hooks; $hooks[] = $h; }, 10, 0);
}
function hk(){ global $hooks; $h=$hooks; $hooks=array(); return implode(',', $h); }
// taxonomy input
$c1 = ins('c1',['post_title'=>'Cats','post_status'=>'publish','tags_input'=>',red,Blue,red,','post_category'=>array(1)]);
o('hooks:c1', hk());
o('terms:c1', array(terms_of($c1,'post_tag'), terms_of($c1,'category')));
$c2 = ins('c2',['post_title'=>'Tax','post_status'=>'draft','tax_input'=>array('post_tag'=>array('green','blue'))]);
o('hooks:c2', hk());
o('terms:c2', array(terms_of($c2,'post_tag'), terms_of($c2,'category')));
wp_update_post(['ID'=>$c2,'post_status'=>'publish','tags_input'=>array('green')]);
o('hooks:c2u', hk());
o('terms:c2u', array(terms_of($c2,'post_tag'), terms_of($c2,'category')));
wp_set_post_tags($c1, 'yellow', true);
o('terms:c1add', terms_of($c1,'post_tag'));
o('cats', wp_set_post_categories($c1, array()) ? 'truthy':'falsy');
// slug change -> old slug
wp_update_post(['ID'=>$c1,'post_name'=>'kittens']);
o('oldslug', array(get_post($c1)->post_name, get_post_meta($c1,'_wp_old_slug')));
wp_update_post(['ID'=>$c1,'post_name'=>'cats']);
o('oldslug2', array(get_post($c1)->post_name, get_post_meta($c1,'_wp_old_slug')));
wp_update_post(['ID'=>$c1,'post_date'=>'2019-03-04 05:06:07']);
o('olddate', array(nd(get_post($c1)->post_date), nd(get_post($c1)->post_date_gmt), array_map('nd', get_post_meta($c1,'_wp_old_date'))));
hk();
// publish / future
$f1 = ins('f1',['post_title'=>'Future','post_status'=>'publish','post_date'=>'2099-05-05 05:05:05']);
o('future', array(get_post_status($f1), wp_next_scheduled('publish_future_post', array($f1)) === strtotime('2099-05-05 05:05:05 UTC')));
o('hooks:f1', hk());
check_and_publish_future_post($f1);
o('future2', get_post_status($f1));
wp_publish_post($f1);
o('future3', array(get_post_status($f1), wp_next_scheduled('publish_future_post', array($f1))));
o('hooks:pub', hk());
$d1 = ins('d1',['post_title'=>'Drafted','post_status'=>'draft']);
hk();
wp_publish_post($d1);
o('pubdraft', array(get_post($d1)->post_name, get_post_status($d1), nd(get_post($d1)->post_date_gmt)));
o('hooks:pubdraft', hk());
// trash with suffix and comments
$t1 = ins('t1',['post_title'=>'Trash me','post_status'=>'publish']);
$cm = wp_insert_comment(array('comment_post_ID'=>$t1,'comment_content'=>'hi','comment_approved'=>1));
$cm2 = wp_insert_comment(array('comment_post_ID'=>$t1,'comment_content'=>'hold','comment_approved'=>0));
hk();
wp_trash_post($t1);
o('hooks:trash', hk());
o('trashc', array(get_comment($cm)->comment_approved, get_comment($cm2)->comment_approved, get_post_meta($t1,'_wp_trash_meta_comments_status',true) == array($cm=>'1',$cm2=>'0')));
$t2 = ins('t2',['post_title'=>'Trash me','post_status'=>'publish']);
o('t2', get_post($t2)->post_name);
wp_untrash_post($t1);
o('hooks:untrash', hk());
o('untrashc', array(get_comment($cm)->comment_approved, get_comment($cm2)->comment_approved, get_post($t1)->post_name, get_post_status($t1)));
wp_delete_post($t1, true);
o('hooks:delete', hk());
o('delc', array(get_comment($cm), get_comments(array('post_id'=>$t1,'count'=>true))));
// revisions keep
add_filter('wp_revisions_to_keep', function(){ return 2; });
$r1 = ins('r1',['post_title'=>'Rev','post_content'=>'v0','post_status'=>'publish']);
for ($i=1;$i<=4;$i++) wp_update_post(['ID'=>$r1,'post_content'=>"v$i"]);
o('revkeep', array_values(array_map(function($r){return $r->post_content;}, wp_get_post_revisions($r1))));
o('hooks:rev', count(explode(',',hk())));
// autosave
$as = _wp_put_post_revision(array_merge(get_post($r1, ARRAY_A), array('post_content'=>'auto')), true);
o('autosave', array(wp_is_post_autosave($as)==$r1, wp_get_post_autosave($r1)->post_content, wp_get_post_autosave($r1, 2), wp_is_post_revision($as)==$r1, wp_is_post_revision($r1)));
wp_delete_post($r1, true);
o('revdel', array(get_post($as), count(wp_get_post_revisions($r1))));
remove_all_filters('wp_revisions_to_keep');
// password
$pw = ins('pw',['post_title'=>'PW','post_status'=>'publish','post_password'=>'open sesame']);
o('pw0', post_password_required($pw));
require_once ABSPATH . WPINC . '/class-phpass.php'; $hasher = new PasswordHash(8,true);
$_COOKIE['wp-postpass_'.COOKIEHASH] = $hasher->HashPassword('open sesame');
o('pw1', post_password_required($pw));
$_COOKIE['wp-postpass_'.COOKIEHASH] = $hasher->HashPassword('nope');
o('pw2', post_password_required($pw));
$_COOKIE['wp-postpass_'.COOKIEHASH] = 'garbage';
o('pw3', post_password_required($pw));
unset($_COOKIE['wp-postpass_'.COOKIEHASH]);
// long / unicode slugs
$long = ins('long',['post_title'=>str_repeat('日本語 ',40),'post_status'=>'publish']);
$long2 = ins('long2',['post_title'=>str_repeat('日本語 ',40),'post_status'=>'publish']);
o('long', array(get_post($long)->post_name, get_post($long2)->post_name));
$asc = ins('asc',['post_title'=>str_repeat('abcdefghij',25),'post_status'=>'publish']);
$asc2 = ins('asc2',['post_title'=>str_repeat('abcdefghij',25),'post_status'=>'publish']);
o('asc', array(get_post($asc)->post_name, get_post($asc2)->post_name));
// attachment slug unique across types
$at = wp_insert_attachment(['post_title'=>'Cats','post_mime_type'=>'image/png'], 'cats.png');
$L[$at]='at';
o('at', array(get_post($at)->post_name, str_replace(ABSPATH,'ABS/',get_attached_file($at, true)), wp_get_attachment_caption($at), wp_get_attachment_metadata($at)));
$pg = ins('pg',['post_title'=>'Cats','post_type'=>'page','post_status'=>'publish']);
o('pg', get_post($pg)->post_name);
// mime
$mm = wp_match_mime_types(array('image','video/mp4','application'), array('image/jpeg','image/png','video/mp4','video/ogg','application/pdf','text/plain')); ksort($mm); o('mime1', $mm); // key order follows asort() of uncomparable arrays: not ported
o('mime2', array(wp_post_mime_type_where('image'), wp_post_mime_type_where(array('image/jpeg','video/*','bogus')), wp_post_mime_type_where('image/*,audio','p'), wp_post_mime_type_where('*'), wp_post_mime_type_where('')));
o('extended', get_extended("Intro<!--more Read on-->Rest"));
o('extended2', get_extended("No more"));
o('upload', (function(){ $u = wp_upload_dir('2020/05', false); foreach($u as $k=>$v) if (is_string($v)) $u[$k]=str_replace(array(ABSPATH, home_url()), array('ABS/','HOME'), $v); return $u; })());
o('constrain', array(wp_constrain_dimensions(1200,800,300,300), wp_constrain_dimensions(100,50,300,300), wp_constrain_dimensions(1200,800,0,500), wp_constrain_dimensions(1000,1,333,0), image_constrain_size_for_editor(2000,1000,'large'), image_constrain_size_for_editor(2000,1000,'thumbnail'), image_constrain_size_for_editor(2000,1000,array(500,500))));
$rec = wp_get_recent_posts(array('numberposts'=>4)); o('recent', array(count($rec), nm($rec[0]['ID'])));
o('lastmod', array(nd(get_lastpostmodified('gmt')), nd(get_lastpostdate('blog','page'))));
o('stati', array(get_post_statuses(), get_page_statuses()));
o('fmtstr', array(get_post_format_strings(), get_post_format_slugs(), get_post_format_string('aside'), get_post_format_string('bogus')));
o('field2', array(get_post_field('post_content', $c1, 'edit'), get_post_field('guid', $c1, 'display') === get_post($c1)->guid, sanitize_post_field('post_content',"a & <b> \"q\"\n",1,'edit'), sanitize_post_field('post_excerpt',"a & <b> \"q\"\n",1,'edit'), sanitize_post_field('comment_status',"Op&en",1,'edit'), sanitize_post_field('post_status',"Pu Bl!sh",1,'db'), sanitize_post_field('post_mime_type',"image/PNG;x",1,'db'), sanitize_post_field('guid',"http://x.y/a b<c>",1,'db'), sanitize_post_field('menu_order',"12abc",1,'attribute')));
o('viewable', array(is_post_publicly_viewable($c1), is_post_publicly_viewable($pw), is_post_type_viewable('page'), is_post_type_viewable('wp_block'), is_post_status_viewable('private'), is_post_status_viewable('publish')));
o('types', array(get_post_types(array('public'=>true)), get_post_types(array('_builtin'=>false)), get_post_types(array('public'=>true,'show_in_rest'=>true),'names','or'), get_post_types_by_support('editor'), get_post_types(array('hierarchical'=>true, 'public'=>false), 'names', 'and')));
o('stati2', array(get_post_stati(array('internal'=>true)), get_post_stati(array('show_in_admin_status_list'=>true, 'protected'=>true),'names','or'), get_post_stati(array('public'=>true),'names','not')));
foreach ($out as $x) echo json_encode($x, JSON_UNESCAPED_UNICODE|JSON_UNESCAPED_SLASHES),"\n";
$wpdb->query('ROLLBACK');
