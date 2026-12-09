//! Command line and orchestration.

use crate::compare;
use crate::discover::{self, BuiltinOptions};
use crate::http::{Fetched, Site};
use crate::normalize::{NormOptions, Normalizer};
use crate::report::{self, Row, RunInfo};
use crate::spec::{self, Auth, ReqSpec};
use regex::Regex;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

pub const USAGE: &str = "\
rf-difftest — compare RustFolio with PHP WordPress request by request

USAGE:
  rf-difftest --php URL --rs URL [options]

OPTIONS:
  --php URL              PHP WordPress base URL (e.g. http://127.0.0.1:8083)
  --rs URL               RustFolio base URL (e.g. http://127.0.0.1:8091)
  --php-alias URL        another origin that means the PHP site (repeatable)
  --rs-alias URL         another origin that means the RustFolio site (repeatable)
  --login USER:PASS      log in through wp-login.php on both servers; enables @admin/@both requests
  --urls FILE            extra requests in the URL-file format (repeatable; see README)
  --crawl N              follow up to N new same-site links found in responses (default 150, 0 = off)
  --crawl-admin N        with --login, follow up to N new wp-admin links found in logged-in admin
                         pages (serial, after the other requests; default 0)
  --filter REGEX         only requests whose 'METHOD /path [label]' matches
  --exclude REGEX        skip requests whose 'METHOD /path [label]' matches
  --only-failures        list only differing requests in the summary
  --allow-reorder        count bodies that differ only in element/line order as identical
                         (MySQL tie ordering; meant for PHP-vs-PHP validation runs)
  --out DIR              report root (default: <crate>/reports); a timestamped subdirectory is created
  --jobs N               parallel workers for read-only anonymous requests (default 4)
  --db URL               derive requests from this database (default mysql://root@127.0.0.1:3307/rf_cmp_php; 'none' = off)
  --db-prefix PREFIX     table prefix (default wp_)
  --php-db URL           database of the PHP site, for session sharing (default: --db)
  --rs-db URL            database of the RustFolio site: enables session sharing (after logging in on
                         both servers, the PHP session is copied to RustFolio, so cookies, nonces and
                         the REST nonce are identical and compared exactly; also makes logged-in
                         comparison possible when RustFolio's login does not work)
  --no-share-session     with --rs-db, keep the two independent logins (nonces of logged-in
                         responses are then masked)
  --no-builtin           do not add the built-in request list
  --no-admin             skip wp-admin and admin-ajax requests
  --no-rest              skip the built-in REST requests
  --no-xmlrpc            skip XML-RPC calls
  --no-writes            skip the content-changing requests of the final phase (REST/XML-RPC
                         creates, guest comment, delete)
  --auth-all             with --login, fetch every anonymous request logged in too
  --assets               also crawl/compare static assets (css/js/images)
  --ignore-ver           normalize all ver= query values
  --keep-nonces          never mask nonces (default: masked only in logged-in responses without a
                         shared session; anonymous nonces are deterministic and compared exactly)
  --mask-nonces          always mask nonces (also anonymous and shared-session responses)
  --now-slack SECS       tolerance around request time for 'now' timestamps (default 300)
  --ignore-header NAME   do not compare this response header (repeatable)
  --normalize 'RE=>REP'  extra normalization rule applied to both sides (repeatable)
  --timeout SECS         per-request timeout (default 60)
  --limit N              stop after N requests (after filtering)
  --rerun REPORT_DIR     only replay the differing requests of a previous report (no built-ins, db, crawl)
  --save-bodies          write the normalized bodies of differing responses
  --list                 print the request list and exit
  --force                run even if a server is not reachable
  --quiet                no progress output
  -h, --help             this help

Exit status: 0 = every request identical, 1 = differences found, 2 = usage/setup error.
";

#[derive(Debug, Clone)]
pub struct Options {
    pub php: String,
    pub rs: String,
    pub php_aliases: Vec<String>,
    pub rs_aliases: Vec<String>,
    pub login: Option<(String, String)>,
    pub urls_files: Vec<PathBuf>,
    pub crawl: usize,
    pub crawl_admin: usize,
    pub filter: Option<Regex>,
    pub exclude: Option<Regex>,
    pub only_failures: bool,
    pub allow_reorder: bool,
    pub out: PathBuf,
    pub jobs: usize,
    pub db: Option<String>,
    pub db_prefix: String,
    pub php_db: Option<String>,
    pub rs_db: Option<String>,
    pub share_session: bool,
    pub writes: bool,
    pub mask_nonces: bool,
    pub builtin: bool,
    pub admin: bool,
    pub rest: bool,
    pub xmlrpc: bool,
    pub auth_all: bool,
    pub assets: bool,
    pub norm: NormOptions,
    pub rules: Vec<String>,
    pub timeout: u64,
    pub limit: Option<usize>,
    pub save_bodies: bool,
    pub rerun: Option<PathBuf>,
    pub list: bool,
    pub force: bool,
    pub quiet: bool,
    pub args: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            php: String::new(),
            rs: String::new(),
            php_aliases: vec![],
            rs_aliases: vec![],
            login: None,
            urls_files: vec![],
            crawl: 150,
            crawl_admin: 0,
            filter: None,
            exclude: None,
            only_failures: false,
            allow_reorder: false,
            out: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("reports"),
            jobs: 4,
            db: Some("mysql://root@127.0.0.1:3307/rf_cmp_php".into()),
            db_prefix: "wp_".into(),
            php_db: None,
            rs_db: None,
            share_session: true,
            writes: true,
            mask_nonces: false,
            builtin: true,
            admin: true,
            rest: true,
            xmlrpc: true,
            auth_all: false,
            assets: false,
            norm: NormOptions::default(),
            rules: vec![],
            timeout: 60,
            limit: None,
            save_bodies: false,
            rerun: None,
            list: false,
            force: false,
            quiet: false,
            args: vec![],
        }
    }
}

/// Parse command-line arguments (without the program name).
pub fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        args: args.to_vec(),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = || -> Result<String, String> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let num = |s: String, f: &str| {
            s.parse::<usize>()
                .map_err(|_| format!("{f}: not a number: {s}"))
        };
        match flag.as_str() {
            "--php" => o.php = value()?,
            "--rs" => o.rs = value()?,
            "--php-alias" => o.php_aliases.push(value()?),
            "--rs-alias" => o.rs_aliases.push(value()?),
            "--login" => {
                let v = value()?;
                let (u, p) = v.split_once(':').ok_or("--login expects USER:PASS")?;
                o.login = Some((u.to_string(), p.to_string()));
            }
            "--urls" => o.urls_files.push(PathBuf::from(value()?)),
            "--crawl" => o.crawl = num(value()?, "--crawl")?,
            "--crawl-admin" => o.crawl_admin = num(value()?, "--crawl-admin")?,
            "--filter" => {
                o.filter = Some(Regex::new(&value()?).map_err(|e| format!("--filter: {e}"))?)
            }
            "--exclude" => {
                o.exclude = Some(Regex::new(&value()?).map_err(|e| format!("--exclude: {e}"))?)
            }
            "--only-failures" => o.only_failures = true,
            "--allow-reorder" => o.allow_reorder = true,
            "--out" => o.out = PathBuf::from(value()?),
            "--jobs" => o.jobs = num(value()?, "--jobs")?.max(1),
            "--db" => {
                let v = value()?;
                o.db = if v == "none" || v.is_empty() {
                    None
                } else {
                    Some(v)
                };
            }
            "--db-prefix" => o.db_prefix = value()?,
            "--php-db" => o.php_db = Some(value()?),
            "--rs-db" => o.rs_db = Some(value()?),
            "--no-share-session" => o.share_session = false,
            "--no-writes" => o.writes = false,
            "--mask-nonces" => o.mask_nonces = true,
            "--no-builtin" => o.builtin = false,
            "--no-admin" => o.admin = false,
            "--no-rest" => o.rest = false,
            "--no-xmlrpc" => o.xmlrpc = false,
            "--auth-all" => o.auth_all = true,
            "--assets" => o.assets = true,
            "--ignore-ver" => o.norm.ignore_ver = true,
            "--keep-nonces" => o.norm.nonces = false,
            "--now-slack" => o.norm.now_slack = num(value()?, "--now-slack")? as i64,
            "--normalize" => o.rules.push(value()?),
            "--ignore-header" => o.norm.ignore_headers.push(value()?.to_ascii_lowercase()),
            "--timeout" => o.timeout = num(value()?, "--timeout")? as u64,
            "--limit" => o.limit = Some(num(value()?, "--limit")?),
            "--save-bodies" => o.save_bodies = true,
            "--rerun" => o.rerun = Some(PathBuf::from(value()?)),
            "--list" => o.list = true,
            "--force" => o.force = true,
            "--quiet" | "-q" => o.quiet = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
        i += 1;
    }
    if o.php.is_empty() || o.rs.is_empty() {
        return Err("--php and --rs are required".into());
    }
    o.php = o.php.trim_end_matches('/').to_string();
    o.rs = o.rs.trim_end_matches('/').to_string();
    Ok(o)
}

/// Entry point of the binary. Returns the process exit status.
pub fn main_with_args(args: Vec<String>) -> i32 {
    let o = match parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            if e.is_empty() {
                print!("{USAGE}");
                return 0;
            }
            eprintln!("rf-difftest: {e}\n\n{USAGE}");
            return 2;
        }
    };
    match run(&o) {
        Ok(Outcome {
            all_identical: true,
            ..
        }) => 0,
        Ok(_) => 1,
        Err(e) => {
            eprintln!("rf-difftest: {e}");
            2
        }
    }
}

/// Result of a run.
pub struct Outcome {
    pub all_identical: bool,
    pub report_dir: Option<PathBuf>,
    pub rows: Vec<Row>,
}

/// Build the request list (built-in + database + URL files), filtered.
pub fn collect_specs(o: &Options) -> Result<(Vec<ReqSpec>, Vec<String>), String> {
    let mut notes = Vec::new();
    let mut specs: Vec<ReqSpec> = Vec::new();
    if let Some(dir) = &o.rerun {
        specs.extend(report::failed_specs(dir)?);
    } else if o.builtin {
        specs.extend(discover::builtin_specs(&BuiltinOptions {
            login: o.login.clone(),
            admin: o.admin,
            xmlrpc: o.xmlrpc,
            rest: o.rest,
            writes: o.writes,
        }));
    }
    if let Some(db) = o.db.as_ref().filter(|_| o.rerun.is_none()) {
        match discover::db_specs(db, &o.db_prefix) {
            Ok(v) => specs.extend(v),
            Err(e) => notes.push(format!("database discovery skipped: {e}")),
        }
    }
    for f in &o.urls_files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        specs.extend(spec::parse_url_file(&text).map_err(|e| format!("{}: {e}", f.display()))?);
    }
    if !o.admin {
        specs.retain(|s| !s.path.starts_with("/wp-admin"));
    }
    // Content-changing requests run last, in list order.
    let (writes, mut specs): (Vec<ReqSpec>, Vec<ReqSpec>) =
        specs.into_iter().partition(|s| s.write);
    specs.extend(writes);
    if o.auth_all {
        discover::widen_auth(&mut specs);
    }
    // Discovered/listed requests may embed the PHP origin (e.g. `?url=http%3A%2F%2F…`): use
    // placeholders so that each server receives its own origin.
    for s in specs.iter_mut() {
        s.path = crate::http::origin_to_tokens(&o.php, &s.path);
        if let Some(b) = &s.body {
            s.body = Some(crate::http::origin_to_tokens(&o.php, b));
        }
    }
    let mut specs = spec::dedupe(specs);
    specs.retain(|s| keep(o, s));
    if let Some(n) = o.limit {
        specs.truncate(n);
    }
    Ok((specs, notes))
}

fn keep(o: &Options, s: &ReqSpec) -> bool {
    let d = s.display();
    o.filter.as_ref().map(|r| r.is_match(&d)).unwrap_or(true)
        && !o.exclude.as_ref().map(|r| r.is_match(&d)).unwrap_or(false)
}

struct Job {
    order: usize,
    spec: ReqSpec,
    auth: Auth,
}

struct Done {
    order: usize,
    spec: ReqSpec,
    auth: Auth,
    php: Fetched,
    rs: Fetched,
}

/// Run a full comparison and write the report.
pub fn run(o: &Options) -> Result<Outcome, String> {
    let started = chrono::Local::now();
    let (mut specs, mut notes) = collect_specs(o)?;
    if o.list {
        for s in &specs {
            let auth = match s.auth {
                spec::AuthMode::Anon => "@anon",
                spec::AuthMode::Admin => "@admin",
                spec::AuthMode::Both => "@both",
            };
            let serial = match (s.write, s.serial) {
                (true, _) => " @write",
                (false, true) => " @serial",
                _ => "",
            };
            let body = s
                .body
                .as_deref()
                .map(|b| format!(" {}", b.replace('\n', "\\n")))
                .unwrap_or_default();
            println!("{auth}{serial} {} {}{body}", s.method, s.path);
        }
        return Ok(Outcome {
            all_identical: true,
            report_dir: None,
            rows: vec![],
        });
    }
    let timeout = Duration::from_secs(o.timeout.max(1));
    let php = Site::new("php", &o.php, timeout);
    let rs = Site::new("rs", &o.rs, timeout);
    for s in [&php, &rs] {
        if let Err(e) = s.reachable() {
            let msg = format!("{} server {} is not reachable: {e}", s.name, s.base);
            if !o.force {
                return Err(format!("{msg} (use --force to run anyway)"));
            }
            notes.push(msg);
        }
    }
    let mut php_origins = vec![o.php.clone()];
    php_origins.extend(o.php_aliases.iter().cloned());
    let mut rs_origins = vec![o.rs.clone()];
    rs_origins.extend(o.rs_aliases.iter().cloned());
    let mut done: Vec<Done> = Vec::new();
    let mut order = 0usize;
    // Login.
    let mut logged_in = false;
    let mut shared = false;
    if let Some((u, p)) = &o.login {
        let (sa, oka) = php.login(u, p);
        let (sb, okb) = rs.login(u, p);
        let mut rest_nonce_row = None;
        for ((spec, fa), (_, fb)) in sa.into_iter().zip(sb) {
            let auth = if spec.label.as_deref() == Some("login: rest nonce") {
                rest_nonce_row = Some(done.len());
                Auth::Admin
            } else {
                Auth::Anon
            };
            done.push(Done {
                order,
                spec,
                auth,
                php: fa,
                rs: fb,
            });
            order += 1;
        }
        if !oka {
            notes.push(format!(
                "login as {u} failed on the PHP server; logged-in requests skipped"
            ));
        } else if let Some(rs_db) = o.rs_db.as_ref().filter(|_| o.share_session) {
            let php_db = o.php_db.as_ref().or(o.db.as_ref());
            match php_db
                .ok_or_else(|| "no PHP database (--php-db/--db)".to_string())
                .and_then(|pdb| crate::session::share_session(&php, &rs, pdb, rs_db, &o.db_prefix))
            {
                Ok(sh) => {
                    shared = true;
                    notes.push(format!(
                        "session shared: RustFolio uses the PHP login session of {} (user {}, {} cookies); \
                         nonces of logged-in responses are compared exactly{}",
                        sh.user_login,
                        sh.user_id,
                        sh.cookies,
                        if okb {
                            ""
                        } else {
                            " (RustFolio's own login failed: see the login rows)"
                        }
                    ));
                    // The REST nonce row: RustFolio's answer for the shared session.
                    if let Some(i) = rest_nonce_row {
                        done[i].rs = rs.fetch(&done[i].spec, Auth::Admin);
                    } else {
                        let spec = ReqSpec::get("/wp-admin/admin-ajax.php?action=rest-nonce")
                            .admin()
                            .label("login: rest nonce (shared session)");
                        let rs_f = rs.fetch(&spec, Auth::Admin);
                        let php_f = php.fetch(&spec, Auth::Admin);
                        done.push(Done {
                            order,
                            spec,
                            auth: Auth::Admin,
                            php: php_f,
                            rs: rs_f,
                        });
                        order += 1;
                    }
                }
                Err(e) => notes.push(format!("session sharing failed: {e}")),
            }
        }
        if oka && !okb && !shared {
            notes.push(format!(
                "login as {u} failed on the RustFolio server; logged-in requests are still sent \
                 (RustFolio gets whatever session it has; use --rs-db to share the PHP session)"
            ));
        }
        logged_in = oka;
        if !o.quiet {
            eprintln!("rf-difftest: login php={oka} rs={okb} shared-session={shared}");
        }
    }
    // Nonces: anonymous ones (user 0, empty session token) are deterministic and the same on both
    // servers; logged-in ones only with a shared session.
    let mut norm_exact = Normalizer::new(
        &php_origins,
        &rs_origins,
        NormOptions {
            nonces: false,
            ..o.norm.clone()
        },
    );
    let mut norm_masked = Normalizer::new(
        &php_origins,
        &rs_origins,
        NormOptions {
            nonces: true,
            ..o.norm.clone()
        },
    );
    for r in &o.rules {
        norm_exact.add_rule(r)?;
        norm_masked.add_rule(r)?;
    }
    let keep_nonces = !o.norm.nonces;
    let mask_for = |auth: Auth| -> bool {
        if o.mask_nonces {
            return true;
        }
        if keep_nonces {
            return false;
        }
        auth == Auth::Admin && !shared
    };

    // Jobs.
    let mut parallel: Vec<Job> = Vec::new();
    let mut serial: Vec<Job> = Vec::new();
    let mut writes: Vec<Job> = Vec::new();
    for s in specs.iter() {
        for a in s.auths(logged_in) {
            let job = Job {
                order,
                spec: s.clone(),
                auth: a,
            };
            order += 1;
            if s.write {
                writes.push(job);
            } else if s.serial
                || a == Auth::Admin
                || !matches!(s.method.as_str(), "GET" | "HEAD" | "OPTIONS")
            {
                serial.push(job);
            } else {
                parallel.push(job);
            }
        }
    }
    let total_planned = parallel.len() + serial.len() + writes.len();
    if !o.quiet {
        eprintln!(
            "rf-difftest: {} requests ({} parallel, {} serial, {} writes), crawl budget {} (+{} admin)",
            total_planned,
            parallel.len(),
            serial.len(),
            writes.len(),
            o.crawl,
            if logged_in { o.crawl_admin } else { 0 }
        );
    }
    let counter = AtomicUsize::new(0);
    let progress = |n: usize, label: &str| {
        if !o.quiet && n.is_multiple_of(25) {
            eprintln!("rf-difftest: {n} done ({label})");
        }
    };

    // Phase 1: parallel anonymous read-only requests, then crawl waves.
    let mut seen: HashSet<String> = specs.iter().map(|s| s.key()).collect();
    let mut crawl_left = if o.rerun.is_some() { 0 } else { o.crawl };
    let mut wave = parallel;
    loop {
        let results = run_parallel(&php, &rs, wave, o.jobs, &counter, &progress);
        let mut next: Vec<Job> = Vec::new();
        if crawl_left > 0 {
            for d in &results {
                if d.auth != Auth::Anon || d.php.error.is_some() {
                    continue;
                }
                for l in found_links(o, &d.spec.path, &d.php, o.assets) {
                    if crawl_left == 0 {
                        break;
                    }
                    let s = ReqSpec::get(crate::http::origin_to_tokens(&o.php, &l)).label("crawl");
                    if !keep(o, &s) {
                        continue;
                    }
                    if seen.insert(s.key()) {
                        crawl_left -= 1;
                        next.push(Job {
                            order,
                            spec: s,
                            auth: Auth::Anon,
                        });
                        order += 1;
                    }
                }
            }
        }
        done.extend(results);
        if next.is_empty() {
            break;
        }
        if !o.quiet {
            eprintln!(
                "rf-difftest: crawling {} new URLs ({} left in budget)",
                next.len(),
                crawl_left
            );
        }
        wave = next;
    }

    // Phase 2: serial requests in list order, then the logged-in admin crawl.
    let mut admin_left = if o.rerun.is_some() || !logged_in {
        0
    } else {
        o.crawl_admin
    };
    let mut queue: VecDeque<Job> = serial.into();
    while let Some(j) = queue.pop_front() {
        let (a, b) = fetch_pair(&php, &rs, &j.spec, j.auth);
        let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
        progress(n, "serial");
        if admin_left > 0 && j.auth == Auth::Admin && a.error.is_none() {
            for l in found_links(o, &j.spec.path, &a, false) {
                if admin_left == 0 {
                    break;
                }
                if !discover::admin_crawlable(&l) {
                    continue;
                }
                let s = ReqSpec::get(crate::http::origin_to_tokens(&o.php, &l))
                    .admin()
                    .serial()
                    .label("crawl-admin");
                if !keep(o, &s) || !seen.insert(format!("admin {}", s.key())) {
                    continue;
                }
                admin_left -= 1;
                queue.push_back(Job {
                    order,
                    spec: s,
                    auth: Auth::Admin,
                });
                order += 1;
            }
        }
        done.push(Done {
            order: j.order,
            spec: j.spec,
            auth: j.auth,
            php: a,
            rs: b,
        });
    }

    // Phase 3: content-changing requests, in list order.
    for j in writes {
        let (a, b) = fetch_pair(&php, &rs, &j.spec, j.auth);
        let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
        progress(n, "writes");
        done.push(Done {
            order: j.order,
            spec: j.spec,
            auth: j.auth,
            php: a,
            rs: b,
        });
    }

    // Compare + report.
    done.sort_by_key(|d| d.order);
    let mut rows: Vec<Row> = done
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut row = Row::new(
                i + 1,
                &d.spec,
                d.auth,
                compare::compare_ext(
                    if mask_for(d.auth) {
                        &norm_masked
                    } else {
                        &norm_exact
                    },
                    &d.php,
                    &d.rs,
                    if d.spec.category() == spec::Category::Static {
                        compare::STATIC_IGNORED_HEADERS
                    } else {
                        &[]
                    },
                ),
                d.php.elapsed_ms,
                d.rs.elapsed_ms,
            );
            if o.allow_reorder && row.cmp.is_match_allowing_reorder() {
                row.ok = true;
            }
            row
        })
        .collect();
    specs.clear();
    let finished = chrono::Local::now();
    let dir = o.out.join(started.format("%Y%m%d-%H%M%S").to_string());
    let info = RunInfo {
        started: started.to_rfc3339(),
        finished: finished.to_rfc3339(),
        php: o.php.clone(),
        rs: o.rs.clone(),
        logged_in,
        args: o.args.clone(),
        notes,
    };
    let summary = report::write(&dir, &info, &mut rows, o.only_failures, o.save_bodies)
        .map_err(|e| format!("writing report: {e}"))?;
    let t = report::totals(rows.iter());
    if !o.quiet {
        eprintln!(
            "rf-difftest: {} requests, {} identical, {} status ≠, {} headers ≠, {} body ≠, {} errors, avg similarity {:.2}%",
            t.requests,
            t.identical,
            t.status_mismatch,
            t.header_mismatch,
            t.body_mismatch,
            t.errors,
            t.avg_similarity
        );
        for n in &info.notes {
            eprintln!("rf-difftest: note: {n}");
        }
    }
    println!("{}", summary.display());
    Ok(Outcome {
        all_identical: t.identical == t.requests,
        report_dir: Some(dir),
        rows,
    })
}

fn fetch_pair(php: &Site, rs: &Site, spec: &ReqSpec, auth: Auth) -> (Fetched, Fetched) {
    let a = php.fetch(spec, auth);
    let b = rs.fetch(spec, auth);
    (a, b)
}

fn run_parallel(
    php: &Site,
    rs: &Site,
    jobs: Vec<Job>,
    workers: usize,
    counter: &AtomicUsize,
    progress: &(dyn Fn(usize, &str) + Sync),
) -> Vec<Done> {
    let queue = Mutex::new(jobs.into_iter().collect::<VecDeque<Job>>());
    let out = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| {
                loop {
                    let job = queue.lock().unwrap().pop_front();
                    let Some(j) = job else { break };
                    let (a, b) = fetch_pair(php, rs, &j.spec, j.auth);
                    let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                    progress(n, "parallel");
                    out.lock().unwrap().push(Done {
                        order: j.order,
                        spec: j.spec,
                        auth: j.auth,
                        php: a,
                        rs: b,
                    });
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// Same-site links of a PHP response: its redirect target and, for HTML/XML 200 responses, the
/// links in the body.
fn found_links(o: &Options, page_path: &str, f: &Fetched, assets: bool) -> Vec<String> {
    let mut links = Vec::new();
    if let Some(loc) = f.header("location")
        && let Some(p) = same_site(&o.php, loc)
        && discover::crawlable(&p, assets)
    {
        links.push(p);
    }
    let kind = compare::body_kind(f.content_type(), &f.body);
    if f.status == 200 && matches!(kind, compare::BodyKind::Html | compare::BodyKind::Xml) {
        links.extend(discover::extract_links_from(
            &o.php,
            page_path,
            &f.body_text(),
            assets,
        ));
    }
    links
}

/// Site-relative path of `url` if it belongs to `base` (or is already relative).
fn same_site(base: &str, url: &str) -> Option<String> {
    if let Some(r) = url.strip_prefix(base) {
        if r.is_empty() || r.starts_with('/') || r.starts_with('?') {
            return Some(spec::normalize_path(r));
        }
        return None;
    }
    if url.starts_with('/') && !url.starts_with("//") {
        return Some(spec::normalize_path(url));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        let o = parse_args(&s(&[
            "--php",
            "http://a:1/",
            "--rs=http://b:2",
            "--login",
            "admin:admin",
            "--crawl",
            "5",
            "--only-failures",
            "--db",
            "none",
            "--normalize",
            "x=>y",
        ]))
        .unwrap();
        assert_eq!(o.php, "http://a:1");
        assert_eq!(o.rs, "http://b:2");
        assert_eq!(o.login, Some(("admin".into(), "admin".into())));
        assert_eq!(o.crawl, 5);
        assert!(o.only_failures);
        assert!(o.db.is_none());
        assert_eq!(o.rules, vec!["x=>y"]);
        assert!(parse_args(&s(&["--php", "x"])).is_err());
        assert!(parse_args(&s(&["--php", "x", "--rs", "y", "--bogus"])).is_err());
    }

    #[test]
    fn same_site_paths() {
        assert_eq!(
            same_site("http://h:1", "http://h:1/a/?b#c").as_deref(),
            Some("/a/?b")
        );
        assert_eq!(same_site("http://h:1", "http://h:10/a/"), None);
        assert_eq!(same_site("http://h:1", "/x"), Some("/x".into()));
        assert_eq!(same_site("http://h:1", "https://o/x"), None);
    }

    #[test]
    fn list_without_servers() {
        let mut o = parse_args(&s(&[
            "--php",
            "http://127.0.0.1:1",
            "--rs",
            "http://127.0.0.1:2",
            "--db",
            "none",
        ]))
        .unwrap();
        o.list = true;
        let (specs, _) = collect_specs(&o).unwrap();
        assert!(specs.len() > 300);
        o.filter = Some(Regex::new("^GET /wp-json").unwrap());
        let (specs, _) = collect_specs(&o).unwrap();
        assert!(specs.iter().all(|s| s.path.starts_with("/wp-json")));
    }
}
