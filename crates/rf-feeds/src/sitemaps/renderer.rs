//! `WP_Sitemaps_Renderer` (sitemaps/class-wp-sitemaps-renderer.php).
//!
//! WordPress builds the documents with `SimpleXMLElement::addChild()` and serializes them
//! with `asXML()` (libxml2). [`SimpleXml`] reproduces that output: the XML declaration is
//! normalized to `<?xml version="1.0" encoding="UTF-8"?>`, the stylesheet processing
//! instruction and the root element each end with a newline, child values are parsed for
//! entity / character references (`&#038;` from `esc_url()` becomes `&`, then `&amp;` on
//! output) and text is escaped like libxml2 (`&`, `<`, `>`, `\r`).

use rf_core::hooks::apply_filters_str;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use rf_formatting::escape::{esc_url, esc_xml};
use rf_l10n::__;

/// `WP_Sitemaps_Renderer::get_sitemap_stylesheet_url()`.
pub fn get_sitemap_stylesheet_url(ctx: &Ctx) -> String {
    let url = if super::using_permalinks(ctx) {
        rf_core::links::home_url(ctx, "/wp-sitemap.xsl")
    } else {
        rf_core::links::home_url(ctx, "/?sitemap-stylesheet=sitemap")
    };
    apply_filters_str(ctx, "wp_sitemaps_stylesheet_url", url, &[])
}

/// `WP_Sitemaps_Renderer::get_sitemap_index_stylesheet_url()`.
pub fn get_sitemap_index_stylesheet_url(ctx: &Ctx) -> String {
    let url = if super::using_permalinks(ctx) {
        rf_core::links::home_url(ctx, "/wp-sitemap-index.xsl")
    } else {
        rf_core::links::home_url(ctx, "/?sitemap-stylesheet=index")
    };
    apply_filters_str(ctx, "wp_sitemaps_stylesheet_index_url", url, &[])
}

/// `new WP_Sitemaps_Renderer()`: the two `<?xml-stylesheet ?>` instructions.
#[derive(Clone, Default)]
pub struct SitemapsRenderer {
    pub stylesheet: String,
    pub stylesheet_index: String,
}

impl SitemapsRenderer {
    pub fn new(ctx: &Ctx) -> SitemapsRenderer {
        let pi = |url: String| {
            if url.is_empty() {
                String::new()
            } else {
                format!(
                    "<?xml-stylesheet type=\"text/xsl\" href=\"{}\" ?>",
                    esc_url(ctx, &url)
                )
            }
        };
        SitemapsRenderer {
            stylesheet: pi(get_sitemap_stylesheet_url(ctx)),
            stylesheet_index: pi(get_sitemap_index_stylesheet_url(ctx)),
        }
    }

    /// `render_index( $sitemaps )`.
    pub fn render_index(&self, ctx: &Ctx, sitemaps: &[Value]) {
        ctx.header("Content-Type", "application/xml; charset=UTF-8");
        let xml = self.get_sitemap_index_xml(ctx, sitemaps);
        if !xml.is_empty() {
            ctx.echo(&xml);
        }
    }

    /// `get_sitemap_index_xml( $sitemaps )`.
    pub fn get_sitemap_index_xml(&self, ctx: &Ctx, sitemaps: &[Value]) -> String {
        let mut doc = SimpleXml::new(
            &self.stylesheet_index,
            "sitemapindex",
            "http://www.sitemaps.org/schemas/sitemap/0.9",
        );
        for entry in sitemaps {
            let mut children = Vec::new();
            for (name, value) in entries(entry) {
                if name == "loc" {
                    children.push((name, esc_url(ctx, &to_php_string(&value))));
                } else if name == "lastmod" {
                    children.push((name, esc_xml(ctx, &to_php_string(&value))));
                } else {
                    let msg = rf_core::util::sprintf(
                        &__(
                            ctx,
                            "Fields other than %s are not currently supported for the sitemap index.",
                            "default",
                        ),
                        &["loc,lastmod"],
                    );
                    tracing::warn!(
                        "_doing_it_wrong: WP_Sitemaps_Renderer::get_sitemap_index_xml: {msg} (5.5.0)"
                    );
                }
            }
            doc.add("sitemap", children);
        }
        doc.as_xml()
    }

    /// `render_sitemap( $url_list )`.
    pub fn render_sitemap(&self, ctx: &Ctx, url_list: &[Value]) {
        ctx.header("Content-Type", "application/xml; charset=UTF-8");
        let xml = self.get_sitemap_xml(ctx, url_list);
        if !xml.is_empty() {
            ctx.echo(&xml);
        }
    }

    /// `get_sitemap_xml( $url_list )`.
    pub fn get_sitemap_xml(&self, ctx: &Ctx, url_list: &[Value]) -> String {
        let mut doc = SimpleXml::new(
            &self.stylesheet,
            "urlset",
            "http://www.sitemaps.org/schemas/sitemap/0.9",
        );
        for item in url_list {
            let mut children = Vec::new();
            for (name, value) in entries(item) {
                if name == "loc" {
                    children.push((name, esc_url(ctx, &to_php_string(&value))));
                } else if ["lastmod", "changefreq", "priority"].contains(&name.as_str()) {
                    children.push((name, esc_xml(ctx, &to_php_string(&value))));
                } else {
                    let msg = rf_core::util::sprintf(
                        &__(
                            ctx,
                            "Fields other than %s are not currently supported for sitemaps.",
                            "default",
                        ),
                        &["loc,lastmod,changefreq,priority"],
                    );
                    tracing::warn!(
                        "_doing_it_wrong: WP_Sitemaps_Renderer::get_sitemap_xml: {msg} (5.5.0)"
                    );
                }
            }
            doc.add("url", children);
        }
        doc.as_xml()
    }
}

/// `foreach ( $entry as $name => $value )` over an entry (object or list).
fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// The subset of `SimpleXMLElement` the renderer uses: a root element with one level of
/// children, each holding text-only grandchildren.
pub struct SimpleXml {
    pi: String,
    root: String,
    ns: String,
    children: Vec<(String, Vec<(String, String)>)>,
}

impl SimpleXml {
    /// `new SimpleXMLElement( '<?xml version="1.0" encoding="UTF-8" ?>' . $pi . "<$root xmlns=\"$ns\" />" )`.
    pub fn new(pi: &str, root: &str, ns: &str) -> SimpleXml {
        SimpleXml {
            pi: pi.to_string(),
            root: root.to_string(),
            ns: ns.to_string(),
            children: Vec::new(),
        }
    }

    /// `$root->addChild( $name )` followed by `->addChild( $k, $v )` for each value.
    pub fn add(&mut self, name: &str, values: Vec<(String, String)>) {
        self.children.push((name.to_string(), values));
    }

    /// `asXML()`.
    pub fn as_xml(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        if !self.pi.is_empty() {
            out.push_str(&self.pi);
            out.push('\n');
        }
        out.push_str(&format!("<{} xmlns=\"{}\"", self.root, self.ns));
        if self.children.is_empty() {
            out.push_str("/>\n");
            return out;
        }
        out.push('>');
        for (name, values) in &self.children {
            if values.is_empty() {
                out.push_str(&format!("<{name}/>"));
                continue;
            }
            out.push_str(&format!("<{name}>"));
            for (k, v) in values {
                let text = xml_text_content(v);
                if text.is_empty() {
                    out.push_str(&format!("<{k}/>"));
                } else {
                    out.push_str(&format!("<{k}>{text}</{k}>"));
                }
            }
            out.push_str(&format!("</{name}>"));
        }
        out.push_str(&format!("</{}>\n", self.root));
        out
    }
}

/// What libxml2 2.9 writes for the text given to `addChild( $name, $value )` of a UTF-8
/// document: [`rf_formatting::libxml::simplexml_text`] without `ascii`.
pub fn xml_text_content(value: &str) -> String {
    rf_formatting::libxml::simplexml_text(value, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplexml_output() {
        let mut d = SimpleXml::new(
            "<?xml-stylesheet type=\"text/xsl\" href=\"http://x/?a=1&#038;b\" ?>",
            "urlset",
            "ns",
        );
        d.add(
            "url",
            vec![
                ("loc".into(), "http://x/?a=1&#038;b=2".into()),
                ("lastmod".into(), "".into()),
            ],
        );
        assert_eq!(
            d.as_xml(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<?xml-stylesheet type=\"text/xsl\" href=\"http://x/?a=1&#038;b\" ?>\n<urlset xmlns=\"ns\"><url><loc>http://x/?a=1&amp;b=2</loc><lastmod/></url></urlset>\n"
        );
        let e = SimpleXml::new("", "sitemapindex", "ns");
        assert_eq!(
            e.as_xml(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"ns\"/>\n"
        );
        assert_eq!(
            xml_text_content("a&#039;b&lt;c&gt;&nbsp;\r"),
            "a'b&lt;c&gt;&nbsp;&#13;"
        );
        assert_eq!(xml_text_content("x&#X41;y&#12a;z&#0;&#x;&;"), "xX41;ya;z");
        assert_eq!(xml_text_content("a&b"), "");
        assert_eq!(xml_text_content("a&x;b&c"), "a&x;");
        assert_eq!(xml_text_content("&&#0;"), "&#0;");
    }
}
