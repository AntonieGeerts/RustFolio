//! Report output: `summary.md`, `summary.json`, per-URL unified diffs and (optionally) the
//! normalized bodies of both sides.

use crate::compare::{self, Comparison};
use crate::spec::{Auth, Category, ReqSpec};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One compared request.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub index: usize,
    pub auth: Auth,
    pub method: String,
    pub path: String,
    pub label: Option<String>,
    /// Request body and content type (so that `--rerun` can replay the request).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_content_type: Option<String>,
    pub serial: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub write: bool,
    pub category: Category,
    pub ok: bool,
    pub ms_php: u64,
    pub ms_rs: u64,
    #[serde(flatten)]
    pub cmp: Comparison,
    /// Diff file relative to the report directory.
    pub diff_file: Option<String>,
}

impl Row {
    pub fn new(
        index: usize,
        spec: &ReqSpec,
        auth: Auth,
        cmp: Comparison,
        ms_php: u64,
        ms_rs: u64,
    ) -> Row {
        Row {
            index,
            auth,
            method: spec.method.clone(),
            path: spec.path.clone(),
            label: spec.label.clone(),
            request_body: spec.body.clone(),
            request_content_type: spec.content_type.clone(),
            serial: spec.serial,
            write: spec.write,
            category: spec.category(),
            ok: cmp.is_match(),
            ms_php,
            ms_rs,
            cmp,
            diff_file: None,
        }
    }

    pub fn display(&self) -> String {
        let mut s = format!("{} {}", self.method, self.path);
        if let Some(l) = &self.label {
            s.push_str(&format!(" [{l}]"));
        }
        s
    }

    fn slug(&self) -> String {
        let mut s: String = format!("{}-{}-{}", self.auth.as_str(), self.method, self.path)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        while s.contains("--") {
            s = s.replace("--", "-");
        }
        let s = s.trim_matches('-').to_string();
        let s: String = s.chars().take(80).collect();
        format!("{:04}-{s}", self.index)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Totals {
    pub requests: usize,
    pub identical: usize,
    pub status_mismatch: usize,
    pub header_mismatch: usize,
    pub body_mismatch: usize,
    pub errors: usize,
    /// Bodies that differ only in the order of their parts (see `Comparison::reorder_only`).
    pub reordered: usize,
    pub avg_similarity: f64,
}

pub fn totals<'a>(rows: impl Iterator<Item = &'a Row>) -> Totals {
    let mut t = Totals::default();
    let mut sim = 0.0;
    for r in rows {
        t.requests += 1;
        sim += r.cmp.similarity;
        if r.ok {
            t.identical += 1;
        }
        if !r.cmp.status_match {
            t.status_mismatch += 1;
        }
        if !r.cmp.header_diffs.is_empty() {
            t.header_mismatch += 1;
        }
        if !r.cmp.body_identical {
            t.body_mismatch += 1;
        }
        if r.cmp.reorder_only {
            t.reordered += 1;
        }
        if r.cmp.error_php.is_some() || r.cmp.error_rs.is_some() {
            t.errors += 1;
        }
    }
    if t.requests > 0 {
        t.avg_similarity = (sim / t.requests as f64 * 100.0).round() / 100.0;
    }
    t
}

/// Metadata of a run, written at the top of the reports.
#[derive(Debug, Clone, Serialize)]
pub struct RunInfo {
    pub started: String,
    pub finished: String,
    pub php: String,
    pub rs: String,
    pub logged_in: bool,
    pub args: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Serialize)]
struct JsonReport<'a> {
    info: &'a RunInfo,
    totals: Totals,
    by_category: BTreeMap<&'static str, Totals>,
    rows: Vec<&'a Row>,
}

/// Write the report directory. Returns the path of `summary.md`.
pub fn write(
    dir: &Path,
    info: &RunInfo,
    rows: &mut [Row],
    only_failures: bool,
    save_bodies: bool,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir.join("diffs"))?;
    if save_bodies {
        std::fs::create_dir_all(dir.join("bodies"))?;
    }
    for r in rows.iter_mut() {
        if r.ok {
            continue;
        }
        let slug = r.slug();
        let rel = format!("diffs/{slug}.diff");
        std::fs::write(
            dir.join(&rel),
            compare::unified_diff(&r.cmp, &format!("{} {}", r.auth.as_str(), r.display())),
        )?;
        r.diff_file = Some(rel);
        if save_bodies {
            let ext = r.cmp.body_kind.ext();
            std::fs::write(
                dir.join(format!("bodies/{slug}.php.{ext}")),
                &r.cmp.norm_php,
            )?;
            std::fs::write(dir.join(format!("bodies/{slug}.rs.{ext}")), &r.cmp.norm_rs)?;
        }
    }
    let all = totals(rows.iter());
    let mut by_cat: BTreeMap<&'static str, Vec<&Row>> = BTreeMap::new();
    for r in rows.iter() {
        by_cat.entry(r.category.as_str()).or_default().push(r);
    }
    let by_category: BTreeMap<&'static str, Totals> = by_cat
        .iter()
        .map(|(k, v)| (*k, totals(v.iter().copied())))
        .collect();

    // JSON.
    let listed: Vec<&Row> = rows.iter().filter(|r| !only_failures || !r.ok).collect();
    let json = JsonReport {
        info,
        totals: all.clone(),
        by_category: by_category.clone(),
        rows: listed.clone(),
    };
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&json).unwrap_or_default(),
    )?;

    // Markdown.
    let mut md = String::new();
    let _ = writeln!(md, "# rf-difftest report\n");
    let _ = writeln!(
        md,
        "* PHP: `{}`  \n* RustFolio: `{}`  \n* Logged in: {}  \n* Started: {} — finished: {}",
        info.php, info.rs, info.logged_in, info.started, info.finished
    );
    let _ = writeln!(md, "* Command: `rf-difftest {}`", info.args.join(" "));
    for n in &info.notes {
        let _ = writeln!(md, "* Note: {n}");
    }
    let _ = writeln!(md, "\n## Totals\n");
    let _ = writeln!(
        md,
        "| category | requests | identical | status ≠ | headers ≠ | body ≠ | errors | avg similarity |"
    );
    let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|---:|---:|");
    let line = |md: &mut String, name: &str, t: &Totals| {
        let _ = writeln!(
            md,
            "| {name} | {} | {} | {} | {} | {} | {} | {:.2}% |",
            t.requests,
            t.identical,
            t.status_mismatch,
            t.header_mismatch,
            t.body_mismatch,
            t.errors,
            t.avg_similarity
        );
    };
    for (k, t) in &by_category {
        line(&mut md, k, t);
    }
    line(&mut md, "**all**", &all);
    if all.reordered > 0 {
        let _ = writeln!(
            md,
            "\n{} of the body differences are ordering-only (same elements/lines, different order; \
             usually rows tying on `orderby`).{}",
            all.reordered,
            if rows.iter().any(|r| r.ok && r.cmp.reorder_only) {
                " They count as identical (`--allow-reorder`)."
            } else {
                ""
            }
        );
    }

    // Most frequent header differences: quick pointer to normalization gaps / missing headers.
    let mut hcount: BTreeMap<&str, usize> = BTreeMap::new();
    for r in rows.iter() {
        for h in &r.cmp.header_diffs {
            *hcount.entry(h.name.as_str()).or_default() += 1;
        }
    }
    if !hcount.is_empty() {
        let mut hv: Vec<_> = hcount.into_iter().collect();
        hv.sort_by_key(|x| std::cmp::Reverse(x.1));
        let _ = writeln!(md, "\n## Header differences by name\n");
        for (h, n) in hv {
            let _ = writeln!(md, "* `{h}`: {n}");
        }
    }

    // Most common first differences (line numbers stripped): one fix often clears many rows.
    let mut groups: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for r in rows.iter().filter(|r| !r.ok) {
        if let Some(f) = &r.cmp.first_diff {
            let key = compare::truncate(&LINE_NO.replace_all(f, "L#"), 200);
            let e = groups.entry(key).or_insert((0, r.index));
            e.0 += 1;
        }
    }
    if !groups.is_empty() {
        let mut gv: Vec<_> = groups.into_iter().collect();
        gv.sort_by_key(|x| (std::cmp::Reverse(x.1.0), x.1.1));
        let _ = writeln!(md, "\n## Most common first differences\n");
        let _ = writeln!(md, "| count | example # | first diff |\n|---:|---:|---|");
        for (k, (n, ex)) in gv.into_iter().take(30) {
            let _ = writeln!(md, "| {n} | {ex} | {} |", md_cell(&k));
        }
    }

    let _ = writeln!(
        md,
        "\n## Requests{}\n",
        if only_failures {
            " (failures only)"
        } else {
            ""
        }
    );
    let _ = writeln!(
        md,
        "| # | auth | request | status php/rs | headers | body | first diff |"
    );
    let _ = writeln!(md, "|---:|---|---|---|---|---|---|");
    for r in &listed {
        let status = format!(
            "{}{} {}/{}",
            if r.cmp.status_match { "✓" } else { "✗" },
            "",
            r.cmp.status_php,
            r.cmp.status_rs
        );
        let headers = if r.cmp.header_diffs.is_empty() {
            "✓".to_string()
        } else {
            r.cmp
                .header_diffs
                .iter()
                .map(|h| h.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let body = if r.cmp.body_identical {
            "✓".to_string()
        } else if r.cmp.reorder_only {
            "order only".to_string()
        } else {
            format!("{:.1}%", r.cmp.similarity)
        };
        let first = r
            .cmp
            .first_diff
            .as_deref()
            .map(|s| md_cell(&compare::truncate(s, 220)))
            .unwrap_or_default();
        let req = match &r.diff_file {
            Some(f) => format!("[{}]({f})", md_cell(&compare::truncate(&r.display(), 120))),
            None => format!(
                "`{}`",
                md_cell(&compare::truncate(&r.display(), 120)).replace('`', "'")
            ),
        };
        let _ = writeln!(
            md,
            "| {} | {} | {req} | {status} | {} | {body} | {first} |",
            r.index,
            r.auth.as_str(),
            md_cell(&headers)
        );
    }
    let p = dir.join("summary.md");
    std::fs::write(&p, md)?;
    Ok(p)
}

/// Requests of the differing rows of a previous report (`summary.json`), for `--rerun`.
pub fn failed_specs(report_dir: &Path) -> Result<Vec<ReqSpec>, String> {
    let p = report_dir.join("summary.json");
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut out = Vec::new();
    for r in v["rows"].as_array().cloned().unwrap_or_default() {
        if r["ok"].as_bool() == Some(true) {
            continue;
        }
        let label = r["label"].as_str().map(str::to_string);
        if label.as_deref().is_some_and(|l| l.starts_with("login: ")) {
            continue;
        }
        let mut s = ReqSpec::get(r["path"].as_str().unwrap_or("/"));
        s.method = r["method"].as_str().unwrap_or("GET").to_string();
        s.body = r["request_body"].as_str().map(str::to_string);
        s.content_type = r["request_content_type"].as_str().map(str::to_string);
        s.serial = r["serial"].as_bool().unwrap_or(false);
        s.write = r["write"].as_bool().unwrap_or(false);
        s.label = label;
        s.auth = if r["auth"].as_str() == Some("Admin") {
            crate::spec::AuthMode::Admin
        } else {
            crate::spec::AuthMode::Anon
        };
        out.push(s);
    }
    Ok(out)
}

static LINE_NO: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"L\d+").unwrap());

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', "")
}
