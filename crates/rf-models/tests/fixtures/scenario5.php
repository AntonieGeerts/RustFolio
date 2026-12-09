global $wpdb; $wpdb->query('START TRANSACTION');
$out = array();
function o($k,$v){ global $out; $out[]=array($k,$v); }
function n($v){ $s=site_url(); if (is_array($v)) return array_map('n',$v); return is_string($v)?str_replace($s,'SITE',$v):$v; }
foreach (array('video/mp4','audio','application/pdf','application/zip','text/plain','text/csv','image/png','application/x-unknown','','spreadsheet','interactive','application/javascript') as $m) {
  o('icon:'.$m, n(wp_mime_type_icon($m, '.svg')));
}
$a = wp_insert_attachment(array('post_title'=>'Song','post_mime_type'=>'audio/mpeg'), 'song.mp3');
$b = wp_insert_attachment(array('post_title'=>'Sheet','post_mime_type'=>'application/vnd.ms-excel'), 'data.xls');
$c = wp_insert_attachment(array('post_title'=>'Odd','post_mime_type'=>'application/octet-stream'), 'thing.weird');
o('id:a', n(wp_mime_type_icon($a, 'svg')));
o('id:b', n(wp_mime_type_icon($b, '.svg')));
o('id:c', n(wp_mime_type_icon($c, '.svg')));
o('id:none', n(wp_mime_type_icon(999999, '.svg')));
o('src:a', n(wp_get_attachment_image_src($a, 'thumbnail', true)));
o('src:a:noicon', wp_get_attachment_image_src($a, 'thumbnail', false));
o('src:c', n(wp_get_attachment_image_src($c, 'medium', true)));
o('png:cached', n(wp_mime_type_icon('audio/ogg', '.png')));
foreach ($out as $x) echo json_encode($x, JSON_UNESCAPED_UNICODE|JSON_UNESCAPED_SLASHES),"\n";
$wpdb->query('ROLLBACK');
