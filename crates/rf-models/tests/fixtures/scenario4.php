global $wpdb; $wpdb->query('START TRANSACTION');
$out = array();
function o($k,$v){ global $out; $out[]=array($k,$v); }
$theme = get_stylesheet();
$t1 = wp_insert_post(array('post_type'=>'wp_template','post_status'=>'publish','post_title'=>'Single','post_name'=>'single','tax_input'=>array('wp_theme'=>array($theme))), true);
$t2 = wp_insert_post(array('post_type'=>'wp_template','post_status'=>'publish','post_title'=>'Single','post_name'=>'single','tax_input'=>array('wp_theme'=>array($theme))), true);
$t3 = wp_insert_post(array('post_type'=>'wp_template','post_status'=>'publish','post_title'=>'Single','post_name'=>'single','tax_input'=>array('wp_theme'=>array('othertheme'))), true);
$t4 = wp_insert_post(array('post_type'=>'wp_template_part','post_status'=>'publish','post_title'=>'Single','post_name'=>'single','tax_input'=>array('wp_theme'=>array($theme))), true);
o('tpl', array(get_post($t1)->post_name, get_post($t2)->post_name, get_post($t3)->post_name, get_post($t4)->post_name));
$p1 = wp_insert_post(array('post_type'=>'wp_template_part','post_status'=>'auto-draft','post_title'=>'','post_content'=>'x'), true);
$tp = get_post($p1);
o('part', array(strpos($tp->post_name,'custom_slug_')===0, strlen($tp->post_name), wp_list_pluck(get_the_terms($p1,'wp_theme'),'name') == array($theme)));
$fd = wp_get_font_dir(); foreach($fd as $k=>$v) if (is_string($v)) $fd[$k]=str_replace(array(rtrim(ABSPATH,'/'),home_url()),array('ABS','HOME'),$v);
o('fontdir', $fd);
$e = wp_insert_post(array('post_title'=>'Ent','post_content'=>'a &#128; b &#150; &#129;','post_excerpt'=>'&#153;','post_status'=>'draft'), true);
o('entities', array(get_post($e)->post_content, get_post($e)->post_excerpt));
foreach ($out as $x) echo json_encode($x, JSON_UNESCAPED_UNICODE|JSON_UNESCAPED_SLASHES),"\n";
$wpdb->query('ROLLBACK');
