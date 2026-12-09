//! `WP_Rewrite` (wp-includes/class-wp-rewrite.php).
//!
//! One instance lives in the per-request state (see [`crate::state`]); use
//! [`crate::state::wp_rewrite`] / [`crate::state::with_wp_rewrite`] to reach it. Methods that
//! run hooks or read options take the request context.

use crate::constants::*;
use crate::util::{Rules, merge, one, rules_from_value, rules_to_value, str_replace_arr};
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, do_action_ref};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};

/// One `$wp_rewrite->extra_permastructs` entry (`add_permastruct()` args + `struct`).
#[derive(Debug, Clone, PartialEq)]
pub struct Permastruct {
    pub with_front: bool,
    pub ep_mask: i64,
    pub paged: bool,
    pub feed: bool,
    pub forcomments: bool,
    pub walk_dirs: bool,
    pub endpoints: bool,
    pub struct_: String,
}

impl Permastruct {
    /// The PHP array (`json_encode( $wp_rewrite->extra_permastructs[ $name ] )`).
    pub fn to_value(&self) -> Value {
        json!({
            "with_front": self.with_front, "ep_mask": self.ep_mask, "paged": self.paged, "feed": self.feed,
            "forcomments": self.forcomments, "walk_dirs": self.walk_dirs, "endpoints": self.endpoints,
            "struct": self.struct_,
        })
    }
}

/// One registered endpoint (`$wp_rewrite->endpoints[] = array( $places, $name, $query_var )`).
#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    pub places: i64,
    pub name: String,
    /// The query var (empty string when registered with `$query_var = false`).
    pub query_var: String,
}

/// `WP_Rewrite`.
#[derive(Debug, Clone)]
pub struct WpRewrite {
    pub permalink_structure: String,
    pub use_trailing_slashes: bool,
    pub author_base: String,
    pub author_structure: Option<String>,
    pub date_structure: Option<String>,
    pub page_structure: Option<String>,
    pub search_base: String,
    pub search_structure: Option<String>,
    pub comments_base: String,
    pub pagination_base: String,
    pub comments_pagination_base: String,
    pub feed_base: String,
    pub comment_feed_structure: Option<String>,
    pub feed_structure: Option<String>,
    pub front: String,
    pub root: String,
    pub index: String,
    /// `'matches'` when generating rules to be stored in the option, `''` for mod_rewrite.
    pub matches: String,
    /// The rules (`$wp_rewrite->rules`); `None` before they were loaded/generated.
    pub rules: Option<Rules>,
    pub extra_rules: Rules,
    pub extra_rules_top: Rules,
    pub non_wp_rules: Rules,
    pub extra_permastructs: indexmap::IndexMap<String, Permastruct>,
    pub endpoints: Vec<Endpoint>,
    pub use_verbose_rules: bool,
    pub use_verbose_page_rules: bool,
    pub rewritecode: Vec<String>,
    pub rewritereplace: Vec<String>,
    pub queryreplace: Vec<String>,
    pub feeds: Vec<String>,
}

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// `substr( $s, 0, strpos( $s, '%' ) )` (empty when there is no `%`).
fn front_of(s: &str) -> String {
    match s.find('%') {
        Some(i) => s[..i].to_string(),
        None => String::new(),
    }
}

/// `preg_match_all( '/%.+?%/', $s )` tokens.
pub fn rewrite_tokens(s: &str) -> Vec<String> {
    static RE: once_cell::sync::Lazy<regex::bytes::Regex> =
        once_cell::sync::Lazy::new(|| regex::bytes::Regex::new(r"(?-u)%.+?%").expect("static regex"));
    RE.find_iter(s.as_bytes()).map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned()).collect()
}

impl Default for WpRewrite {
    fn default() -> Self {
        WpRewrite {
            permalink_structure: String::new(),
            use_trailing_slashes: false,
            author_base: "author".into(),
            author_structure: None,
            date_structure: None,
            page_structure: None,
            search_base: "search".into(),
            search_structure: None,
            comments_base: "comments".into(),
            pagination_base: "page".into(),
            comments_pagination_base: "comment-page".into(),
            feed_base: "feed".into(),
            comment_feed_structure: None,
            feed_structure: None,
            front: String::new(),
            root: String::new(),
            index: "index.php".into(),
            matches: String::new(),
            rules: None,
            extra_rules: Rules::new(),
            extra_rules_top: Rules::new(),
            non_wp_rules: Rules::new(),
            extra_permastructs: indexmap::IndexMap::new(),
            endpoints: Vec::new(),
            use_verbose_rules: false,
            use_verbose_page_rules: true,
            rewritecode: strs(&[
                "%year%", "%monthnum%", "%day%", "%hour%", "%minute%", "%second%", "%postname%", "%post_id%", "%author%",
                "%pagename%", "%search%",
            ]),
            rewritereplace: strs(&[
                "([0-9]{4})",
                "([0-9]{1,2})",
                "([0-9]{1,2})",
                "([0-9]{1,2})",
                "([0-9]{1,2})",
                "([0-9]{1,2})",
                "([^/]+)",
                "([0-9]+)",
                "([^/]+)",
                "([^/]+?)",
                "(.+)",
            ]),
            queryreplace: strs(&[
                "year=", "monthnum=", "day=", "hour=", "minute=", "second=", "name=", "p=", "author_name=", "pagename=",
                "s=",
            ]),
            feeds: strs(&["feed", "rdf", "rss", "rss2", "atom"]),
        }
    }
}

impl WpRewrite {
    /// `new WP_Rewrite()` (runs `init()`).
    pub fn new(ctx: &Ctx) -> Self {
        let mut r = WpRewrite::default();
        r.init(ctx);
        r
    }

    /// A rewrite object for an explicit structure (no options read), for tests and tools.
    pub fn with_structure(permalink_structure: &str) -> Self {
        let mut r = WpRewrite::default();
        r.init_with(permalink_structure);
        r
    }

    /// `WP_Rewrite::using_permalinks()`.
    pub fn using_permalinks(&self) -> bool {
        !self.permalink_structure.is_empty()
    }

    /// `WP_Rewrite::using_index_permalinks()`.
    pub fn using_index_permalinks(&self) -> bool {
        if self.permalink_structure.is_empty() {
            return false;
        }
        let p = format!("^/*{}", self.index);
        crate::preg::preg_test(&p, &self.permalink_structure)
    }

    /// `WP_Rewrite::using_mod_rewrite_permalinks()`.
    pub fn using_mod_rewrite_permalinks(&self) -> bool {
        self.using_permalinks() && !self.using_index_permalinks()
    }

    /// `WP_Rewrite::preg_index( $number )`.
    pub fn preg_index(&self, number: usize) -> String {
        if self.matches.is_empty() { format!("${number}") } else { format!("${}[{number}]", self.matches) }
    }

    /// `WP_Rewrite::page_uri_index()`: (page URI → ID, attachment URI → ID), children first.
    pub fn page_uri_index(&self, ctx: &Ctx) -> rf_core::RfResult<(Rules, Rules)> {
        let db = ctx.db();
        let posts_t = db.posts();
        let rows = db.get_results(
            &format!("SELECT ID, post_name, post_parent FROM {posts_t} WHERE post_type = 'page' AND post_status != 'auto-draft'"),
            (),
        )?;
        let pages: Vec<rf_models::Post> = rows
            .iter()
            .map(|r| rf_models::Post {
                id: r.u64("ID"),
                post_name: r.s("post_name").to_string(),
                post_parent: r.u64("post_parent"),
                ..Default::default()
            })
            .collect();
        let hier = rf_models::posts::get_page_hierarchy(&pages, 0);
        let mut page_uris = Rules::new();
        let mut attach_uris = Rules::new();
        for (id, _) in hier.iter().rev() {
            let uri = rf_models::posts::get_page_uri(ctx, *id)?.unwrap_or_default();
            let att = db.get_results(
                &format!("SELECT ID, post_name, post_parent FROM {posts_t} WHERE post_type = 'attachment' AND post_parent = ?"),
                (*id,),
            )?;
            for a in att {
                let au = rf_models::posts::get_page_uri(ctx, a.u64("ID"))?.unwrap_or_default();
                attach_uris.insert(au, a.u64("ID").to_string());
            }
            page_uris.insert(uri, id.to_string());
        }
        Ok((page_uris, attach_uris))
    }

    /// `WP_Rewrite::page_rewrite_rules()`.
    pub fn page_rewrite_rules(&mut self, ctx: &Ctx) -> Rules {
        self.add_rewrite_tag("%pagename%", "(.?.+?)", "pagename=");
        let ps = self.get_page_permastruct().unwrap_or_default();
        self.generate_rewrite_rules(ctx, &ps, EP_PAGES, true, true, false, false, true)
    }

    /// `WP_Rewrite::get_date_permastruct()` (`None` = PHP false).
    pub fn get_date_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.date_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.date_structure = Some(String::new());
            return None;
        }
        let endians = ["%year%/%monthnum%/%day%", "%day%/%monthnum%/%year%", "%monthnum%/%day%/%year%"];
        let mut date_endian = "";
        for e in endians {
            if self.permalink_structure.contains(e) {
                date_endian = e;
                break;
            }
        }
        if date_endian.is_empty() {
            date_endian = "%year%/%monthnum%/%day%";
        }
        let mut front = self.front.clone();
        for (i, token) in rewrite_tokens(&self.permalink_structure).iter().enumerate() {
            if token == "%post_id%" && i < 3 {
                front.push_str("date/");
                break;
            }
        }
        let s = format!("{front}{date_endian}");
        self.date_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::get_year_permastruct()`.
    pub fn get_year_permastruct(&mut self) -> Option<String> {
        let s = self.get_date_permastruct().filter(|s| !s.is_empty())?;
        let s = s.replace("%monthnum%", "").replace("%day%", "");
        Some(collapse_slashes(&s))
    }

    /// `WP_Rewrite::get_month_permastruct()`.
    pub fn get_month_permastruct(&mut self) -> Option<String> {
        let s = self.get_date_permastruct().filter(|s| !s.is_empty())?;
        Some(collapse_slashes(&s.replace("%day%", "")))
    }

    /// `WP_Rewrite::get_day_permastruct()`.
    pub fn get_day_permastruct(&mut self) -> Option<String> {
        self.get_date_permastruct()
    }

    /// `WP_Rewrite::get_category_permastruct()`.
    pub fn get_category_permastruct(&self) -> Option<String> {
        self.get_extra_permastruct("category")
    }

    /// `WP_Rewrite::get_tag_permastruct()`.
    pub fn get_tag_permastruct(&self) -> Option<String> {
        self.get_extra_permastruct("post_tag")
    }

    /// `WP_Rewrite::get_extra_permastruct( $name )`.
    pub fn get_extra_permastruct(&self, name: &str) -> Option<String> {
        if self.permalink_structure.is_empty() {
            return None;
        }
        self.extra_permastructs.get(name).map(|p| p.struct_.clone())
    }

    /// `WP_Rewrite::get_author_permastruct()`.
    pub fn get_author_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.author_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.author_structure = Some(String::new());
            return None;
        }
        let s = format!("{}{}/%author%", self.front, self.author_base);
        self.author_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::get_search_permastruct()`.
    pub fn get_search_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.search_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.search_structure = Some(String::new());
            return None;
        }
        let s = format!("{}{}/%search%", self.root, self.search_base);
        self.search_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::get_page_permastruct()`.
    pub fn get_page_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.page_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.page_structure = Some(String::new());
            return None;
        }
        let s = format!("{}%pagename%", self.root);
        self.page_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::get_feed_permastruct()`.
    pub fn get_feed_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.feed_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.feed_structure = Some(String::new());
            return None;
        }
        let s = format!("{}{}/%feed%", self.root, self.feed_base);
        self.feed_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::get_comment_feed_permastruct()`.
    pub fn get_comment_feed_permastruct(&mut self) -> Option<String> {
        if let Some(s) = &self.comment_feed_structure {
            return Some(s.clone());
        }
        if self.permalink_structure.is_empty() {
            self.comment_feed_structure = Some(String::new());
            return None;
        }
        let s = format!("{}{}/{}/%feed%", self.root, self.comments_base, self.feed_base);
        self.comment_feed_structure = Some(s.clone());
        Some(s)
    }

    /// `WP_Rewrite::add_rewrite_tag( $tag, $regex, $query )`.
    pub fn add_rewrite_tag(&mut self, tag: &str, regex: &str, query: &str) {
        if let Some(pos) = self.rewritecode.iter().position(|t| t == tag) {
            self.rewritereplace[pos] = regex.to_string();
            self.queryreplace[pos] = query.to_string();
        } else {
            self.rewritecode.push(tag.to_string());
            self.rewritereplace.push(regex.to_string());
            self.queryreplace.push(query.to_string());
        }
    }

    /// `WP_Rewrite::remove_rewrite_tag( $tag )`.
    pub fn remove_rewrite_tag(&mut self, tag: &str) {
        if let Some(pos) = self.rewritecode.iter().position(|t| t == tag) {
            self.rewritecode.remove(pos);
            self.rewritereplace.remove(pos);
            self.queryreplace.remove(pos);
        }
    }

    /// `WP_Rewrite::generate_rewrite_rules( $permalink_structure, $ep_mask, $paged, $feed,
    /// $forcomments, $walk_dirs, $endpoints )`.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_rewrite_rules(
        &self,
        ctx: &Ctx,
        permalink_structure: &str,
        ep_mask: i64,
        paged: bool,
        feed: bool,
        forcomments: bool,
        walk_dirs: bool,
        endpoints: bool,
    ) -> Rules {
        let mut feedregex2 = String::new();
        for f in &self.feeds {
            feedregex2.push_str(f);
            feedregex2.push('|');
        }
        let feedregex2 = format!("({})/?$", feedregex2.trim_matches('|'));
        let feedregex = format!("{}/{}", self.feed_base, feedregex2);
        let trackbackregex = "trackback/?$";
        let pageregex = format!("{}/?([0-9]{{1,}})/?$", self.pagination_base);
        let commentregex = format!("{}-([0-9]{{1,}})/?$", self.comments_pagination_base);
        let embedregex = "embed/?$";

        // $ep_query_append: epmatch => (places, epquery)
        let mut ep_query_append: indexmap::IndexMap<String, (i64, String)> = indexmap::IndexMap::new();
        if endpoints {
            for ep in &self.endpoints {
                let epmatch = format!("{}(/(.*))?/?$", ep.name);
                let epquery = format!("&{}=", ep.query_var);
                ep_query_append.insert(epmatch, (ep.places, epquery));
            }
        }

        let front = front_of(permalink_structure);
        let tokens = rewrite_tokens(permalink_structure);
        let index = &self.index;

        let mut queries: Vec<String> = Vec::with_capacity(tokens.len());
        for (i, tok) in tokens.iter().enumerate() {
            let mut q = if i > 0 { format!("{}&", queries[i - 1]) } else { String::new() };
            q.push_str(&str_replace_arr(tok, &self.rewritecode, &self.queryreplace));
            q.push_str(&self.preg_index(i + 1));
            queries.push(q);
        }

        let mut structure = permalink_structure.to_string();
        if front != "/" && !front.is_empty() {
            structure = structure.replace(&front, "");
        }
        let structure = structure.trim_matches('/').to_string();
        let dirs: Vec<String> =
            if walk_dirs { structure.split('/').map(str::to_string).collect() } else { vec![structure.clone()] };
        let front = front.trim_start_matches('/').to_string();

        let page_on_front = get_option(ctx, "page_on_front");
        let page_on_front_set = truthy(&page_on_front);
        let page_on_front_s = rf_core::php::to_php_string(&page_on_front);

        let mut post_rewrite = Rules::new();
        let mut struct_ = front.clone();
        let mut custom_types: Option<Vec<String>> = None;

        for dir in &dirs {
            struct_.push_str(dir);
            struct_.push('/');
            struct_ = struct_.trim_start_matches('/').to_string();
            let mut match_ = str_replace_arr(&struct_, &self.rewritecode, &self.rewritereplace);
            let num_toks = rewrite_tokens(&struct_).len();
            let mut query = if num_toks > 0 { queries.get(num_toks - 1).cloned().unwrap_or_default() } else { String::new() };
            let ep_mask_specific = match dir.as_str() {
                "%year%" => EP_YEAR,
                "%monthnum%" => EP_MONTH,
                "%day%" => EP_DAY,
                _ => EP_NONE,
            };
            let pagematch = format!("{match_}{pageregex}");
            let pagequery = format!("{index}?{query}&paged={}", self.preg_index(num_toks + 1));
            let commentmatch = format!("{match_}{commentregex}");
            let commentquery = format!("{index}?{query}&cpage={}", self.preg_index(num_toks + 1));
            let (rootcommentmatch, rootcommentquery) = if page_on_front_set {
                (
                    format!("{match_}{commentregex}"),
                    format!("{index}?{query}&page_id={page_on_front_s}&cpage={}", self.preg_index(num_toks + 1)),
                )
            } else {
                (String::new(), String::new())
            };
            let feedmatch = format!("{match_}{feedregex}");
            let mut feedquery = format!("{index}?{query}&feed={}", self.preg_index(num_toks + 1));
            let feedmatch2 = format!("{match_}{feedregex2}");
            let mut feedquery2 = format!("{index}?{query}&feed={}", self.preg_index(num_toks + 1));
            let embedmatch = format!("{match_}{embedregex}");
            let embedquery = format!("{index}?{query}&embed=true");
            if forcomments {
                feedquery.push_str("&withcomments=1");
                feedquery2.push_str("&withcomments=1");
            }
            let mut rewrite = Rules::new();
            if feed {
                rewrite.insert(feedmatch, feedquery);
                rewrite.insert(feedmatch2, feedquery2);
                rewrite.insert(embedmatch, embedquery);
            }
            if paged {
                rewrite = merge(&rewrite, &one(pagematch, pagequery));
            }
            if EP_PAGES & ep_mask != 0 || EP_PERMALINK & ep_mask != 0 {
                rewrite = merge(&rewrite, &one(commentmatch, commentquery));
            } else if EP_ROOT & ep_mask != 0 && page_on_front_set {
                rewrite = merge(&rewrite, &one(rootcommentmatch, rootcommentquery));
            }
            if endpoints {
                for (regex, (places, epq)) in &ep_query_append {
                    if places & ep_mask != 0 || places & ep_mask_specific != 0 {
                        rewrite.insert(
                            format!("{match_}{regex}"),
                            format!("{index}?{query}{epq}{}", self.preg_index(num_toks + 2)),
                        );
                    }
                }
            }
            if num_toks > 0 {
                let mut post = false;
                let mut page = false;
                if struct_.contains("%postname%")
                    || struct_.contains("%post_id%")
                    || struct_.contains("%pagename%")
                    || (struct_.contains("%year%")
                        && struct_.contains("%monthnum%")
                        && struct_.contains("%day%")
                        && struct_.contains("%hour%")
                        && struct_.contains("%minute%")
                        && struct_.contains("%second%"))
                {
                    post = true;
                    if struct_.contains("%pagename%") {
                        page = true;
                    }
                }
                if !post {
                    let types = custom_types.get_or_insert_with(|| {
                        rf_models::post_types::get_post_types(ctx, &json!({"_builtin": false}), "and")
                    });
                    for ptype in types.iter() {
                        if struct_.contains(&format!("%{ptype}%")) {
                            post = true;
                            page = rf_models::post_types::is_post_type_hierarchical(ctx, ptype);
                            break;
                        }
                    }
                }
                let mut trackbackmatch = String::new();
                let mut trackbackquery = String::new();
                let mut embedmatch = String::new();
                let mut embedquery = String::new();
                let mut subs1: Vec<(String, String)> = Vec::new();
                let mut subs2: Vec<(String, String)> = Vec::new();
                if post {
                    trackbackmatch = format!("{match_}{trackbackregex}");
                    trackbackquery = format!("{index}?{query}&tb=1");
                    embedmatch = format!("{match_}{embedregex}");
                    embedquery = format!("{index}?{query}&embed=true");
                    match_ = match_.trim_end_matches('/').to_string();
                    let submatchbase = match_.replace(['(', ')'], "");
                    let sub1 = format!("{submatchbase}/([^/]+)/");
                    let sub1tb = format!("{sub1}{trackbackregex}");
                    let sub1feed = format!("{sub1}{feedregex}");
                    let sub1feed2 = format!("{sub1}{feedregex2}");
                    let sub1comment = format!("{sub1}{commentregex}");
                    let sub1embed = format!("{sub1}{embedregex}");
                    let sub2 = format!("{submatchbase}/attachment/([^/]+)/");
                    let sub2tb = format!("{sub2}{trackbackregex}");
                    let sub2feed = format!("{sub2}{feedregex}");
                    let sub2feed2 = format!("{sub2}{feedregex2}");
                    let sub2comment = format!("{sub2}{commentregex}");
                    let sub2embed = format!("{sub2}{embedregex}");
                    let subquery = format!("{index}?attachment={}", self.preg_index(1));
                    let subtbquery = format!("{subquery}&tb=1");
                    let subfeedquery = format!("{subquery}&feed={}", self.preg_index(2));
                    let subcommentquery = format!("{subquery}&cpage={}", self.preg_index(2));
                    let subembedquery = format!("{subquery}&embed=true");
                    if endpoints {
                        for (regex, (places, epq)) in &ep_query_append {
                            if places & EP_ATTACHMENT != 0 {
                                let q = format!("{subquery}{epq}{}", self.preg_index(3));
                                rewrite.insert(format!("{sub1}{regex}"), q.clone());
                                rewrite.insert(format!("{sub2}{regex}"), q);
                            }
                        }
                    }
                    let sub1 = format!("{sub1}?$");
                    let sub2 = format!("{sub2}?$");
                    match_ = format!("{match_}(?:/([0-9]+))?/?$");
                    query = format!("{index}?{query}&page={}", self.preg_index(num_toks + 1));
                    subs1 = vec![
                        (sub1, subquery.clone()),
                        (sub1tb, subtbquery.clone()),
                        (sub1feed, subfeedquery.clone()),
                        (sub1feed2, subfeedquery.clone()),
                        (sub1comment, subcommentquery.clone()),
                        (sub1embed, subembedquery.clone()),
                    ];
                    subs2 = vec![
                        (sub2, subquery),
                        (sub2tb, subtbquery),
                        (sub2feed, subfeedquery.clone()),
                        (sub2feed2, subfeedquery),
                        (sub2comment, subcommentquery),
                        (sub2embed, subembedquery),
                    ];
                } else {
                    match_.push_str("?$");
                    query = format!("{index}?{query}");
                }
                rewrite = merge(&rewrite, &one(match_, query));
                if post {
                    rewrite = merge(&one(trackbackmatch, trackbackquery), &rewrite);
                    rewrite = merge(&one(embedmatch, embedquery), &rewrite);
                    if !page {
                        let mut add = Rules::new();
                        for (k, v) in subs1 {
                            add.insert(k, v);
                        }
                        rewrite = merge(&rewrite, &add);
                    }
                    let mut pre = Rules::new();
                    for (k, v) in subs2 {
                        pre.insert(k, v);
                    }
                    rewrite = merge(&pre, &rewrite);
                }
            }
            post_rewrite = merge(&rewrite, &post_rewrite);
        }
        post_rewrite
    }

    /// `WP_Rewrite::generate_rewrite_rule( $permalink_structure, $walk_dirs )`.
    pub fn generate_rewrite_rule(&self, ctx: &Ctx, permalink_structure: &str, walk_dirs: bool) -> Rules {
        self.generate_rewrite_rules(ctx, permalink_structure, EP_NONE, false, false, false, walk_dirs, true)
    }

    /// `WP_Rewrite::rewrite_rules()`: build the full rules array (all `*_rewrite_rules`
    /// filters, the `generate_rewrite_rules` action and the `rewrite_rules_array` filter).
    pub fn rewrite_rules(&mut self, ctx: &Ctx) -> Rules {
        if self.permalink_structure.is_empty() {
            return Rules::new();
        }
        let home = rf_core::links::home_url(ctx, "");
        let home_path = crate::util::parse_url(&home).and_then(|p| p.path).unwrap_or_default();
        let at_root = home_path.is_empty() || home_path == "/";
        let index = self.index.clone();
        let robots = if at_root { one("robots\\.txt$", format!("{index}?robots=1")) } else { Rules::new() };
        let favicon = if at_root { one("favicon\\.ico$", format!("{index}?favicon=1")) } else { Rules::new() };
        let sitemap = if at_root { one("sitemap\\.xml", format!("{index}?sitemap=index")) } else { Rules::new() };
        let mut deprecated = Rules::new();
        deprecated.insert(".*wp-(atom|rdf|rss|rss2|feed|commentsrss2)\\.php$".into(), format!("{index}?feed=old"));
        deprecated.insert(".*wp-app\\.php(/.*)?$".into(), format!("{index}?error=403"));
        let mut registration = Rules::new();
        registration.insert(".*wp-register.php$".into(), format!("{index}?register=true"));

        let filt = |ctx: &Ctx, tag: &str, r: Rules| -> Rules {
            if !rf_core::hooks::has_filter(ctx, tag) && !rf_core::hooks::has_filter(ctx, "all") {
                return r;
            }
            rules_from_value(&apply_filters(ctx, tag, rules_to_value(&r), &[]))
        };

        let ps = self.permalink_structure.clone();
        let post_rewrite = self.generate_rewrite_rules(ctx, &ps, EP_PERMALINK, true, true, false, true, true);
        let post_rewrite = filt(ctx, "post_rewrite_rules", post_rewrite);

        let ds = self.get_date_permastruct().unwrap_or_default();
        let date_rewrite = self.generate_rewrite_rules(ctx, &ds, EP_DATE, true, true, false, true, true);
        let date_rewrite = filt(ctx, "date_rewrite_rules", date_rewrite);

        let root_s = format!("{}/", self.root);
        let root_rewrite = self.generate_rewrite_rules(ctx, &root_s, EP_ROOT, true, true, false, true, true);
        let root_rewrite = filt(ctx, "root_rewrite_rules", root_rewrite);

        let cs = format!("{}{}", self.root, self.comments_base);
        let comments_rewrite = self.generate_rewrite_rules(ctx, &cs, EP_COMMENTS, false, true, true, false, true);
        let comments_rewrite = filt(ctx, "comments_rewrite_rules", comments_rewrite);

        let ss = self.get_search_permastruct().unwrap_or_default();
        let search_rewrite = self.generate_rewrite_rules(ctx, &ss, EP_SEARCH, true, true, false, true, true);
        let search_rewrite = filt(ctx, "search_rewrite_rules", search_rewrite);

        let aus = self.get_author_permastruct().unwrap_or_default();
        let author_rewrite = self.generate_rewrite_rules(ctx, &aus, EP_AUTHORS, true, true, false, true, true);
        let author_rewrite = filt(ctx, "author_rewrite_rules", author_rewrite);

        let page_rewrite = self.page_rewrite_rules(ctx);
        let page_rewrite = filt(ctx, "page_rewrite_rules", page_rewrite);

        let perms: Vec<(String, Permastruct)> =
            self.extra_permastructs.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (name, p) in perms {
            let rules = self.generate_rewrite_rules(
                ctx,
                &p.struct_,
                p.ep_mask,
                p.paged,
                p.feed,
                p.forcomments,
                p.walk_dirs,
                p.endpoints,
            );
            let mut rules = filt(ctx, &format!("{name}_rewrite_rules"), rules);
            if name == "post_tag" {
                rules = filt(ctx, "tag_rewrite_rules", rules);
            }
            self.extra_rules_top = merge(&self.extra_rules_top, &rules);
        }

        let parts: Vec<&Rules> = if self.use_verbose_page_rules {
            vec![
                &self.extra_rules_top,
                &robots,
                &favicon,
                &sitemap,
                &deprecated,
                &registration,
                &root_rewrite,
                &comments_rewrite,
                &search_rewrite,
                &author_rewrite,
                &date_rewrite,
                &page_rewrite,
                &post_rewrite,
                &self.extra_rules,
            ]
        } else {
            vec![
                &self.extra_rules_top,
                &robots,
                &favicon,
                &sitemap,
                &deprecated,
                &registration,
                &root_rewrite,
                &comments_rewrite,
                &search_rewrite,
                &author_rewrite,
                &date_rewrite,
                &post_rewrite,
                &page_rewrite,
                &self.extra_rules,
            ]
        };
        let mut rules = Rules::new();
        for p in parts {
            rules = merge(&rules, p);
        }
        // do_action_ref_array( 'generate_rewrite_rules', array( &$this ) ): callbacks may
        // replace `rules` on the passed object.
        if rf_core::hooks::has_filter(ctx, "generate_rewrite_rules") {
            let v = do_action_ref(ctx, "generate_rewrite_rules", self.to_value_with_rules(&rules), &[]);
            if let Some(r) = v.get("rules") {
                rules = rules_from_value(r);
            }
        } else {
            do_action(ctx, "generate_rewrite_rules", &[]);
        }
        let rules = filt(ctx, "rewrite_rules_array", rules);
        self.rules = Some(rules.clone());
        rules
    }

    fn to_value_with_rules(&self, rules: &Rules) -> Value {
        let mut v = self.to_value();
        if let Value::Object(m) = &mut v {
            m.insert("rules".into(), rules_to_value(rules));
        }
        v
    }

    /// `WP_Rewrite::mod_rewrite_rules()`.
    pub fn mod_rewrite_rules(&mut self, ctx: &Ctx) -> String {
        if !self.using_permalinks() {
            return String::new();
        }
        let site_root = crate::util::parse_url(&rf_core::links::site_url(ctx, ""))
            .and_then(|p| p.path)
            .map(|p| rf_core::util::trailingslashit(&p))
            .unwrap_or_default();
        let home_root = crate::util::parse_url(&rf_core::links::home_url(ctx, ""))
            .and_then(|p| p.path)
            .map(|p| rf_core::util::trailingslashit(&p))
            .unwrap_or_else(|| "/".to_string());
        let mut rules = String::from("<IfModule mod_rewrite.c>\n");
        rules.push_str("RewriteEngine On\n");
        rules.push_str("RewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]\n");
        rules.push_str(&format!("RewriteBase {home_root}\n"));
        rules.push_str("RewriteRule ^index\\.php$ - [L]\n");
        for (m, q) in &self.non_wp_rules {
            let m = m.replace(".+?", ".+");
            rules.push_str(&format!("RewriteRule ^{m} {home_root}{q} [QSA,L]\n"));
        }
        if self.use_verbose_rules {
            self.matches = String::new();
            let rewrite = self.rewrite_rules(ctx);
            let n = rewrite.len();
            rules.push_str(&format!(
                "RewriteCond %{{REQUEST_FILENAME}} -f [OR]\nRewriteCond %{{REQUEST_FILENAME}} -d\nRewriteRule ^.*$ - [S={n}]\n"
            ));
            for (m, q) in &rewrite {
                let m = m.replace(".+?", ".+");
                if q.contains(&self.index) {
                    rules.push_str(&format!("RewriteRule ^{m} {home_root}{q} [QSA,L]\n"));
                } else {
                    rules.push_str(&format!("RewriteRule ^{m} {site_root}{q} [QSA,L]\n"));
                }
            }
        } else {
            rules.push_str(&format!(
                "RewriteCond %{{REQUEST_FILENAME}} !-f\nRewriteCond %{{REQUEST_FILENAME}} !-d\nRewriteRule . {home_root}{} [L]\n",
                self.index
            ));
        }
        rules.push_str("</IfModule>\n");
        let rules = apply_filters_str(ctx, "mod_rewrite_rules", rules, &[]);
        apply_filters_str(ctx, "rewrite_rules", rules, &[])
    }

    /// `WP_Rewrite::iis7_url_rewrite_rules( $add_parent_tags )`.
    pub fn iis7_url_rewrite_rules(&self, ctx: &Ctx, add_parent_tags: bool) -> String {
        if !self.using_permalinks() {
            return String::new();
        }
        let mut rules = String::new();
        if add_parent_tags {
            rules.push_str("<configuration>\n\t<system.webServer>\n\t\t<rewrite>\n\t\t\t<rules>");
        }
        let home = rf_formatting::escape::esc_attr(ctx, &rf_core::links::home_url(ctx, ""));
        rules.push_str(&format!(
            "\n\t\t\t<rule name=\"WordPress: {home}\" patternSyntax=\"Wildcard\">\n\t\t\t\t<match url=\"*\" />\n\t\t\t\t\t<conditions>\n\t\t\t\t\t\t<add input=\"{{REQUEST_FILENAME}}\" matchType=\"IsFile\" negate=\"true\" />\n\t\t\t\t\t\t<add input=\"{{REQUEST_FILENAME}}\" matchType=\"IsDirectory\" negate=\"true\" />\n\t\t\t\t\t</conditions>\n\t\t\t\t<action type=\"Rewrite\" url=\"index.php\" />\n\t\t\t</rule>"
        ));
        if add_parent_tags {
            rules.push_str("\n\t\t\t</rules>\n\t\t</rewrite>\n\t</system.webServer>\n</configuration>");
        }
        apply_filters_str(ctx, "iis7_url_rewrite_rules", rules, &[])
    }

    /// `WP_Rewrite::add_rule( $regex, $query, $after )` with a string query. Returns `true`
    /// when the rule was external (`non_wp_rules`).
    pub fn add_rule(&mut self, regex: &str, query: &str, after: &str) -> bool {
        let idx = query.find('?').unwrap_or(query.len());
        let front = &query[..idx];
        let external = front != self.index;
        if external {
            self.add_external_rule(regex, query);
        } else if after == "bottom" {
            self.extra_rules.insert(regex.to_string(), query.to_string());
        } else {
            self.extra_rules_top.insert(regex.to_string(), query.to_string());
        }
        external
    }

    /// `WP_Rewrite::add_rule( $regex, array $query, $after )`: the query args are appended
    /// to `index.php` with `add_query_arg()`.
    pub fn add_rule_array(&mut self, regex: &str, query: &[(&str, &str)], after: &str) {
        let args: Vec<(&str, Option<&str>)> = query.iter().map(|(k, v)| (*k, Some(*v))).collect();
        let q = rf_core::util::add_query_arg(&args, "index.php");
        if after == "bottom" {
            self.extra_rules.insert(regex.to_string(), q);
        } else {
            self.extra_rules_top.insert(regex.to_string(), q);
        }
    }

    /// `WP_Rewrite::add_external_rule( $regex, $query )`.
    pub fn add_external_rule(&mut self, regex: &str, query: &str) {
        self.non_wp_rules.insert(regex.to_string(), query.to_string());
    }

    /// `WP_Rewrite::add_endpoint()` without the `$wp->add_query_var()` side effect (see
    /// [`crate::api::add_rewrite_endpoint`]). `query_var`: `None` = the endpoint name
    /// (`true`/`null`), `Some("")` = no query var (`false`).
    pub fn add_endpoint(&mut self, name: &str, places: i64, query_var: Option<&str>) -> String {
        let qv = query_var.map(str::to_string).unwrap_or_else(|| name.to_string());
        self.endpoints.push(Endpoint { places, name: name.to_string(), query_var: qv.clone() });
        qv
    }

    /// `WP_Rewrite::add_permastruct( $name, $struct, $args )`. `args` is a PHP array
    /// (unknown keys ignored, missing ones defaulted; a bool = legacy `$with_front`).
    pub fn add_permastruct(&mut self, name: &str, struct_: &str, args: &Value) {
        let args = match args {
            Value::Object(m) => m.clone(),
            Value::Null => Map::new(),
            other => {
                let mut m = Map::new();
                m.insert("with_front".into(), other.clone());
                m
            }
        };
        let b = |k: &str, d: bool| args.get(k).map(truthy).unwrap_or(d);
        let with_front = b("with_front", true);
        let ep_mask = args.get("ep_mask").map(rf_core::php::value_intval).unwrap_or(EP_NONE);
        let full = if with_front { format!("{}{struct_}", self.front) } else { format!("{}{struct_}", self.root) };
        self.extra_permastructs.insert(
            name.to_string(),
            Permastruct {
                with_front,
                ep_mask,
                paged: b("paged", true),
                feed: b("feed", true),
                forcomments: b("forcomments", false),
                walk_dirs: b("walk_dirs", true),
                endpoints: b("endpoints", true),
                struct_: full,
            },
        );
    }

    /// `WP_Rewrite::remove_permastruct( $name )`.
    pub fn remove_permastruct(&mut self, name: &str) {
        self.extra_permastructs.shift_remove(name);
    }

    /// `WP_Rewrite::init()`.
    pub fn init(&mut self, ctx: &Ctx) {
        let ps = get_option_str(ctx, "permalink_structure");
        self.init_with(&ps);
    }

    fn init_with(&mut self, permalink_structure: &str) {
        self.extra_rules = Rules::new();
        self.non_wp_rules = Rules::new();
        self.endpoints = Vec::new();
        self.permalink_structure = permalink_structure.to_string();
        self.front = front_of(&self.permalink_structure);
        self.root = String::new();
        if self.using_index_permalinks() {
            self.root = format!("{}/", self.index);
        }
        self.author_structure = None;
        self.date_structure = None;
        self.page_structure = None;
        self.search_structure = None;
        self.feed_structure = None;
        self.comment_feed_structure = None;
        self.use_trailing_slashes = self.permalink_structure.ends_with('/');
        self.use_verbose_page_rules =
            crate::preg::preg_test("^[^%]*%(?:postname|category|tag|author)%", &self.permalink_structure);
    }

    /// The object as a PHP-like array (for hooks receiving `$wp_rewrite`).
    pub fn to_value(&self) -> Value {
        let opt = |o: &Option<String>| o.clone().map(Value::String).unwrap_or(Value::Null);
        json!({
            "permalink_structure": self.permalink_structure,
            "use_trailing_slashes": self.use_trailing_slashes,
            "author_base": self.author_base,
            "author_structure": opt(&self.author_structure),
            "date_structure": opt(&self.date_structure),
            "page_structure": opt(&self.page_structure),
            "search_base": self.search_base,
            "search_structure": opt(&self.search_structure),
            "comments_base": self.comments_base,
            "pagination_base": self.pagination_base,
            "comments_pagination_base": self.comments_pagination_base,
            "feed_base": self.feed_base,
            "comment_feed_structure": opt(&self.comment_feed_structure),
            "feed_structure": opt(&self.feed_structure),
            "front": self.front,
            "root": self.root,
            "index": self.index,
            "matches": self.matches,
            "rules": self.rules.as_ref().map(rules_to_value).unwrap_or(Value::Null),
            "extra_rules": rules_to_value(&self.extra_rules),
            "extra_rules_top": rules_to_value(&self.extra_rules_top),
            "non_wp_rules": rules_to_value(&self.non_wp_rules),
            "extra_permastructs": Value::Object(self.extra_permastructs.iter().map(|(k, v)| (k.clone(), v.to_value())).collect()),
            "endpoints": self.endpoints.iter().map(|e| json!([e.places, e.name, e.query_var])).collect::<Vec<_>>(),
            "use_verbose_rules": self.use_verbose_rules,
            "use_verbose_page_rules": self.use_verbose_page_rules,
            "rewritecode": self.rewritecode,
            "rewritereplace": self.rewritereplace,
            "queryreplace": self.queryreplace,
            "feeds": self.feeds,
        })
    }
}

/// `preg_replace( '#/+#', '/', $s )`.
pub fn collapse_slashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = false;
    for c in s.chars() {
        if c == '/' {
            if !prev {
                out.push(c);
            }
            prev = true;
        } else {
            out.push(c);
            prev = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_permastructs() {
        let mut r = WpRewrite::with_structure("/%year%/%monthnum%/%day%/%postname%/");
        assert_eq!(r.get_date_permastruct().as_deref(), Some("/%year%/%monthnum%/%day%"));
        assert_eq!(r.get_month_permastruct().as_deref(), Some("/%year%/%monthnum%/"));
        assert_eq!(r.get_year_permastruct().as_deref(), Some("/%year%/"));
        let mut r = WpRewrite::with_structure("/%post_id%/%postname%/");
        assert_eq!(r.get_date_permastruct().as_deref(), Some("/date/%year%/%monthnum%/%day%"));
        let mut r = WpRewrite::with_structure("/archives/%post_id%");
        assert_eq!(r.get_date_permastruct().as_deref(), Some("/archives/date/%year%/%monthnum%/%day%"));
        assert!(!r.use_trailing_slashes);
        assert!(!r.use_verbose_page_rules);
        let r = WpRewrite::with_structure("/index.php/%postname%/");
        assert!(r.using_index_permalinks());
        assert_eq!(r.root, "index.php/");
        assert_eq!(r.front, "/index.php/");
        let mut r = WpRewrite::with_structure("");
        assert!(r.get_date_permastruct().is_none());
        assert!(!r.using_permalinks());
    }

    #[test]
    fn tokens() {
        assert_eq!(rewrite_tokens("/%year%/%postname%/"), vec!["%year%", "%postname%"]);
        assert_eq!(rewrite_tokens("%%a%"), vec!["%%a%"]);
    }
}
