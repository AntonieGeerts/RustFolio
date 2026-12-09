// Post-format term names (_post_format_get_term / _post_format_get_terms /
// _post_format_wp_get_object_terms). Run as `wp-php - < people_post_formats.php`
// (rolled back); output: people_post_formats_expected.txt.
global $wpdb; $wpdb->query('START TRANSACTION');
$out = array();
$p1 = wp_insert_post(array('post_title'=>'P1','post_status'=>'publish','post_author'=>1));
$p2 = wp_insert_post(array('post_title'=>'P2','post_status'=>'publish','post_author'=>1));
set_post_format($p1, 'aside'); set_post_format($p2, 'gallery');
$cat = wp_insert_term('post-format-video', 'category'); $cat = $cat['term_id'];
$out[] = array('format', get_post_format($p1), get_post_format($p2));
$names = function ($ts) { return array_map(function ($t) { return is_object($t) ? array($t->taxonomy, $t->slug, $t->name) : $t; }, array_values((array) $ts)); };
$out[] = array('all', $names(get_terms(array('taxonomy'=>'post_format','hide_empty'=>false))));
$out[] = array('names', get_terms(array('taxonomy'=>'post_format','hide_empty'=>false,'fields'=>'names')));
$out[] = array('mixed_names', get_terms(array('taxonomy'=>array('category','post_format'),'hide_empty'=>false,'fields'=>'names','orderby'=>'name')));
$out[] = array('mixed_all', $names(get_terms(array('taxonomy'=>array('category','post_format'),'hide_empty'=>false,'orderby'=>'name'))));
$out[] = array('slugs', get_terms(array('taxonomy'=>'post_format','hide_empty'=>false,'fields'=>'slugs')));
$out[] = array('id_name', array_values(get_terms(array('taxonomy'=>'post_format','hide_empty'=>false,'fields'=>'id=>name'))));
$out[] = array('cat_only', get_terms(array('taxonomy'=>'category','hide_empty'=>false,'fields'=>'names','orderby'=>'name')));
$out[] = array('obj_terms', $names(wp_get_object_terms(array($p1,$p2), 'post_format')));
$out[] = array('obj_names', wp_get_object_terms(array($p1,$p2), 'post_format', array('fields'=>'names')));
$out[] = array('the_terms', $names(get_the_terms($p1, 'post_format')));
$t = get_term_by('slug', 'post-format-aside', 'post_format');
$out[] = array('get_term_by', $t->name);
$out[] = array('get_term', get_term($t->term_id)->name, get_term($t->term_id, 'post_format')->name);
$out[] = array('cat_term', get_term($cat)->name);
$wpdb->query('ROLLBACK');
foreach ($out as $l) echo json_encode($l, JSON_UNESCAPED_SLASHES), "\n";
