//! Port of `WP_Privacy_Policy_Content::get_default_content()`
//! (wp-admin/includes/class-wp-privacy-policy-content.php) — the suggested privacy policy
//! text WordPress puts into the draft "Privacy Policy" page at install time.

use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Ctx, Value, json};

/// Pure part of [`get_default_content`]: builds the strings for the given site URL
/// (`get_bloginfo( 'url', 'display' )`). Returns `(content, strings)`.
pub fn default_content_strings(
    site_url: &str,
    description: bool,
    blocks: bool,
) -> (String, Vec<String>) {
    default_content_strings_with(&|t: &str| t.to_string(), site_url, description, blocks)
}

/// [`default_content_strings`] with every `__()` string passed through `tr`.
pub fn default_content_strings_with(
    tr: &dyn Fn(&str) -> String,
    site_url: &str,
    description: bool,
    blocks: bool,
) -> (String, Vec<String>) {
    let suggested_text = format!(
        "<strong class=\"privacy-policy-tutorial\">{} </strong>",
        tr("Suggested text:")
    );
    let mut s: Vec<String> = Vec::new();
    let tut = |t: &str| format!("<p class=\"privacy-policy-tutorial\">{}</p>", tr(t));
    let h2b = |t: &str| format!("<h2 class=\"wp-block-heading\">{}</h2>", tr(t));
    let h2 = |t: &str| format!("<h2>{}</h2>", tr(t));
    let p = |t: &str| format!("<p>{}</p>", tr(t));
    let ps = |t: &str| format!("<p>{suggested_text}{}</p>", tr(t));

    if description {
        s.push("<div class=\"wp-suggested-text\">".into());
    }
    s.push(h2b("Who we are"));
    if description {
        s.push(tut("In this section you should note your site URL, as well as the name of the company, organization, or individual behind it, and some accurate contact information."));
        s.push(tut("The amount of information you may be required to show will vary depending on your local or national business regulations. You may, for example, be required to display a physical address, a registered address, or your company registration number."));
    } else {
        s.push(format!(
            "<p>{suggested_text}{}</p>",
            crate::l10n::sprintf(&tr("Our website address is: %s."), &[site_url])
        ));
    }
    if description {
        s.push(h2("What personal data we collect and why we collect it"));
        s.push(tut("In this section you should note what personal data you collect from users and site visitors. This may include personal data, such as name, email address, personal account preferences; transactional data, such as purchase information; and technical data, such as information about cookies."));
        s.push(tut("You should also note any collection and retention of sensitive personal data, such as data concerning health."));
        s.push(tut("In addition to listing what personal data you collect, you need to note why you collect it. These explanations must note either the legal basis for your data collection and retention or the active consent the user has given."));
        s.push(tut("Personal data is not just created by a user&#8217;s interactions with your site. Personal data is also generated from technical processes such as contact forms, comments, cookies, analytics, and third party embeds."));
        s.push(tut("By default WordPress does not collect any personal data about visitors, and only collects the data shown on the User Profile screen from registered users. However some of your plugins may collect personal data. You should add the relevant information below."));
    }
    s.push(h2b("Comments"));
    if description {
        s.push(tut("In this subsection you should note what information is captured through comments. We have noted the data which WordPress collects by default."));
    } else {
        s.push(ps("When visitors leave comments on the site we collect the data shown in the comments form, and also the visitor&#8217;s IP address and browser user agent string to help spam detection."));
        s.push(p("An anonymized string created from your email address (also called a hash) may be provided to the Gravatar service to see if you are using it. The Gravatar service privacy policy is available here: https://automattic.com/privacy/. After approval of your comment, your profile picture is visible to the public in the context of your comment."));
    }
    s.push(h2b("Media"));
    if description {
        s.push(tut("In this subsection you should note what information may be disclosed by users who can upload media files. All uploaded files are usually publicly accessible."));
    } else {
        s.push(ps("If you upload images to the website, you should avoid uploading images with embedded location data (EXIF GPS) included. Visitors to the website can download and extract any location data from images on the website."));
    }
    if description {
        s.push(h2("Contact forms"));
        s.push(tut("By default, WordPress does not include a contact form. If you use a contact form plugin, use this subsection to note what personal data is captured when someone submits a contact form, and how long you keep it. For example, you may note that you keep contact form submissions for a certain period for customer service purposes, but you do not use the information submitted through them for marketing purposes."));
    }
    s.push(h2b("Cookies"));
    if description {
        s.push(tut("In this subsection you should list the cookies your website uses, including those set by your plugins, social media, and analytics. We have provided the cookies which WordPress installs by default."));
    } else {
        s.push(ps("If you leave a comment on our site you may opt-in to saving your name, email address and website in cookies. These are for your convenience so that you do not have to fill in your details again when you leave another comment. These cookies will last for one year."));
        s.push(p("If you visit our login page, we will set a temporary cookie to determine if your browser accepts cookies. This cookie contains no personal data and is discarded when you close your browser."));
        s.push(p("When you log in, we will also set up several cookies to save your login information and your screen display choices. Login cookies last for two days, and screen options cookies last for a year. If you select &quot;Remember Me&quot;, your login will persist for two weeks. If you log out of your account, the login cookies will be removed."));
        s.push(p("If you edit or publish an article, an additional cookie will be saved in your browser. This cookie includes no personal data and simply indicates the post ID of the article you just edited. It expires after 1 day."));
    }
    if !description {
        s.push(h2b("Embedded content from other websites"));
        s.push(ps("Articles on this site may include embedded content (e.g. videos, images, articles, etc.). Embedded content from other websites behaves in the exact same way as if the visitor has visited the other website."));
        s.push(p("These websites may collect data about you, use cookies, embed additional third-party tracking, and monitor your interaction with that embedded content, including tracking your interaction with the embedded content if you have an account and are logged in to that website."));
    }
    if description {
        s.push(h2("Analytics"));
        s.push(tut("In this subsection you should note what analytics package you use, how users can opt out of analytics tracking, and a link to your analytics provider&#8217;s privacy policy, if any."));
        s.push(tut("By default WordPress does not collect any analytics data. However, many web hosting accounts collect some anonymous analytics data. You may also have installed a WordPress plugin that provides analytics services. In that case, add information from that plugin here."));
    }
    s.push(h2b("Who we share your data with"));
    if description {
        s.push(tut("In this section you should name and list all third party providers with whom you share site data, including partners, cloud-based services, payment processors, and third party service providers, and note what data you share with them and why. Link to their own privacy policies if possible."));
        s.push(tut(
            "By default WordPress does not share any personal data with anyone.",
        ));
    } else {
        s.push(ps(
            "If you request a password reset, your IP address will be included in the reset email.",
        ));
    }
    s.push(h2b("How long we retain your data"));
    if description {
        s.push(tut("In this section you should explain how long you retain personal data collected or processed by the website. While it is your responsibility to come up with the schedule of how long you keep each dataset for and why you keep it, that information does need to be listed here. For example, you may want to say that you keep contact form entries for six months, analytics records for a year, and customer purchase records for ten years."));
    } else {
        s.push(ps("If you leave a comment, the comment and its metadata are retained indefinitely. This is so we can recognize and approve any follow-up comments automatically instead of holding them in a moderation queue."));
        s.push(p("For users that register on our website (if any), we also store the personal information they provide in their user profile. All users can see, edit, or delete their personal information at any time (except they cannot change their username). Website administrators can also see and edit that information."));
    }
    s.push(h2b("What rights you have over your data"));
    if description {
        s.push(tut("In this section you should explain what rights your users have over their data and how they can invoke those rights."));
    } else {
        s.push(ps("If you have an account on this site, or have left comments, you can request to receive an exported file of the personal data we hold about you, including any data you have provided to us. You can also request that we erase any personal data we hold about you. This does not include any data we are obliged to keep for administrative, legal, or security purposes."));
    }
    s.push(h2b("Where your data is sent"));
    if description {
        s.push(tut("In this section you should list all transfers of your site data outside the European Union and describe the means by which that data is safeguarded to European data protection standards. This could include your web hosting, cloud storage, or other third party services."));
        s.push(tut("Where applicable, European data protection law requires personal data of individuals in the European Union or European Economic Area, and other personal data subject to that law, to be protected when transferred outside the European Union or European Economic Area. In addition to listing where the data is transferred, you should explain the legal basis and safeguards relied on for the transfer, such as an adequacy decision, Standard Contractual Clauses, or Binding Corporate Rules. You should also describe any supplementary measures used where relevant."));
    } else {
        s.push(ps(
            "Visitor comments may be checked through an automated spam detection service.",
        ));
    }
    if description {
        s.push(h2("Contact information"));
        s.push(tut("In this section you should provide a contact method for privacy-specific concerns. If you are required to have a Data Protection Officer, list their name and full contact details here as well."));
        s.push(h2("Additional information"));
        s.push(tut("If you use your site for commercial purposes and you engage in more complex collection or processing of personal data, you should note the following information in your privacy policy in addition to the information we have already discussed."));
        s.push(h2("How we protect your data"));
        s.push(tut("In this section you should explain what measures you have taken to protect your users&#8217; data. This could include technical measures such as encryption; security measures such as two factor authentication; and measures such as staff training in data protection. If you have carried out a Privacy Impact Assessment, you can mention it here too."));
        s.push(h2("What data breach procedures we have in place"));
        s.push(tut("In this section you should explain what procedures you have in place to deal with data breaches, either potential or real, such as internal reporting systems, contact mechanisms, or bug bounties."));
        s.push(h2("What third parties we receive data from"));
        s.push(tut("If your website receives data about users from third parties, including advertisers, this information must be included within the section of your privacy policy dealing with third party data."));
        s.push(h2(
            "What automated decision making and/or profiling we do with user data",
        ));
        s.push(tut("If your website provides a service which includes automated decision making - for example, allowing customers to apply for credit, or aggregating their data into an advertising profile - you must note that this is taking place, and include information about how that information is used, what decisions are made with that aggregated data, and what rights users have over decisions made without human intervention."));
        s.push(h2("Industry regulatory disclosure requirements"));
        s.push(tut("If you are a member of a regulated industry, or if you are subject to additional privacy laws, you may be required to disclose that information here."));
        s.push("</div>".into());
    }

    if blocks {
        for st in s.iter_mut() {
            if st.starts_with("<p>") {
                *st = format!("<!-- wp:paragraph -->\n{st}\n<!-- /wp:paragraph -->\n");
            }
            if st.starts_with("<h2 ") {
                *st = format!("<!-- wp:heading -->\n{st}\n<!-- /wp:heading -->\n");
            }
        }
    }
    (s.concat(), s)
}

/// `WP_Privacy_Policy_Content::get_default_content( $description, $blocks )` — applies the
/// (deprecated) `wp_get_default_privacy_policy_content` filter.
pub fn get_default_content(ctx: &Ctx, description: bool, blocks: bool) -> String {
    let home = rf_core::links::home_url(ctx, "");
    let url = apply_filters_str(ctx, "bloginfo_url", home, &[json!("url")]);
    let tr = |t: &str| crate::l10n::__(ctx, t);
    let (content, strings) = default_content_strings_with(&tr, &url, description, blocks);
    let v = apply_filters(
        ctx,
        "wp_get_default_privacy_policy_content",
        Value::String(content),
        &[json!(strings), json!(description), json!(blocks)],
    );
    rf_core::php::to_php_string(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:8082";

    #[test]
    fn matches_php_output() {
        for (d, b, php) in [
            (
                false,
                false,
                include_str!("../tests/fixtures/privacy_d0_b0.html"),
            ),
            (
                false,
                true,
                include_str!("../tests/fixtures/privacy_d0_b1.html"),
            ),
            (
                true,
                false,
                include_str!("../tests/fixtures/privacy_d1_b0.html"),
            ),
            (
                true,
                true,
                include_str!("../tests/fixtures/privacy_d1_b1.html"),
            ),
        ] {
            assert_eq!(
                default_content_strings(URL, d, b).0,
                php,
                "description={d} blocks={b}"
            );
        }
    }
}
