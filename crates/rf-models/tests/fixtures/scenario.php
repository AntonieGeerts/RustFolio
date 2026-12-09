global $wpdb; $wpdb->query('START TRANSACTION');
$out = array();
$L = array();
function nm($id){ global $L; if(isset($L[$id])) return $L[$id]; $p=get_post($id); return $p? 'x:'.$p->post_name : 'missing:'.$id; }
function names($pages){ return array_values(array_map(function($p){ return nm(is_object($p)?$p->ID:$p); }, (array)$pages)); }
function t($v){ return (is_int($v) && $v>1) ? 'ID' : $v; }
function nd($d){ return substr($d,0,10)===current_time('Y-m-d') || substr($d,0,10)===gmdate('Y-m-d') ? 'NOW' : $d; }
function delta($a,$b){ $r=array(); foreach($b as $k=>$v){ $r[$k]=(int)$v-(int)($a[$k]??0);} return $r; }
function o($k,$v){ global $out; $out[]=array($k,$v); }
$base_page=(array)wp_count_posts('page'); $base_att=(array)wp_count_attachments();
$ins = function($label,$arr) use (&$L){ $id = wp_insert_post($arr, true); if (is_wp_error($id)) { o("err:$label",$id->get_error_code()); return 0;} $L[$id]=$label; return $id; };
$top = $ins('top',['post_title'=>'Top','post_type'=>'page','post_status'=>'publish']);
$a = $ins('a',['post_title'=>'Alpha','post_type'=>'page','post_status'=>'publish','post_parent'=>$top,'menu_order'=>2]);
$b = $ins('b',['post_title'=>'Beta','post_type'=>'page','post_status'=>'publish','post_parent'=>$top,'menu_order'=>1]);
$c = $ins('c',['post_title'=>'Gamma','post_type'=>'page','post_status'=>'publish','post_parent'=>$a]);
$d = $ins('d',['post_title'=>'Alpha','post_type'=>'page','post_status'=>'publish','post_parent'=>$b]);
$e = $ins('e',['post_title'=>'Alpha','post_type'=>'page','post_status'=>'publish','post_parent'=>$top]);
$f = $ins('f',['post_title'=>'2','post_type'=>'page','post_status'=>'publish']);
$g = $ins('g',['post_title'=>'page3','post_type'=>'page','post_status'=>'publish']);
$h = $ins('h',['post_title'=>'Embed','post_type'=>'page','post_status'=>'private']);
$dr = $ins('dr',['post_title'=>'Drafty','post_type'=>'page','post_status'=>'draft','post_parent'=>$top]);
$pe = $ins('pe',['post_title'=>'Pend','post_type'=>'page','post_status'=>'pending','post_name'=>'Pending Slug']);
foreach ($L as $id=>$lab) { $p=get_post($id); o("slug:$lab", array($p->post_name,nm($p->post_parent),$p->menu_order,$p->post_status,$p->comment_status,$p->ping_status, $p->guid === home_url('/?page_id='.$id))); }
$mine = array_keys($L);
$only = function($pages) use ($mine){ return names(array_filter((array)$pages, function($p) use($mine){ return in_array($p->ID,$mine); })); };
o('gp:default', $only(get_pages()));
o('gp:child_of', names(get_pages(['child_of'=>$top])));
o('gp:parent', names(get_pages(['parent'=>$top])));
o('gp:parent_hier0', names(get_pages(['parent'=>$top,'hierarchical'=>0,'sort_column'=>'menu_order'])));
o('gp:child_of_menu', names(get_pages(['child_of'=>$top,'sort_column'=>'menu_order,post_title'])));
o('gp:exclude_tree', names(get_pages(['child_of'=>$top,'exclude_tree'=>$a])));
o('gp:exclude', names(get_pages(['child_of'=>$top,'exclude'=>"$b"])));
o('gp:desc', $only(get_pages(['hierarchical'=>0,'sort_column'=>'post_name','sort_order'=>'DESC'])));
o('gp:include', names(get_pages(['include'=>"$c,$a",'child_of'=>$top])));
o('gp:number', names(get_pages(['child_of'=>$top,'hierarchical'=>0,'number'=>2,'offset'=>1])));
o('gp:status', names(get_pages(['child_of'=>$top,'post_status'=>'publish,draft'])));
o('gp:badstatus', get_pages(['post_status'=>'nope']));
o('gp:badtype', get_pages(['post_type'=>'post']));
o('gp:parent_arr', names(get_pages(['parent'=>[$a,$b]])));
o('gp:authors', count($only(get_pages(['authors'=>'admin']))));
foreach (['top/alpha/gamma','top/alpha','alpha','top/beta/alpha','/top/alpha-2/','TOP/Alpha','top/beta/alpha/x'] as $path) { $p = get_page_by_path($path); o("path:$path", $p? nm($p->ID):null); }
o('anc', array_map('nm', get_post_ancestors($c)));
o('uri', get_page_uri($c));
// post_date ties (same second) make the default DESC order unstable: compare sorted.
$ch = names(get_children(['post_parent'=>$top])); sort($ch); o('children', $ch);
o('children_page', names(get_children(['post_parent'=>$top,'post_type'=>'page','post_status'=>'publish','orderby'=>'menu_order','order'=>'ASC'])));
// trash/untrash
wp_trash_post($a);
o('trash', array(get_post($a)->post_name, get_post_status($a), get_post_meta($a,'_wp_trash_meta_status',true), get_post_meta($a,'_wp_desired_post_slug',true)));
$a2 = $ins('a2',['post_title'=>'Alpha','post_type'=>'page','post_status'=>'publish','post_parent'=>$top]);
o('a2', get_post($a2)->post_name);
wp_untrash_post($a);
o('untrash', array(get_post($a)->post_name, get_post_status($a), metadata_exists('post',$a,'_wp_desired_post_slug')));
wp_update_post(['ID'=>$a,'post_status'=>'publish']);
o('republish', get_post($a)->post_name);
// trash a2 then publish a new 'alpha' sibling: trashed posts get suffix
wp_trash_post($a2);
o('trash2', get_post($a2)->post_name);
// delete top: children reparent
wp_delete_post($top, true);
o('after_delete', array_map('nm', array(get_post($b)->post_parent, get_post($e)->post_parent, get_post($c)->post_parent, get_post($dr)->post_parent)));
// parent loop
wp_update_post(['ID'=>$a,'post_parent'=>$c]);
o('loop', array_map('nm', array(get_post($a)->post_parent, get_post($c)->post_parent)));
// posts & revisions
$p1 = $ins('p1',['post_title'=>'Hello there','post_content'=>'Body','post_status'=>'publish']);
wp_update_post(['ID'=>$p1,'post_content'=>'Body 2']);
wp_update_post(['ID'=>$p1,'post_content'=>'Body 2  ']);
wp_update_post(['ID'=>$p1,'post_title'=>'Hello again']);
$revs = wp_get_post_revisions($p1);
o('revs', array(count($revs), array_values(array_map(function($r) use ($p1){return array($r->post_title,$r->post_content,str_replace("$p1-",'P-',$r->post_name),$r->post_status, $r->post_parent==$p1, nd($r->post_date));}, $revs))));
$ids = array_keys($revs); $last = end($ids);
wp_restore_post_revision($last);
o('restored', array(get_post($p1)->post_title, get_post($p1)->post_content, count(wp_get_post_revisions($p1))));
$lr = wp_get_latest_revision_id_and_total_count($p1); o('latest', array($lr['count'], $lr['latest_id']===$ids[0]));
o('slug_post', get_post($p1)->post_name);
$p2 = $ins('p2',['post_title'=>'Hello there','post_status'=>'publish']);
$p3 = $ins('p3',['post_title'=>'2024','post_status'=>'publish']);
$p4 = $ins('p4',['post_title'=>'feed','post_status'=>'future','post_date'=>'2099-01-01 10:00:00']);
$p5 = $ins('p5',['post_title'=>'Ünïcödé Tîtle & <b>bold</b>','post_status'=>'publish','post_excerpt'=>'x']);
$p6 = $ins('p6',['post_title'=>'','post_content'=>'','post_excerpt'=>'']);
$p7 = $ins('p7',['post_title'=>'Priv','post_status'=>'private','post_password'=>'secret']);
$p8 = $ins('p8',['post_title'=>'Pw','post_status'=>'publish','post_password'=>'secret','post_date'=>'2020-02-30 10:00:00']);
$p9 = $ins('p9',['post_title'=>'Date','post_status'=>'publish','post_date'=>'2020-02-03 10:00:00']);
$p10 = $ins('p10',['post_title'=>'GMT','post_status'=>'draft','post_date_gmt'=>'2021-05-06 07:08:09']);
foreach (['p2','p3','p4','p5','p7','p9','p10'] as $lab) { $id = array_search($lab,$L); $p=get_post($id); o("post:$lab", array($p->post_name,$p->post_status,nd($p->post_date),nd($p->post_date_gmt),$p->post_password,$p->post_title)); }
// meta
add_post_meta($p2,'k','v1'); add_post_meta($p2,'k','v2'); 
o('m1', array(add_post_meta($p2,'k','v3',true), get_post_meta($p2,'k'), get_post_meta($p2,'k',true)));
o('m2', array(update_post_meta($p2,'k','v9','v2'), get_post_meta($p2,'k')));
o('m3', array(t(update_post_meta($p2,'arr',array('a'=>1,'b'=>array(true,null,1.5)))), get_post_meta($p2,'arr',true), update_post_meta($p2,'arr',array('a'=>1,'b'=>array(true,null,1.5)))));
o('m4', array(t(update_post_meta($p2,'n',5)), update_post_meta($p2,'n',5), update_post_meta($p2,'n','5'), get_post_meta($p2,'n',true)));
o('m5', array(delete_post_meta($p2,'k','v1'), get_post_meta($p2,'k'), delete_post_meta($p2,'k'), get_post_meta($p2,'k'), delete_post_meta($p2,'k')));
o('m6', array(metadata_exists('post',$p2,'arr'), metadata_exists('post',$p2,'zzz'), get_post_meta($p2,'zzz'), get_post_meta($p2,'zzz',true)));
o('m7', array_keys(get_post_custom($p2)));
o('m8', array(get_post_custom_values('n',$p2), get_post_custom_keys($p2)));
o('m9', array(is_protected_meta('_x'), is_protected_meta(" _x"), is_protected_meta("\x01_x"), is_protected_meta("é_x"), is_protected_meta('x')));
o('m10', array(add_post_meta($p2,'0','zero'), update_post_meta($p2,'',1), add_post_meta(0,'a','b')));
$mid = add_post_meta($p2,'bymid','one');
o('m11', array(update_metadata_by_mid('post',$mid,array(1,2)), get_metadata_by_mid('post',$mid)->meta_value, update_metadata_by_mid('post',$mid,array(1,2),'renamed'), get_post_meta($p2,'renamed',true), delete_metadata_by_mid('post',$mid), get_metadata_by_mid('post',$mid)));
// sticky, formats
stick_post($p2); stick_post($p2); stick_post($p3); unstick_post($p2);
o('sticky', array(is_sticky($p2), is_sticky($p3)));
o('fmt', array(set_post_format($p2,'aside') ? true : false, get_post_format($p2), set_post_format($p2,'standard')?true:false, get_post_format($p2), set_post_format($p2,'bogus')?true:false, get_post_format($p2)));
// get_post_field
o('field', array(get_post_field('post_title',$p5,'display'), get_post_field('post_title',$p5,'attribute'), get_post_field('post_title',$p5,'js'), get_post_field('post_title',$p5,'edit'), get_post_field('post_parent',$p5,'attribute'), get_post_field('nope',$p5), get_post_field('n',$p2), array_map('nm',get_post_field('ancestors',$c, 'raw'))));
// count
o('count_page', delta($base_page,(array)wp_count_posts('page')));
o('trash_delete', array(wp_delete_post($p9) ? get_post_status($p9) : 'no', get_post_meta($p9,'_wp_trash_meta_status',true)));
// attachments
$att = wp_insert_attachment(['post_title'=>'Pic','post_mime_type'=>'image/jpeg','post_status'=>'publish'], '2024/01/pic.jpg', $p2);
$L[$att]='att';
wp_update_attachment_metadata($att, array('width'=>1200,'height'=>800,'file'=>'2024/01/pic.jpg','sizes'=>array('thumbnail'=>array('file'=>'pic-150x150.jpg','width'=>150,'height'=>150,'mime-type'=>'image/jpeg'),'medium'=>array('file'=>'pic-300x200.jpg','width'=>300,'height'=>200,'mime-type'=>'image/jpeg'),'large'=>array('file'=>'pic-1024x683.jpg','width'=>1024,'height'=>683,'mime-type'=>'image/jpeg'))));
$ap = get_post($att);
o('att', array($ap->post_name, $ap->post_status, $ap->post_parent==$p2, get_post_meta($att,'_wp_attached_file',true), str_replace(home_url(),'',wp_get_attachment_url($att)), $ap->guid===home_url('/?attachment_id='.$att)));
foreach (['thumbnail','medium','large','full',array(100,100),array(400,300),array(1100,500),'medium_large','bogus'] as $s) { $src = wp_get_attachment_image_src($att,$s); if ($src) $src[0]=str_replace(home_url(),'',$src[0]); o('src:'.json_encode($s), $src); }
o('isimg', array(wp_attachment_is_image($att), wp_attachment_is('video',$att), wp_attachment_is('image',$p2)));
o('thumb', array(set_post_thumbnail($p2,$att)?true:false, get_post_thumbnail_id($p2)==$att, has_post_thumbnail($p2), delete_post_thumbnail($p2), has_post_thumbnail($p2)));
o('count_att', delta($base_att,(array)wp_count_attachments()));
$att2 = wp_insert_attachment(['post_title'=>'Pic','post_mime_type'=>'image/jpeg'], '2024/01/pic.jpg');
o('att2', get_post($att2)->post_name);
$d = wp_delete_attachment($att, true); o('att_del', array((bool)$d, get_post($att)));
foreach($out as $x) echo json_encode($x, JSON_UNESCAPED_UNICODE|JSON_UNESCAPED_SLASHES),"\n";
$wpdb->query('ROLLBACK');
