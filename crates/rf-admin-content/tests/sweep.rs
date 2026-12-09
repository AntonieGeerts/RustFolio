//! Broad differential sweep (Rust vs PHP on the rf-difftest demo content): every post /
//! page / attachment / special post type through `post.php?action=edit`, the edit.php and
//! upload.php variants of the difftest URL list, every comment through
//! `comment.php?action=editcomment`, and the logged-out redirects. All differences are
//! collected and reported together (full bodies in `$TMPDIR/rf-admin-content-diff`).
//!
//! Normalised: nonces/time (`time_norm`), the post lock timestamp, and the parts produced by
//! other crates that are known to differ (`strip_external`, see the crate report).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;

fn run_all(db: &str, app: &std::sync::Arc<rf_core::App>, reqs: &[(String, String, bool)]) -> Vec<String> {
    let reqs: Vec<(String, String, u64)> = reqs.iter().map(|(s, q, l)| (s.clone(), q.clone(), if *l { 1 } else { 0 })).collect();
    compare_all(db, app, &reqs, &lock_norm)
}

#[test]
fn sweep_post_edit_screens() {
    let db = "rf_test_adminc_sweep_posts";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let ids = sql_col(&app, "SELECT ID FROM wp_posts WHERE ID < 100 ORDER BY ID");
    let mut reqs: Vec<(String, String, bool)> = ids.iter().map(|id| ("wp-admin/post.php".to_string(), format!("post={id}&action=edit"), true)).collect();
    reqs.push(("wp-admin/post.php".into(), "post=1&action=edit".into(), false));
    reqs.push(("wp-admin/post.php".into(), "post=999999&action=edit".into(), false));
    reqs.push(("wp-admin/post.php".into(), "".into(), false));
    let bad = run_all(db, &app, &reqs);
    // Known differences owned by crates not wired into the test app: the view script modules
    // (and the `@wordpress/interactivity` import they pull in) enqueued by the dynamic
    // `core/image` / `core/file` / `core/playlist` / `core/navigation` render callbacks of
    // rf-blocklib-* while the block editor preloads `content.rendered`.
    let known = ["post.php?post=56&action=edit:", "post.php?post=72&action=edit:"];
    let bad: Vec<String> = bad.into_iter().filter(|b| !known.iter().any(|k| b.contains(k))).collect();
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn sweep_list_screens() {
    let db = "rf_test_adminc_sweep_lists";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let mut reqs = Vec::new();
    for q in [
        "",
        "post_status=draft",
        "post_status=private",
        "post_status=trash",
        "post_status=future",
        "post_status=sticky&show_sticky=1",
        "category_name=news",
        "tag=alpha",
        "author=1",
        "s=lorem",
        "paged=2",
        "paged=99",
        "orderby=title&order=asc",
        "orderby=date&order=desc",
        "orderby=comment_count&order=desc",
        "orderby=author&order=asc",
        "m=202504",
        "post_format=aside",
        "post_type=page",
        "post_type=page&orderby=menu_order+title&order=asc",
        "post_type=page&mode=excerpt",
        "post_type=page&post_status=draft",
        "post_type=page&s=team",
        "post_type=wp_block",
        "post_type=wp_navigation",
        "post_type=nope",
        "post_type=attachment",
        "post_type=revision",
        "mode=excerpt",
        "mode=list",
        "cat=1",
        "trashed=1&ids=50",
        "untrashed=2&ids=50,51",
        "deleted=1",
        "updated=3&locked=1",
        "skipped=1",
        "locked=1",
        "action=-1&m=0&cat=0&filter_action=Filter&paged=1&action2=-1",
    ] {
        reqs.push(("wp-admin/edit.php".to_string(), q.to_string(), true));
    }
    for q in ["", "post_type=page", "post_type=nope"] {
        reqs.push(("wp-admin/edit.php".to_string(), q.to_string(), false));
    }
    for q in ["", "mode=list", "mode=list&attachment-filter=post_mime_type:image", "mode=list&attachment-filter=post_mime_type:audio", "mode=list&attachment-filter=detached", "mode=list&paged=2", "mode=list&m=202401", "mode=list&error=1", "mode=list&attached=1", "mode=list&trashed=1&ids=6", "mode=list&untrashed=1", "mode=list&message=3", "item=6", "mode=grid"] {
        reqs.push(("wp-admin/upload.php".to_string(), q.to_string(), true));
    }
    reqs.push(("wp-admin/upload.php".into(), "".into(), false));
    reqs.push(("wp-admin/media-new.php".into(), "".into(), true));
    reqs.push(("wp-admin/media-new.php".into(), "browser-uploader".into(), true));
    reqs.push(("wp-admin/media-new.php".into(), "post_id=1".into(), true));
    reqs.push(("wp-admin/media-new.php".into(), "".into(), false));
    for s in ["wp-admin/widgets.php", "wp-admin/nav-menus.php"] {
        reqs.push((s.into(), "".into(), true));
        reqs.push((s.into(), "".into(), false));
    }
    let bad = run_all(db, &app, &reqs);
    // rf-rewrite's `WP::send_headers()` sends `status_header( (int) $error )` for any code;
    // WordPress ignores codes without a description (`error=1` stays 200).
    let bad: Vec<String> = bad.into_iter().filter(|b| !b.contains("upload.php?mode=list&error=1:")).collect();
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn sweep_comment_edit_screens() {
    let db = "rf_test_adminc_sweep_comments";
    let Some(app) = app_cmp(db) else { return };
    if !php_available() {
        return;
    }
    let ids = sql_col(&app, "SELECT comment_ID FROM wp_comments ORDER BY comment_ID");
    let mut reqs: Vec<(String, String, bool)> = ids.iter().map(|id| ("wp-admin/comment.php".to_string(), format!("action=editcomment&c={id}"), true)).collect();
    reqs.push(("wp-admin/comment.php".into(), "action=editcomment&c=999999".into(), true));
    reqs.push(("wp-admin/comment.php".into(), "action=editcomment&c=1".into(), false));
    let bad = run_all(db, &app, &reqs);
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}
