//! Development aid (ignored by default): compare a list of URLs on both sides and print a
//! summary of the first differences. `RF_SURVEY_URLS="/ /hello-world/"` overrides the list,
//! `RF_SURVEY_THEME`, `RF_SURVEY_PERMALINKS`, `RF_SURVEY_FRONT=page` pick the variant.

mod common;
use common::*;

#[test]
#[ignore]
fn survey() {
    let theme: &'static str = Box::leak(
        std::env::var("RF_SURVEY_THEME")
            .unwrap_or("twentytwentyfive".into())
            .into_boxed_str(),
    );
    let permalinks: &'static str = Box::leak(
        std::env::var("RF_SURVEY_PERMALINKS")
            .unwrap_or("/%postname%/".into())
            .into_boxed_str(),
    );
    let static_front = std::env::var("RF_SURVEY_FRONT").is_ok_and(|v| v == "page");
    let v = Variant {
        theme,
        permalinks,
        static_front,
    };
    let Some(site) = site("rf_test_frontend_survey", v) else {
        return;
    };
    println!("mask ({}): {:?}", site.mask.len(), site.mask);
    let urls = std::env::var("RF_SURVEY_URLS").unwrap_or("/".into());
    let user: Option<u64> = std::env::var("RF_SURVEY_USER")
        .ok()
        .and_then(|u| u.parse().ok());
    let cookies = user.map(|u| site.login_cookies(u)).unwrap_or_default();
    let dir = std::env::temp_dir().join("rf-frontend-diff");
    let _ = std::fs::create_dir_all(&dir);
    let mut same = 0;
    let mut total = 0;
    for url in urls.split_whitespace() {
        total += 1;
        let r = Req::get(url).with_cookies(&cookies);
        let rs = site.rust(&r);
        let ph = site.php(&r);
        let (a, b) = (normalize(&rs.body), normalize(&ph.body));
        let mut rh = compared_headers(&rs);
        let mut phh = compared_headers(&ph);
        rh.sort();
        phh.sort();
        let name = url.replace(['/', '?', '&', '='], "_");
        let _ = std::fs::write(dir.join(format!("{name}.rust.html")), &a);
        let _ = std::fs::write(dir.join(format!("{name}.php.html")), &b);
        if a == b && rs.status == ph.status && rh == phh {
            same += 1;
            println!("SAME {url}");
            continue;
        }
        println!("DIFF {url}: status {} vs {}", rs.status, ph.status);
        if rh != phh {
            println!("  headers rust: {rh:?}\n  headers php:  {phh:?}");
        }
        if a != b {
            println!("{}", first_diff(&a, &b, 4));
        }
    }
    println!("{same}/{total} identical");
}
