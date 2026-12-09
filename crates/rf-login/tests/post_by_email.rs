//! wp-mail.php (post by e-mail) against a fake POP3 server, compared with PHP: the page
//! output, the POP3 conversation and the posts created (charsets, quoted-printable,
//! RFC 2047 subjects, multipart/alternative, phone delimiters, author lookup).

mod support;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use support::*;

/// A minimal POP3 server serving the same mailbox to every connection; records commands.
struct FakePop3 {
    port: u16,
    log: Arc<Mutex<Vec<Vec<String>>>>,
}

impl FakePop3 {
    fn start(messages: Vec<Vec<u8>>) -> FakePop3 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let log2 = log.clone();
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                let messages = messages.clone();
                let log = log2.clone();
                std::thread::spawn(move || serve(stream, &messages, &log));
            }
        });
        FakePop3 { port, log }
    }
}

fn serve(mut s: TcpStream, messages: &[Vec<u8>], log: &Arc<Mutex<Vec<Vec<String>>>>) {
    let idx = {
        let mut l = log.lock().unwrap();
        l.push(vec![]);
        l.len() - 1
    };
    let _ = s.write_all(b"+OK fake POP3 ready <1896.697170952@127.0.0.1>\r\n");
    let mut r = BufReader::new(s.try_clone().unwrap());
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let cmd = line.trim_end().to_string();
        log.lock().unwrap()[idx].push(cmd.clone());
        let mut parts = cmd.splitn(2, ' ');
        let verb = parts.next().unwrap_or("").to_ascii_uppercase();
        let arg: usize = parts.next().and_then(|a| a.trim().parse().ok()).unwrap_or(0);
        let reply: Vec<u8> = match verb.as_str() {
            "USER" | "PASS" | "DELE" | "RSET" | "NOOP" => b"+OK\r\n".to_vec(),
            "STAT" => format!("+OK {} {}\r\n", messages.len(), messages.iter().map(Vec::len).sum::<usize>()).into_bytes(),
            "RETR" if arg >= 1 && arg <= messages.len() => {
                let m = &messages[arg - 1];
                let mut out = format!("+OK {} octets\r\n", m.len()).into_bytes();
                for l in m.split_inclusive(|&b| b == b'\n') {
                    if l.first() == Some(&b'.') {
                        out.push(b'.');
                    }
                    out.extend_from_slice(l);
                }
                out.extend_from_slice(b".\r\n");
                out
            }
            "QUIT" => {
                let _ = s.write_all(b"+OK bye\r\n");
                return;
            }
            _ => b"-ERR unknown\r\n".to_vec(),
        };
        if s.write_all(&reply).is_err() {
            return;
        }
    }
}

fn mailbox() -> Vec<Vec<u8>> {
    let m1 = "Return-Path: <admin@example.com>\r\n\
From: Admin <admin@example.com>\r\n\
To: post@example.com\r\n\
Subject: Hello world::hidden part\r\n\
Date: Wed, 20 Mar 2002 20:32:37 +0100 (CET)\r\n\
Content-Type: text/plain; charset=\"UTF-8\"\r\n\
\r\n\
First line with \u{fc}nicode.\r\n\
.A line starting with a dot\r\n\
Second line.\r\n";
    let mut m2: Vec<u8> = b"From: Stranger <stranger@example.org>\r\n\
Subject: =?ISO-8859-1?Q?Caf=E9?= =?utf-8?B?w6l0w6k=?= news\r\n\
Date: 21 Mar 2002 10:00:00 -0500\r\n\
Content-Type: text/plain; charset=iso-8859-1\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\
\r\n\
Ignored before the delimiter::Caf=E9 au lait, cr=E8me =\r\n\
br=FBl=E9e.\r\n"
        .to_vec();
    m2.extend_from_slice(b"Raw latin-1: \xe9t\xe9\r\n");
    let m3 = "From: someone@example.net\r\n\
Reply-To: admin@example.com\r\n\
Subject: Alternative\r\n\
Content-Type: multipart/alternative; \r\n\
\tboundary=\"BOUND\"\r\n\
\r\n\
--BOUND\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
plain version\r\n\
--BOUND\r\n\
Content-Type: text/html; charset=utf-8\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\
\r\n\
<div><p>HTML <b>bold</b> <script>x()</script><a href=3D\"/x\">link</a></p></div>\r\n\
--BOUND--\r\n";
    let m4 = "From: nobody@example.com\r\n\
Subject: <title>ignored</title>\r\n\
Content-Type: text/plain; charset=bogus-charset\r\n\
\r\n\
<title>Title From Body</title>Body text\r\n";
    vec![m1.as_bytes().to_vec(), m2, m3.as_bytes().to_vec(), m4.as_bytes().to_vec()]
}

const POSTS_SQL: &str = "SELECT CONCAT_WS('|', post_author, post_status, post_date, post_date_gmt, post_title, post_name, HEX(post_content)) FROM wp_posts WHERE ID > 100 OR post_title IN ('Hello world', 'Alternative') ORDER BY ID";

fn posts(db: &str) -> Vec<String> {
    let cfg = rf_core::testing::test_config(db);
    let conn = rf_core::db::Db::connect(&cfg).expect("db");
    // Posts without a Date header get the current time: normalize today's timestamps.
    let today = regex::Regex::new(r"20[2-9]\d-\d\d-\d\d \d\d:\d\d:\d\d").unwrap();
    conn.get_col(POSTS_SQL, ()).expect("sql").iter().map(|r| today.replace_all(r, "NOW").into_owned()).collect()
}

#[test]
fn wp_mail_php_fetches_and_posts() {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return;
    }
    let pop = FakePop3::start(mailbox());
    let Some(php) = PhpServer::start("rf_test_rf_login_pbe_php") else { return };
    let rs_db = "rf_test_rf_login_pbe_rs";
    let app = build_app(rs_db, |_| {});
    let setup = format!(
        "UPDATE wp_options SET option_value = CASE option_name WHEN 'mailserver_url' THEN '127.0.0.1' WHEN 'mailserver_port' THEN '{}' WHEN 'mailserver_login' THEN 'u' WHEN 'mailserver_pass' THEN 'p' ELSE option_value END",
        pop.port
    );
    for db in [php.db.as_str(), rs_db] {
        sql(db, &setup);
        // Fresh auto-increment window so both sides create the same IDs.
        sql(db, "ALTER TABLE wp_posts AUTO_INCREMENT = 101");
    }

    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    eprintln!("php {} {:?}\nrust {} {:?}", p.status, p.body, r.status, r.body);
    assert_eq!(p.status, r.status);
    assert_same("wp-mail.php", &p.body, &r.body);

    let log = pop.log.lock().unwrap().clone();
    assert_eq!(log.len(), 2, "one POP3 session per side");
    assert_eq!(log[0], log[1], "same POP3 conversation");

    let (pp, rp) = (posts(&php.db), posts(rs_db));
    assert_eq!(pp.len(), 4, "{pp:#?}");
    assert_eq!(pp, rp);

    // The rate limit now applies on both sides.
    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    assert_eq!((p.status, r.status), (429, 429));
}

#[test]
fn pop3_errors_match_php() {
    if !db_available() {
        return;
    }
    // Nothing listens on this port: the connect error page.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let Some(php) = PhpServer::start("rf_test_rf_login_pbeerr_php") else { return };
    let rs_db = "rf_test_rf_login_pbeerr_rs";
    let app = build_app(rs_db, |_| {});
    let setup = format!(
        "UPDATE wp_options SET option_value = CASE option_name WHEN 'mailserver_url' THEN '127.0.0.1' WHEN 'mailserver_port' THEN '{port}' WHEN 'mailserver_login' THEN 'u' WHEN 'mailserver_pass' THEN 'p' ELSE option_value END"
    );
    for db in [php.db.as_str(), rs_db] {
        sql(db, &setup);
    }
    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    assert_eq!(p.status, r.status);
    assert_same("wp-mail.php connect error", &p.body, &r.body);

    // An empty mailbox.
    let pop = FakePop3::start(vec![]);
    for db in [php.db.as_str(), rs_db] {
        sql(db, &format!("UPDATE wp_options SET option_value = '{}' WHERE option_name = 'mailserver_port'", pop.port));
        sql(db, "DELETE FROM wp_options WHERE option_name LIKE '%transient%mailserver_last_checked'");
    }
    let p = php.request("GET", "/wp-mail.php", &[], &[]);
    let r = run(&app, "GET", "/wp-mail.php", &[], &[]);
    assert_eq!(p.status, r.status);
    assert_same("wp-mail.php no mail", &p.body, &r.body);
}
