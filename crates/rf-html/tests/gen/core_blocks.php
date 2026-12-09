<?php
// Captures raw (unprocessed) interactive core-block markup plus the store registered while
// rendering it, then appends cases to the Interactivity fixture (RF_OUT_CASES).
$blocks = array(
	'image-lightbox' => '<!-- wp:image {"lightbox":{"enabled":true},"id":1,"sizeSlug":"large"} --><figure class="wp-block-image size-large"><img src="http://127.0.0.1:8082/wp-content/uploads/x.jpg" alt="Alt &amp; text" class="wp-image-1"/><figcaption class="wp-element-caption">Caption</figcaption></figure><!-- /wp:image -->',
	'search-button-only' => '<!-- wp:search {"label":"Search","showLabel":false,"buttonText":"Search","buttonPosition":"button-only","buttonUseIcon":true,"isSearchFieldHidden":true} /-->',
	'search-default' => '<!-- wp:search {"label":"Search","buttonText":"Search"} /-->',
	'navigation-overlay' => '<!-- wp:navigation {"overlayMenu":"always","layout":{"type":"flex"}} --><!-- wp:navigation-link {"label":"Home","url":"http://example.com/","kind":"custom"} /--><!-- wp:navigation-submenu {"label":"More","url":"#","kind":"custom","openSubmenusOnClick":true} --><!-- wp:navigation-link {"label":"Sub","url":"http://example.com/sub","kind":"custom"} /--><!-- /wp:navigation-submenu --><!-- /wp:navigation -->',
	'navigation-mobile' => '<!-- wp:navigation {"overlayMenu":"mobile"} --><!-- wp:navigation-link {"label":"A","url":"http://example.com/a","kind":"custom"} /--><!-- /wp:navigation -->',
	'query-enhanced' => '<!-- wp:query {"queryId":7,"query":{"perPage":2,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","inherit":false},"enhancedPagination":true} --><div class="wp-block-query"><!-- wp:post-template --><!-- wp:post-title /--><!-- /wp:post-template --><!-- wp:query-pagination --><!-- wp:query-pagination-previous /--><!-- wp:query-pagination-numbers /--><!-- wp:query-pagination-next /--><!-- /wp:query-pagination --></div><!-- /wp:query -->',
	'file-pdf' => '<!-- wp:file {"id":2,"href":"http://127.0.0.1:8082/wp-content/uploads/doc.pdf","displayPreview":true} --><div class="wp-block-file"><object class="wp-block-file__embed" data="http://127.0.0.1:8082/wp-content/uploads/doc.pdf" type="application/pdf" style="width:100%;height:600px" aria-label="Embed of doc."></object><a id="wp-block-file--media-x" href="http://127.0.0.1:8082/wp-content/uploads/doc.pdf">doc</a><a href="http://127.0.0.1:8082/wp-content/uploads/doc.pdf" class="wp-block-file__button wp-element-button" download aria-describedby="wp-block-file--media-x">Download</a></div><!-- /wp:file -->',
	'details-accordion' => '<!-- wp:accordion --><div role="group" class="wp-block-accordion"><!-- wp:accordion-item --><div class="wp-block-accordion-item"><!-- wp:accordion-heading --><h3 class="wp-block-accordion-heading"><button class="wp-block-accordion-heading__toggle"><span class="wp-block-accordion-heading__toggle-title">Title</span><span class="wp-block-accordion-heading__toggle-icon" aria-hidden="true">+</span></button></h3><!-- /wp:accordion-heading --><!-- wp:accordion-panel --><div role="region" class="wp-block-accordion-panel"><!-- wp:paragraph --><p>Panel</p><!-- /wp:paragraph --></div><!-- /wp:accordion-panel --></div><!-- /wp:accordion-item --></div><!-- /wp:accordion -->',
);
$cases = json_decode( file_get_contents( getenv( 'RF_CASES' ) ), true );
foreach ( $blocks as $name => $markup ) {
	global $wp_interactivity;
	$wp_interactivity = new WP_Interactivity_API();
	add_filter( 'interactivity_process_directives', '__return_false' );
	$raw = do_blocks( $markup );
	remove_filter( 'interactivity_process_directives', '__return_false' );
	$data  = wp_interactivity()->filter_script_module_interactivity_data( array() );
	$case  = array( 'name' => $name, 'html' => $raw, 'state' => $data['state'] ?? new stdClass(), 'config' => $data['config'] ?? new stdClass(), 'derived' => array() );
	// Derived-state closures cannot be serialized; replace them by their evaluated values for the fixture.
	foreach ( ( $data['derivedStateClosures'] ?? array() ) as $ns => $paths ) {
		echo "note: $name has derived closures in $ns\n";
	}
	$cases[] = $case;
	echo $name, ': ', strlen( $raw ), " bytes\n";
}
file_put_contents( getenv( 'RF_CASES' ), json_encode( $cases, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE ) );
