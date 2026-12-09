//! `Walker` (class-wp-walker.php) and the page / category walkers
//! (`Walker_Page`, `Walker_PageDropdown`, `Walker_Category`, `Walker_CategoryDropdown`).
//!
//! A walker gets the parsed arguments array (`$args[0]` in PHP) as `args` and the extra
//! positional walk arguments (`$args[1..]`, e.g. the current page / category ID) as `extra`.

use crate::util::{empty_key, get, get_s, vs};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_models::{Post, Term};

/// A tree walker (`Walker`). Implement the `start_*` / `end_*` callbacks and the field
/// accessors; drive it with [`walk`] / [`paged_walk`].
pub trait Walker {
    type Elem: Clone;
    /// `$db_fields['id']`.
    fn id(&self, e: &Self::Elem) -> u64;
    /// `$db_fields['parent']`.
    fn parent(&self, e: &Self::Elem) -> u64;
    fn start_lvl(
        &mut self,
        _ctx: &Ctx,
        _out: &mut String,
        _depth: i64,
        _args: &Map<String, Value>,
        _extra: &[Value],
    ) {
    }
    fn end_lvl(
        &mut self,
        _ctx: &Ctx,
        _out: &mut String,
        _depth: i64,
        _args: &Map<String, Value>,
        _extra: &[Value],
    ) {
    }
    fn start_el(
        &mut self,
        _ctx: &Ctx,
        _out: &mut String,
        _e: &Self::Elem,
        _depth: i64,
        _args: &Map<String, Value>,
        _extra: &[Value],
    ) {
    }
    fn end_el(
        &mut self,
        _ctx: &Ctx,
        _out: &mut String,
        _e: &Self::Elem,
        _depth: i64,
        _args: &Map<String, Value>,
        _extra: &[Value],
    ) {
    }
    /// `$this->has_children` (set by [`display_element`]).
    fn set_has_children(&mut self, _has: bool) {}
    /// `$this->max_pages` (set by [`paged_walk`]).
    fn set_max_pages(&mut self, _n: i64) {}
}

type Children<E> = IndexMap<u64, Vec<E>>;

/// Creates a fresh walker instance (the Rust stand-in for passing a `Walker` object as the
/// `walker` argument).
pub type WalkerFactory<E> = std::sync::Arc<dyn Fn() -> Box<dyn Walker<Elem = E>> + Send + Sync>;

/// Boot registry of named custom walkers. PHP passes walker *objects* in the `walker`
/// argument of `wp_list_pages()`, `wp_dropdown_pages()`, `wp_list_categories()`,
/// `wp_dropdown_categories()` (and the `walk_*_tree()` helpers); in RustFolio the argument
/// is the *name* of a walker registered here with [`register_page_walker`] /
/// [`register_term_walker`]. Unknown names fall back to the default walker.
#[derive(Default, Clone)]
pub struct WalkerRegistry {
    pub pages: std::collections::HashMap<String, WalkerFactory<Post>>,
    pub terms: std::collections::HashMap<String, WalkerFactory<Term>>,
}

/// Register a named walker over pages (`Walker_Page`-like) at boot.
pub fn register_page_walker(b: &mut rf_core::AppBuilder, name: &str, f: WalkerFactory<Post>) {
    b.registry::<WalkerRegistry>()
        .pages
        .insert(name.to_string(), f);
}

/// Register a named walker over terms (`Walker_Category`-like) at boot.
pub fn register_term_walker(b: &mut rf_core::AppBuilder, name: &str, f: WalkerFactory<Term>) {
    b.registry::<WalkerRegistry>()
        .terms
        .insert(name.to_string(), f);
}

fn walker_name(args: &Map<String, Value>) -> Option<String> {
    match args.get("walker") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// The custom page walker named by `$args['walker']`, if registered.
pub fn custom_page_walker(
    ctx: &Ctx,
    args: &Map<String, Value>,
) -> Option<Box<dyn Walker<Elem = Post>>> {
    let name = walker_name(args)?;
    let f = ctx.reg::<WalkerRegistry>()?.pages.get(&name)?.clone();
    Some(f())
}

/// The custom term walker named by `$args['walker']`, if registered.
pub fn custom_term_walker(
    ctx: &Ctx,
    args: &Map<String, Value>,
) -> Option<Box<dyn Walker<Elem = Term>>> {
    let name = walker_name(args)?;
    let f = ctx.reg::<WalkerRegistry>()?.terms.get(&name)?.clone();
    Some(f())
}

/// `Walker::display_element()`.
#[allow(clippy::too_many_arguments)]
pub fn display_element<W: Walker + ?Sized>(
    w: &mut W,
    ctx: &Ctx,
    e: &W::Elem,
    children: &mut Children<W::Elem>,
    max_depth: i64,
    depth: i64,
    args: &mut Map<String, Value>,
    extra: &[Value],
    out: &mut String,
) {
    let id = w.id(e);
    let has = children.get(&id).is_some_and(|c| !c.is_empty());
    w.set_has_children(has);
    args.insert("has_children".into(), json!(has));
    w.start_el(ctx, out, e, depth, args, extra);
    let mut newlevel = false;
    if (max_depth == 0 || max_depth > depth + 1)
        && let Some(kids) = children.get(&id).cloned()
    {
        for child in &kids {
            if !newlevel {
                newlevel = true;
                w.start_lvl(ctx, out, depth, args, extra);
            }
            display_element(
                w,
                ctx,
                child,
                children,
                max_depth,
                depth + 1,
                args,
                extra,
                out,
            );
        }
        children.shift_remove(&id);
    }
    if newlevel {
        w.end_lvl(ctx, out, depth, args, extra);
    }
    w.end_el(ctx, out, e, depth, args, extra);
}

/// `Walker::walk( $elements, $max_depth, ...$args )`.
pub fn walk<W: Walker + ?Sized>(
    w: &mut W,
    ctx: &Ctx,
    elements: &[W::Elem],
    max_depth: i64,
    args: &mut Map<String, Value>,
    extra: &[Value],
) -> String {
    let mut out = String::new();
    if max_depth < -1 || elements.is_empty() {
        return out;
    }
    if max_depth == -1 {
        let mut empty = Children::new();
        for e in elements {
            display_element(w, ctx, e, &mut empty, 1, 0, args, extra, &mut out);
        }
        return out;
    }
    let mut top: Vec<W::Elem> = Vec::new();
    let mut children: Children<W::Elem> = Children::new();
    for e in elements {
        if w.parent(e) == 0 {
            top.push(e.clone());
        } else {
            children.entry(w.parent(e)).or_default().push(e.clone());
        }
    }
    if top.is_empty() {
        let root_parent = w.parent(&elements[0]);
        top.clear();
        children.clear();
        for e in elements {
            if w.parent(e) == root_parent {
                top.push(e.clone());
            } else {
                children.entry(w.parent(e)).or_default().push(e.clone());
            }
        }
    }
    for e in &top {
        display_element(
            w,
            ctx,
            e,
            &mut children,
            max_depth,
            0,
            args,
            extra,
            &mut out,
        );
    }
    if max_depth == 0 && !children.is_empty() {
        let mut empty = Children::new();
        for (_, orphans) in std::mem::take(&mut children) {
            for op in &orphans {
                display_element(w, ctx, op, &mut empty, 1, 0, args, extra, &mut out);
            }
        }
    }
    out
}

/// `Walker::unset_children()`.
pub fn unset_children<W: Walker + ?Sized>(w: &W, e: &W::Elem, children: &mut Children<W::Elem>) {
    let id = w.id(e);
    if let Some(kids) = children.get(&id).cloned() {
        for k in &kids {
            unset_children(w, k, children);
        }
    }
    children.shift_remove(&id);
}

/// `Walker::paged_walk( $elements, $max_depth, $page_num, $per_page, ...$args )`.
#[allow(clippy::too_many_arguments)]
pub fn paged_walk<W: Walker + ?Sized>(
    w: &mut W,
    ctx: &Ctx,
    elements: &[W::Elem],
    max_depth: i64,
    page_num: i64,
    per_page: i64,
    args: &mut Map<String, Value>,
    extra: &[Value],
) -> String {
    let mut out = String::new();
    if elements.is_empty() || max_depth < -1 {
        return out;
    }
    let mut count: i64 = -1;
    let mut total_top = if max_depth == -1 {
        elements.len() as i64
    } else {
        0
    };
    let paging;
    let mut start;
    let mut end: i64 = 0;
    if page_num < 1 || per_page < 0 {
        paging = false;
        start = 0;
        if max_depth == -1 {
            end = total_top;
        }
        w.set_max_pages(1);
    } else {
        paging = true;
        start = (page_num - 1) * per_page;
        end = start + per_page;
        if max_depth == -1 && per_page > 0 {
            w.set_max_pages((total_top as f64 / per_page as f64).ceil() as i64);
        }
    }
    let reverse_top = !empty_key(args, "reverse_top_level");
    if max_depth == -1 {
        let mut elems: Vec<W::Elem> = elements.to_vec();
        if reverse_top {
            elems.reverse();
            let old = start;
            start = total_top - end;
            end = total_top - old;
        }
        let mut empty = Children::new();
        for e in &elems {
            count += 1;
            if count < start {
                continue;
            }
            if count >= end {
                break;
            }
            display_element(w, ctx, e, &mut empty, 1, 0, args, extra, &mut out);
        }
        return out;
    }
    let mut top: Vec<W::Elem> = Vec::new();
    let mut children: Children<W::Elem> = Children::new();
    for e in elements {
        if w.parent(e) == 0 {
            top.push(e.clone());
        } else {
            children.entry(w.parent(e)).or_default().push(e.clone());
        }
    }
    total_top = top.len() as i64;
    if paging {
        if per_page > 0 {
            w.set_max_pages((total_top as f64 / per_page as f64).ceil() as i64);
        }
    } else {
        end = total_top;
    }
    if reverse_top {
        top.reverse();
        let old = start;
        start = total_top - end;
        end = total_top - old;
    }
    if !empty_key(args, "reverse_children") {
        for v in children.values_mut() {
            v.reverse();
        }
    }
    for e in &top {
        count += 1;
        if end >= total_top && count < start {
            unset_children(w, e, &mut children);
        }
        if count < start {
            continue;
        }
        if count >= end {
            break;
        }
        display_element(
            w,
            ctx,
            e,
            &mut children,
            max_depth,
            0,
            args,
            extra,
            &mut out,
        );
    }
    if end >= total_top && !children.is_empty() {
        let mut empty = Children::new();
        for (_, orphans) in std::mem::take(&mut children) {
            for op in &orphans {
                display_element(w, ctx, op, &mut empty, 1, 0, args, extra, &mut out);
            }
        }
    }
    out
}

/// `Walker::get_number_of_root_elements()`.
pub fn get_number_of_root_elements<W: Walker + ?Sized>(w: &W, elements: &[W::Elem]) -> usize {
    elements.iter().filter(|e| w.parent(e) == 0).count()
}

fn spacing(args: &Map<String, Value>) -> (&'static str, &'static str) {
    if get_s(args, "item_spacing") == "preserve" {
        ("\t", "\n")
    } else {
        ("", "")
    }
}

/// Render an attribute array the way the menu / list walkers do.
pub(crate) fn render_atts(ctx: &Ctx, atts: &Value) -> String {
    let mut s = String::new();
    if let Value::Object(m) = atts {
        for (k, v) in m {
            if crate::util::is_scalar(v)
                && !matches!(v, Value::String(x) if x.is_empty())
                && *v != json!(false)
            {
                let val = if k == "href" {
                    esc_url(ctx, &vs(v))
                } else {
                    esc_attr(ctx, &vs(v))
                };
                s.push_str(&format!(" {k}=\"{val}\""));
            }
        }
    }
    s
}

/// `Walker_Page`.
#[derive(Debug, Default)]
pub struct WalkerPage {
    pub has_children: bool,
    pub max_pages: i64,
}

impl Walker for WalkerPage {
    type Elem = Post;
    fn id(&self, e: &Post) -> u64 {
        e.id
    }
    fn parent(&self, e: &Post) -> u64 {
        e.post_parent
    }
    fn set_has_children(&mut self, has: bool) {
        self.has_children = has;
    }
    fn set_max_pages(&mut self, n: i64) {
        self.max_pages = n;
    }
    fn start_lvl(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        let (t, n) = spacing(args);
        out.push_str(&format!(
            "{n}{}<ul class='children'>{n}",
            t.repeat(depth as usize)
        ));
    }
    fn end_lvl(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        let (t, n) = spacing(args);
        out.push_str(&format!("{}</ul>{n}", t.repeat(depth as usize)));
    }
    fn start_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        page: &Post,
        depth: i64,
        args: &Map<String, Value>,
        extra: &[Value],
    ) {
        let current = extra.first().map(value_intval).unwrap_or(0);
        let (t, _) = spacing(args);
        let indent = if depth > 0 {
            t.repeat(depth as usize)
        } else {
            String::new()
        };
        let mut classes = vec![json!("page_item"), json!(format!("page-item-{}", page.id))];
        if args
            .get("pages_with_children")
            .is_some_and(|m| m.get(page.id.to_string()).is_some_and(|v| !v.is_null()))
        {
            classes.push(json!("page_item_has_children"));
        }
        if current != 0 {
            let cur = rf_models::posts::get_post(ctx, current as u64)
                .ok()
                .flatten();
            if let Some(cp) = &cur {
                let anc =
                    rf_models::posts::query::get_post_ancestors(ctx, cp.id).unwrap_or_default();
                if anc.contains(&page.id) {
                    classes.push(json!("current_page_ancestor"));
                }
            }
            if page.id as i64 == current {
                classes.push(json!("current_page_item"));
            } else if cur.as_ref().is_some_and(|cp| cp.post_parent == page.id) {
                classes.push(json!("current_page_parent"));
            }
        } else if value_intval(&rf_core::options::get_option(ctx, "page_for_posts"))
            == page.id as i64
        {
            classes.push(json!("current_page_parent"));
        }
        let css = apply_filters(
            ctx,
            "page_css_class",
            Value::Array(classes),
            &[
                page.to_value(),
                json!(depth),
                Value::Object(args.clone()),
                json!(current),
            ],
        );
        let css = crate::util::arr(&css)
            .iter()
            .map(vs)
            .collect::<Vec<_>>()
            .join(" ");
        let css = if css.is_empty() {
            String::new()
        } else {
            format!(" class=\"{}\"", esc_attr(ctx, &css))
        };
        let title = if page.post_title.is_empty() {
            crate::util::sprintf(
                &rf_l10n::__(ctx, "#%d (no title)", "default"),
                &[&page.id.to_string()],
            )
        } else {
            page.post_title.clone()
        };
        let link_before = if empty_key(args, "link_before") {
            String::new()
        } else {
            get_s(args, "link_before")
        };
        let link_after = if empty_key(args, "link_after") {
            String::new()
        } else {
            get_s(args, "link_after")
        };
        let href = crate::links::get_permalink(ctx, page);
        let atts = json!({"href": href, "aria-current": if page.id as i64 == current { "page" } else { "" }});
        let atts = apply_filters(
            ctx,
            "page_menu_link_attributes",
            atts,
            &[
                page.to_value(),
                json!(depth),
                Value::Object(args.clone()),
                json!(current),
            ],
        );
        let title = apply_filters_str(ctx, "the_title", title, &[json!(page.id)]);
        out.push_str(&format!(
            "{indent}<li{css}><a{}>{link_before}{title}{link_after}</a>",
            render_atts(ctx, &atts)
        ));
        if !empty_key(args, "show_date") {
            let time = if get_s(args, "show_date") == "modified" {
                &page.post_modified
            } else {
                &page.post_date
            };
            let fmt = if empty_key(args, "date_format") {
                String::new()
            } else {
                get_s(args, "date_format")
            };
            out.push(' ');
            out.push_str(&rf_l10n::mysql2date(ctx, &fmt, time, true).unwrap_or_default());
        }
    }
    fn end_el(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        _e: &Post,
        _depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        let (_, n) = spacing(args);
        out.push_str(&format!("</li>{n}"));
    }
}

/// `Walker_PageDropdown`.
#[derive(Debug, Default)]
pub struct WalkerPageDropdown {
    pub has_children: bool,
}

impl Walker for WalkerPageDropdown {
    type Elem = Post;
    fn id(&self, e: &Post) -> u64 {
        e.id
    }
    fn parent(&self, e: &Post) -> u64 {
        e.post_parent
    }
    fn set_has_children(&mut self, has: bool) {
        self.has_children = has;
    }
    fn start_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        page: &Post,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        let pad = "&nbsp;".repeat((depth * 3) as usize);
        let pv = page.to_value();
        let vf = get_s(args, "value_field");
        let value = match pv.get(&vf) {
            Some(v) if !v.is_null() && !vf.is_empty() => vs(v),
            _ => page.id.to_string(),
        };
        out.push_str(&format!(
            "\t<option class=\"level-{depth}\" value=\"{}\"",
            esc_attr(ctx, &value)
        ));
        if page.id as i64 == value_intval(&get(args, "selected")) {
            out.push_str(" selected=\"selected\"");
        }
        out.push('>');
        let title = if page.post_title.is_empty() {
            crate::util::sprintf(
                &rf_l10n::__(ctx, "#%d (no title)", "default"),
                &[&page.id.to_string()],
            )
        } else {
            page.post_title.clone()
        };
        let title = apply_filters_str(ctx, "list_pages", title, &[pv]);
        out.push_str(&format!("{pad}{}</option>\n", esc_html(ctx, &title)));
    }
}

/// `get_term_feed_link( $term, $taxonomy, $feed )`.
pub fn get_term_feed_link(ctx: &Ctx, term: &Term, feed: &str) -> String {
    let feed = if feed.is_empty() {
        crate::query::get_default_feed(ctx)
    } else {
        feed.to_string()
    };
    let link = crate::links::provider(ctx).term_feed_link(ctx, term, &feed);
    match term.taxonomy.as_str() {
        "category" => apply_filters_str(ctx, "category_feed_link", link, &[json!(feed)]),
        "post_tag" => apply_filters_str(ctx, "tag_feed_link", link, &[json!(feed)]),
        _ => apply_filters_str(
            ctx,
            "taxonomy_feed_link",
            link,
            &[json!(feed), json!(term.taxonomy)],
        ),
    }
}

/// `Walker_Category`.
#[derive(Debug, Default)]
pub struct WalkerCategory {
    pub has_children: bool,
    pub max_pages: i64,
}

impl Walker for WalkerCategory {
    type Elem = Term;
    fn id(&self, e: &Term) -> u64 {
        e.term_id
    }
    fn parent(&self, e: &Term) -> u64 {
        e.parent
    }
    fn set_has_children(&mut self, has: bool) {
        self.has_children = has;
    }
    fn set_max_pages(&mut self, n: i64) {
        self.max_pages = n;
    }
    fn start_lvl(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        if get_s(args, "style") != "list" {
            return;
        }
        out.push_str(&format!(
            "{}<ul class='children'>\n",
            "\t".repeat(depth as usize)
        ));
    }
    fn end_lvl(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        if get_s(args, "style") != "list" {
            return;
        }
        out.push_str(&format!("{}</ul>\n", "\t".repeat(depth as usize)));
    }
    fn start_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        cat: &Term,
        depth: i64,
        args: &Map<String, Value>,
        extra: &[Value],
    ) {
        let tv = rf_models::terms::term_to_value(cat);
        let cat_name = apply_filters_str(
            ctx,
            "list_cats",
            esc_attr(ctx, &cat.name),
            std::slice::from_ref(&tv),
        );
        if cat_name.is_empty() {
            return;
        }
        let mut atts = Map::new();
        atts.insert("href".into(), json!(crate::links::get_term_link(ctx, cat)));
        if truthy(&get(args, "use_desc_for_title"))
            && !cat.description.is_empty()
            && cat.description != "0"
        {
            let d = apply_filters_str(
                ctx,
                "category_description",
                cat.description.clone(),
                std::slice::from_ref(&tv),
            );
            atts.insert("title".into(), json!(rf_formatting::phpfn::strip_tags(&d)));
        }
        let current = extra.first().cloned().unwrap_or(json!(0));
        let atts = apply_filters(
            ctx,
            "category_list_link_attributes",
            Value::Object(atts),
            &[
                tv.clone(),
                json!(depth),
                Value::Object(args.clone()),
                current,
            ],
        );
        let mut link = format!("<a{}>{cat_name}</a>", render_atts(ctx, &atts));
        if !empty_key(args, "feed_image") || !empty_key(args, "feed") {
            link.push(' ');
            if empty_key(args, "feed_image") {
                link.push('(');
            }
            link.push_str(&format!(
                "<a href=\"{}\"",
                esc_url(
                    ctx,
                    &get_term_feed_link(ctx, cat, &get_s(args, "feed_type"))
                )
            ));
            let mut name = String::new();
            let alt;
            if empty_key(args, "feed") {
                alt = format!(
                    " alt=\"{}\"",
                    crate::util::sprintf(
                        &rf_l10n::__(ctx, "Feed for all posts filed under %s", "default"),
                        &[&cat_name]
                    )
                );
            } else {
                alt = format!(" alt=\"{}\"", get_s(args, "feed"));
                name = get_s(args, "feed");
                if !empty_key(args, "title") {
                    link.push_str(&get_s(args, "title"));
                }
            }
            link.push('>');
            if empty_key(args, "feed_image") {
                link.push_str(&name);
            } else {
                link.push_str(&format!(
                    "<img src='{}'{alt} />",
                    esc_url(ctx, &get_s(args, "feed_image"))
                ));
            }
            link.push_str("</a>");
            if empty_key(args, "feed_image") {
                link.push(')');
            }
        }
        if !empty_key(args, "show_count") {
            link.push_str(&format!(
                " ({})",
                rf_l10n::number_format_i18n(ctx, cat.count as f64, 0)
            ));
        }
        if get_s(args, "style") == "list" {
            out.push_str("\t<li");
            let mut classes = vec![
                json!("cat-item"),
                json!(format!("cat-item-{}", cat.term_id)),
            ];
            if !empty_key(args, "current_category") {
                let include = get(args, "current_category");
                let current_terms = match rf_models::terms::query::get_terms(
                    ctx,
                    &json!({"taxonomy": cat.taxonomy, "include": include, "hide_empty": false}),
                ) {
                    Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
                    _ => Vec::new(),
                };
                for ct in current_terms {
                    if cat.term_id == ct.term_id {
                        classes.push(json!("current-cat"));
                        link = link.replace("<a", "<a aria-current=\"page\"");
                    } else if cat.term_id == ct.parent {
                        classes.push(json!("current-cat-parent"));
                    }
                    let mut cur = ct;
                    while cur.parent != 0 {
                        if cat.term_id == cur.parent {
                            classes.push(json!("current-cat-ancestor"));
                            break;
                        }
                        match rf_models::terms::get_term(ctx, cur.parent, &cat.taxonomy)
                            .ok()
                            .flatten()
                        {
                            Some(t) => cur = t,
                            None => break,
                        }
                    }
                }
            }
            let css = apply_filters(
                ctx,
                "category_css_class",
                Value::Array(classes),
                &[tv, json!(depth), Value::Object(args.clone())],
            );
            let css = crate::util::arr(&css)
                .iter()
                .map(vs)
                .collect::<Vec<_>>()
                .join(" ");
            if !css.is_empty() {
                out.push_str(&format!(" class=\"{}\"", esc_attr(ctx, &css)));
            }
            out.push_str(&format!(">{link}\n"));
        } else if args.get("separator").is_some_and(|v| !v.is_null()) {
            out.push_str(&format!("\t{link}{}\n", get_s(args, "separator")));
        } else {
            out.push_str(&format!("\t{link}<br />\n"));
        }
    }
    fn end_el(
        &mut self,
        _ctx: &Ctx,
        out: &mut String,
        _e: &Term,
        _depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        if get_s(args, "style") != "list" {
            return;
        }
        out.push_str("</li>\n");
    }
}

/// `Walker_CategoryDropdown`.
#[derive(Debug, Default)]
pub struct WalkerCategoryDropdown {
    pub has_children: bool,
}

impl Walker for WalkerCategoryDropdown {
    type Elem = Term;
    fn id(&self, e: &Term) -> u64 {
        e.term_id
    }
    fn parent(&self, e: &Term) -> u64 {
        e.parent
    }
    fn set_has_children(&mut self, has: bool) {
        self.has_children = has;
    }
    fn start_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        cat: &Term,
        depth: i64,
        args: &Map<String, Value>,
        _extra: &[Value],
    ) {
        let pad = "&nbsp;".repeat((depth * 3) as usize);
        let tv = rf_models::terms::term_to_value(cat);
        let cat_name = apply_filters_str(
            ctx,
            "list_cats",
            cat.name.clone(),
            std::slice::from_ref(&tv),
        );
        let vf = get_s(args, "value_field");
        let value = match tv.get(&vf) {
            Some(v) if !v.is_null() && !vf.is_empty() => vs(v),
            _ => cat.term_id.to_string(),
        };
        out.push_str(&format!(
            "\t<option class=\"level-{depth}\" value=\"{}\"",
            esc_attr(ctx, &value)
        ));
        if value == get_s(args, "selected") {
            out.push_str(" selected=\"selected\"");
        }
        out.push('>');
        out.push_str(&pad);
        out.push_str(&cat_name);
        if truthy(&get(args, "show_count")) {
            out.push_str(&format!(
                "&nbsp;&nbsp;({})",
                rf_l10n::number_format_i18n(ctx, cat.count as f64, 0)
            ));
        }
        out.push_str("</option>\n");
    }
}
