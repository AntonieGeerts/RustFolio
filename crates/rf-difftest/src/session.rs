//! Session sharing: make both servers use the *same* logged-in session.
//!
//! WordPress nonces are `hash(tick | action | user id | session token)` keyed with the
//! `NONCE_*` salts (identical in both generated `wp-config.php` files), and auth cookies are
//! HMACs over `user | pass-frag | expiration | token` keyed with the `*_KEY`/`*_SALT` constants.
//! So once both servers know the same session token, every nonce, every auth cookie and the
//! REST nonce are byte-identical on both sides and can be compared exactly instead of masked:
//! a wrong nonce action, a wrong tick or a wrong hash in RustFolio becomes a visible difference.
//!
//! [`share_session`] copies the `session_tokens` user meta of the PHP login into the RustFolio
//! database and gives the RustFolio site the PHP cookie jar (cookie names re-hashed with the
//! RustFolio `COOKIEHASH`) and the PHP REST nonce. It also makes logged-in comparison possible
//! when RustFolio's own `wp-login.php` does not work yet.

use crate::http::Site;
use crate::normalize::hex_md5;
use mysql::prelude::Queryable;

/// What [`share_session`] did (for the report notes).
#[derive(Debug, Clone)]
pub struct Shared {
    pub user_login: String,
    pub user_id: u64,
    pub cookies: usize,
}

/// URL-decode (`%XX`, `+` stays) a cookie value.
fn pct_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

/// `user_login` and session token from a `wordpress_logged_in_*` cookie value
/// (`login|expiration|token|hmac`, URL-encoded).
pub fn parse_auth_cookie(value: &str) -> Option<(String, String)> {
    let v = pct_decode(value);
    let parts: Vec<&str> = v.split('|').collect();
    if parts.len() != 4 || parts[0].is_empty() || parts[2].is_empty() {
        return None;
    }
    Some((parts[0].to_string(), parts[2].to_string()))
}

/// Copy the PHP session (cookies, REST nonce, `session_tokens` meta) to the RustFolio side.
///
/// `php_db`/`rs_db` are `mysql://` URLs of the two sites' databases; `prefix` the table prefix.
pub fn share_session(
    php: &Site,
    rs: &Site,
    php_db: &str,
    rs_db: &str,
    prefix: &str,
) -> Result<Shared, String> {
    let php_hash = hex_md5(&php.base);
    let rs_hash = hex_md5(&rs.base);
    let cookies = php.jar.lock().unwrap().entries();
    let logged_in = cookies
        .iter()
        .find(|(n, _, _)| n.starts_with("wordpress_logged_in_"))
        .ok_or("the PHP cookie jar has no wordpress_logged_in_* cookie")?;
    let (login, _token) =
        parse_auth_cookie(&logged_in.1).ok_or("cannot parse the PHP logged-in cookie")?;

    let connect = |url: &str| -> Result<mysql::Conn, String> {
        let opts =
            mysql::Opts::from_url(url).map_err(|e| format!("bad database url {url}: {e}"))?;
        mysql::Conn::new(opts).map_err(|e| format!("cannot connect to {url}: {e}"))
    };
    let mut a = connect(php_db)?;
    let user_id: u64 = a
        .exec_first(
            format!("SELECT ID FROM {prefix}users WHERE user_login = ?"),
            (login.as_str(),),
        )
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("user {login} not found in the PHP database"))?;
    let sessions: String = a
        .exec_first(
            format!(
                "SELECT meta_value FROM {prefix}usermeta WHERE user_id = ? AND meta_key = 'session_tokens' ORDER BY umeta_id DESC LIMIT 1"
            ),
            (user_id,),
        )
        .map_err(|e| e.to_string())?
        .ok_or("no session_tokens meta for the PHP login")?;

    let mut b = connect(rs_db)?;
    let rs_login: Option<String> = b
        .exec_first(
            format!("SELECT user_login FROM {prefix}users WHERE ID = ?"),
            (user_id,),
        )
        .map_err(|e| e.to_string())?;
    if rs_login.as_deref() != Some(login.as_str()) {
        return Err(format!(
            "user {user_id} is {rs_login:?} in the RustFolio database, not {login:?} (databases out of sync?)"
        ));
    }
    b.exec_drop(
        format!("DELETE FROM {prefix}usermeta WHERE user_id = ? AND meta_key = 'session_tokens'"),
        (user_id,),
    )
    .map_err(|e| e.to_string())?;
    b.exec_drop(
        format!(
            "INSERT INTO {prefix}usermeta (user_id, meta_key, meta_value) VALUES (?, 'session_tokens', ?)"
        ),
        (user_id, sessions.as_str()),
    )
    .map_err(|e| e.to_string())?;

    {
        let mut jar = rs.jar.lock().unwrap();
        jar.clear();
        for (name, value, path) in &cookies {
            jar.set(&name.replace(&php_hash, &rs_hash), value, path);
        }
    }
    *rs.rest_nonce.lock().unwrap() = php.rest_nonce.lock().unwrap().clone();
    Ok(Shared {
        user_login: login,
        user_id,
        cookies: cookies.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_cookie() {
        assert_eq!(
            parse_auth_cookie("admin%7C1765400000%7CAbCdEf123%7Cdeadbeef"),
            Some(("admin".into(), "AbCdEf123".into()))
        );
        assert_eq!(parse_auth_cookie("x|1|2"), None);
    }

    /// Against the dev MySQL (skipped when it is not reachable): two scratch databases with
    /// minimal users/usermeta tables.
    #[test]
    fn shares_session_between_databases() {
        let root = "mysql://root@127.0.0.1:3307";
        let Ok(mut c) = mysql::Opts::from_url(root)
            .map_err(|e| e.to_string())
            .and_then(|o| mysql::Conn::new(o).map_err(|e| e.to_string()))
        else {
            eprintln!("skipped: MySQL at 127.0.0.1:3307 not reachable");
            return;
        };
        for (db, sessions) in [
            ("rf_test_difftest_sess_php", "a:1:{s:64:\"php\";a:0:{}}"),
            ("rf_test_difftest_sess_rs", "a:1:{s:64:\"rs-own\";a:0:{}}"),
        ] {
            c.query_drop(format!("DROP DATABASE IF EXISTS {db}"))
                .unwrap();
            c.query_drop(format!("CREATE DATABASE {db}")).unwrap();
            c.query_drop(format!("CREATE TABLE {db}.wp_users (ID bigint unsigned PRIMARY KEY, user_login varchar(60))")).unwrap();
            c.query_drop(format!("CREATE TABLE {db}.wp_usermeta (umeta_id bigint unsigned AUTO_INCREMENT PRIMARY KEY, user_id bigint unsigned, meta_key varchar(255), meta_value longtext)")).unwrap();
            c.query_drop(format!("INSERT INTO {db}.wp_users VALUES (1, 'admin')"))
                .unwrap();
            c.exec_drop(
                format!("INSERT INTO {db}.wp_usermeta (user_id, meta_key, meta_value) VALUES (1, 'session_tokens', ?)"),
                (sessions,),
            )
            .unwrap();
        }
        let t = std::time::Duration::from_secs(1);
        let php = Site::new("php", "http://127.0.0.1:8083", t);
        let rs = Site::new("rs", "http://127.0.0.1:8091", t);
        let ph = hex_md5("http://127.0.0.1:8083");
        let rh = hex_md5("http://127.0.0.1:8091");
        {
            let mut j = php.jar.lock().unwrap();
            j.set(
                &format!("wordpress_logged_in_{ph}"),
                "admin%7C1999999999%7CTOKEN%7Chmac",
                "/",
            );
            j.set(&format!("wordpress_{ph}"), "admin%7Cx", "/wp-admin");
            rs.jar.lock().unwrap().set("stale", "1", "/");
        }
        *php.rest_nonce.lock().unwrap() = Some("0123456789".into());
        let sh = share_session(
            &php,
            &rs,
            &format!("{root}/rf_test_difftest_sess_php"),
            &format!("{root}/rf_test_difftest_sess_rs"),
            "wp_",
        )
        .unwrap();
        assert_eq!(
            (sh.user_login.as_str(), sh.user_id, sh.cookies),
            ("admin", 1, 2)
        );
        let v: Vec<String> = c
            .query("SELECT meta_value FROM rf_test_difftest_sess_rs.wp_usermeta WHERE meta_key='session_tokens'")
            .unwrap();
        assert_eq!(v, vec!["a:1:{s:64:\"php\";a:0:{}}".to_string()]);
        let mut names = rs.jar.lock().unwrap().names();
        names.sort();
        assert_eq!(
            names,
            vec![
                format!("wordpress_{rh}"),
                format!("wordpress_logged_in_{rh}")
            ]
        );
        assert_eq!(rs.rest_nonce.lock().unwrap().as_deref(), Some("0123456789"));
        for db in ["rf_test_difftest_sess_php", "rf_test_difftest_sess_rs"] {
            c.query_drop(format!("DROP DATABASE {db}")).unwrap();
        }
    }
}
