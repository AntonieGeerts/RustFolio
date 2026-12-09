global $wpdb; $wpdb->query('START TRANSACTION');
$out = array();
function o($k,$v){ global $out; $out[]=array($k,$v); }
function norm($v){ if (is_array($v)) { foreach($v as $k=>$x) $v[$k]=norm($x); return $v; } if (is_string($v)) return str_replace(array(rtrim(ABSPATH,'/'), home_url(), site_url()), array('ABS','HOME','SITE'), $v); return $v; }
$up = function() { $u = wp_upload_dir('2021/07', false, true); return norm($u); };
o('u0', $up());
update_option('uploads_use_yearmonth_folders', 0); o('u1', $up());
update_option('upload_path', 'files/up'); o('u2', $up());
update_option('upload_path', '/tmp/abs/up'); o('u3', $up());
update_option('upload_url_path', 'http://cdn.example.com/up/'); o('u4', $up());
update_option('upload_path', 'wp-content/uploads'); update_option('upload_url_path', ''); o('u5', $up());
update_option('uploads_use_yearmonth_folders', 1);
$a = wp_insert_attachment(['post_title'=>'Song','post_mime_type'=>'audio/mpeg'], ABSPATH.'wp-content/uploads/2020/01/song.mp3');
o('a1', norm(array(get_post_meta($a,'_wp_attached_file',true), get_attached_file($a), wp_get_attachment_url($a), wp_attachment_is('audio',$a), wp_attachment_is('image',$a), wp_attachment_is_image($a), wp_get_attachment_image_src($a), image_downsize($a))));
$b = wp_insert_attachment(['post_title'=>'Ext','post_mime_type'=>'image/gif','guid'=>'http://elsewhere.test/x.gif'], '/srv/other/x.gif');
o('b1', norm(array(get_post_meta($b,'_wp_attached_file',true), get_attached_file($b), wp_get_attachment_url($b), get_post($b)->guid, wp_attachment_is_image($b), wp_get_attachment_image_src($b,'full'))));
$c = wp_insert_attachment(['post_title'=>'Pdf','post_mime_type'=>'application/pdf','post_excerpt'=>'A caption'], 'docs/file.pdf');
wp_update_attachment_metadata($c, array('filesize'=>123, 'sizes'=>array('full'=>array('file'=>'file-pdf.jpg','width'=>800,'height'=>1000,'mime-type'=>'image/jpeg'), 'thumbnail'=>array('file'=>'file-pdf-116x150.jpg','width'=>116,'height'=>150,'mime-type'=>'image/jpeg'))));
o('c1', norm(array(wp_get_attachment_url($c), wp_get_attachment_caption($c), wp_attachment_is('image',$c), wp_get_attachment_image_src($c,'thumbnail'), wp_get_attachment_image_src($c,'full'), wp_get_attachment_image_src($c,'medium'), wp_get_attachment_image_src($c,array(50,50)))));
$d = wp_insert_attachment(['post_title'=>'Img','post_mime_type'=>'image/jpeg'], '2022/02/img.jpg');
wp_update_attachment_metadata($d, array('width'=>2000,'height'=>1500,'file'=>'2022/02/img.jpg','sizes'=>array('medium'=>array('file'=>'img-300x225.jpg','width'=>300,'height'=>225,'mime-type'=>'image/jpeg'),'thumbnail'=>array('file'=>'img-150x150.jpg','width'=>150,'height'=>150,'mime-type'=>'image/jpeg'), 'custom'=>array('file'=>'img-640x480.jpg','width'=>640,'height'=>480,'mime-type'=>'image/jpeg'))));
foreach (array(array(640,480), array(600,450), array(320,240), array(300,300), array(150,100), array(10,10), array(2000,2000), 'custom', 'large', 'medium_large', 'post-thumbnail') as $s) { o('d:'.json_encode($s), norm(array(wp_get_attachment_image_src($d,$s), image_get_intermediate_size($d,$s)))); }
o('subsizes', wp_get_registered_image_subsizes());
o('meta_unf', array(wp_get_attachment_metadata($d,true)['file'], wp_get_attachment_metadata(999999)));
$e = wp_insert_attachment(['post_title'=>'Vid','post_mime_type'=>'video/mp4','post_status'=>'private','post_parent'=>0], '2022/02/movie.MP4');
o('e1', array(get_post($e)->post_status, wp_attachment_is('video',$e), get_post($e)->post_name));
o('del', array((bool)wp_delete_attachment($c), get_post($c) ? get_post($c)->post_status : null));
o('del2', array((bool)wp_delete_attachment($d, true), get_post($d)));
foreach ($out as $x) echo json_encode($x, JSON_UNESCAPED_UNICODE|JSON_UNESCAPED_SLASHES),"\n";
$wpdb->query('ROLLBACK');
