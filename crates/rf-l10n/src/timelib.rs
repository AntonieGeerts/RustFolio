//! A port of PHP's date string parser (timelib's `parse_date.re` scanner and the
//! `timelib_fill_holes()` / `timelib_update_ts()` resolution from `tm2unixtime.c`, as
//! bundled with PHP 8.3), used by [`crate::DateTime::create`] (`date_create()`) and
//! [`strtotime`].
//!
//! The re2c rule definitions are kept verbatim (see `DEFINITIONS` / `RULES`) and
//! matched with re2c semantics: at every position the longest match of any rule wins,
//! ties go to the rule listed first. The rule actions are line-by-line ports of the C
//! actions, so every input format PHP accepts (`first monday of next month`,
//! `2023-W46-2`, `@1700000000.5`, `back of 7pm`, `+1 week 2 days ago`, RFC 2822,
//! ISO 8601, SOAP, EXIF, CLF ...) resolves to the same instant and zone.

use crate::datetime::{DateTime, TimeZone, civil_from_days, days_from_civil};
use once_cell::sync::Lazy;
use std::collections::HashMap;

/// `TIMELIB_UNSET`.
const UNSET: i64 = -9_999_999;

// ---------------------------------------------------------------------------------------
// A tiny re2c-definition interpreter (longest-match over sets of end positions)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Pat {
    /// Literal bytes; `true` = ASCII case-insensitive (re2c `'...'`).
    Lit(Vec<u8>, bool),
    Class(Box<[bool; 256]>),
    Seq(Vec<Pat>),
    Alt(Vec<Pat>),
    Rep(Box<Pat>, u32, Option<u32>),
}

fn merge(into: &mut Vec<usize>, from: &[usize]) {
    into.extend_from_slice(from);
    into.sort_unstable();
    into.dedup();
}

impl Pat {
    /// All end positions reachable from any of `starts`.
    fn ends(&self, s: &[u8], starts: &[usize]) -> Vec<usize> {
        match self {
            Pat::Lit(lit, ci) => starts
                .iter()
                .filter(|&&st| {
                    s.len() >= st + lit.len()
                        && if *ci { s[st..st + lit.len()].eq_ignore_ascii_case(lit) } else { &s[st..st + lit.len()] == lit.as_slice() }
                })
                .map(|&st| st + lit.len())
                .collect(),
            Pat::Class(c) => starts.iter().filter(|&&st| st < s.len() && c[s[st] as usize]).map(|&st| st + 1).collect(),
            Pat::Seq(v) => {
                let mut cur = starts.to_vec();
                for p in v {
                    if cur.is_empty() {
                        break;
                    }
                    cur = p.ends(s, &cur);
                }
                cur
            }
            Pat::Alt(v) => {
                let mut out = Vec::new();
                for p in v {
                    let e = p.ends(s, starts);
                    merge(&mut out, &e);
                }
                out
            }
            Pat::Rep(inner, min, max) => {
                let mut result = if *min == 0 { starts.to_vec() } else { Vec::new() };
                match max {
                    Some(max) => {
                        let mut cur = starts.to_vec();
                        for k in 1..=*max {
                            cur = inner.ends(s, &cur);
                            if cur.is_empty() {
                                break;
                            }
                            if k >= *min {
                                merge(&mut result, &cur);
                            }
                        }
                    }
                    None => {
                        // Unbounded repetitions in the grammar are `*` and `+` only.
                        let mut seen: Vec<usize> = Vec::new();
                        let mut cur = starts.to_vec();
                        loop {
                            let next = inner.ends(s, &cur);
                            let new: Vec<usize> = next.into_iter().filter(|p| seen.binary_search(p).is_err()).collect();
                            if new.is_empty() {
                                break;
                            }
                            merge(&mut seen, &new);
                            cur = new;
                        }
                        merge(&mut result, &seen);
                    }
                }
                result
            }
        }
    }

    /// Longest match length at `pos`.
    fn longest(&self, s: &[u8], pos: usize) -> Option<usize> {
        self.ends(s, &[pos]).last().map(|e| e - pos)
    }
}

struct PatParser<'a> {
    s: &'a [u8],
    i: usize,
    defs: &'a HashMap<String, Pat>,
}

impl PatParser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n') {
            self.i += 1;
        }
    }

    fn escape(&mut self) -> u8 {
        // At a backslash.
        self.i += 1;
        let c = self.s[self.i];
        self.i += 1;
        match c {
            b't' => b'\t',
            b'n' => b'\n',
            b'0'..=b'7' => {
                let mut v = (c - b'0') as u32;
                for _ in 0..2 {
                    v = v * 8 + (self.s[self.i] - b'0') as u32;
                    self.i += 1;
                }
                v as u8
            }
            other => other,
        }
    }

    fn alt(&mut self) -> Pat {
        let mut alts = vec![self.seq()];
        loop {
            self.ws();
            if self.i < self.s.len() && self.s[self.i] == b'|' {
                self.i += 1;
                alts.push(self.seq());
            } else {
                break;
            }
        }
        if alts.len() == 1 { alts.pop().unwrap() } else { Pat::Alt(alts) }
    }

    fn seq(&mut self) -> Pat {
        let mut items = Vec::new();
        loop {
            self.ws();
            if self.i >= self.s.len() || matches!(self.s[self.i], b')' | b'|') {
                break;
            }
            items.push(self.item());
        }
        if items.len() == 1 { items.pop().unwrap() } else { Pat::Seq(items) }
    }

    fn item(&mut self) -> Pat {
        let mut atom = self.atom();
        while let Some(&c) = self.s.get(self.i) {
            atom = match c {
                b'?' => Pat::Rep(Box::new(atom), 0, Some(1)),
                b'*' => Pat::Rep(Box::new(atom), 0, None),
                b'+' => Pat::Rep(Box::new(atom), 1, None),
                b'{' => {
                    let end = self.i + self.s[self.i..].iter().position(|&b| b == b'}').unwrap();
                    let body = std::str::from_utf8(&self.s[self.i + 1..end]).unwrap();
                    let (lo, hi) = match body.split_once(',') {
                        Some((a, b)) => (a.parse().unwrap(), Some(b.parse().unwrap())),
                        None => {
                            let n = body.parse().unwrap();
                            (n, Some(n))
                        }
                    };
                    self.i = end;
                    Pat::Rep(Box::new(atom), lo, hi)
                }
                _ => break,
            };
            self.i += 1;
        }
        atom
    }

    fn atom(&mut self) -> Pat {
        let c = self.s[self.i];
        match c {
            b'(' => {
                self.i += 1;
                let p = self.alt();
                self.ws();
                self.i += 1; // ')'
                p
            }
            b'\'' | b'"' => {
                self.i += 1;
                let mut lit = Vec::new();
                while self.s[self.i] != c {
                    if self.s[self.i] == b'\\' {
                        lit.push(self.escape());
                    } else {
                        lit.push(self.s[self.i]);
                        self.i += 1;
                    }
                }
                self.i += 1;
                Pat::Lit(lit, c == b'\'')
            }
            b'[' => {
                self.i += 1;
                let mut set = Box::new([false; 256]);
                let mut first = true;
                while self.s[self.i] != b']' {
                    let lo = if self.s[self.i] == b'\\' {
                        self.escape()
                    } else {
                        self.i += 1;
                        self.s[self.i - 1]
                    };
                    if self.s[self.i] == b'-' && self.s[self.i + 1] != b']' && !(first && lo == b'-') {
                        self.i += 1;
                        let hi = if self.s[self.i] == b'\\' {
                            self.escape()
                        } else {
                            self.i += 1;
                            self.s[self.i - 1]
                        };
                        for b in lo..=hi {
                            set[b as usize] = true;
                        }
                    } else {
                        set[lo as usize] = true;
                    }
                    first = false;
                }
                self.i += 1;
                Pat::Class(set)
            }
            _ => {
                let start = self.i;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[start..self.i]).unwrap();
                self.defs.get(name).unwrap_or_else(|| panic!("timelib: unknown definition {name}")).clone()
            }
        }
    }
}

/// The named definitions of `parse_date.re` (PHP 8.3), verbatim.
const DEFINITIONS: &str = r#"
any = [\000-\377];
nbsp = [\302][\240];
nnbsp = [\342][\200][\257];
space = [ \t]+ | nbsp+ | nnbsp+;
frac = "."[0-9]+;
ago = 'ago';
hour24 = [01]?[0-9] | "2"[0-4];
hour24lz = [01][0-9] | "2"[0-4];
hour12 = "0"?[1-9] | "1"[0-2];
minute = [0-5]?[0-9];
minutelz = [0-5][0-9];
second = minute | "60";
secondlz = minutelz | "60";
meridian = ([AaPp] "."? [Mm] "."?) [\000\t ];
tz = "("? [A-Za-z]{1,6} ")"? | [A-Z][a-z]+([_/-][A-Za-z]+)+;
tzcorrection = "GMT"? [+-] ((hour24 (":"? minute)?) | (hour24lz minutelz secondlz) | (hour24lz ":" minutelz ":" secondlz));
daysuf = "st" | "nd" | "rd" | "th";
month = "0"? [0-9] | "1"[0-2];
day   = (([0-2]?[0-9]) | ("3"[01])) daysuf?;
year  = [0-9]{1,4};
year2 = [0-9]{2};
year4 = [0-9]{4};
year4withsign = [+-]? [0-9]{4};
yearx = [+-] [0-9]{5,19};
dayofyear = "00"[1-9] | "0"[1-9][0-9] | [1-2][0-9][0-9] | "3"[0-5][0-9] | "36"[0-6];
weekofyear = "0"[1-9] | [1-4][0-9] | "5"[0-3];
monthlz = "0" [0-9] | "1" [0-2];
daylz   = "0" [0-9] | [1-2][0-9] | "3" [01];
dayfulls = 'sundays' | 'mondays' | 'tuesdays' | 'wednesdays' | 'thursdays' | 'fridays' | 'saturdays';
dayfull = 'sunday' | 'monday' | 'tuesday' | 'wednesday' | 'thursday' | 'friday' | 'saturday';
dayabbr = 'sun' | 'mon' | 'tue' | 'wed' | 'thu' | 'fri' | 'sat' | 'sun';
dayspecial = 'weekday' | 'weekdays';
daytext = dayfulls | dayfull | dayabbr | dayspecial;
monthfull = 'january' | 'february' | 'march' | 'april' | 'may' | 'june' | 'july' | 'august' | 'september' | 'october' | 'november' | 'december';
monthabbr = 'jan' | 'feb' | 'mar' | 'apr' | 'may' | 'jun' | 'jul' | 'aug' | 'sep' | 'sept' | 'oct' | 'nov' | 'dec';
monthroman = "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX" | "X" | "XI" | "XII";
monthtext = monthfull | monthabbr | monthroman;
timetiny12 = hour12 space? meridian;
timeshort12 = hour12[:.]minutelz space? meridian;
timelong12 = hour12[:.]minute[:.]secondlz space? meridian;
timetiny24 = 't' hour24;
timeshort24 = 't'? hour24[:.]minute;
timelong24 =  't'? hour24[:.]minute[:.]second;
iso8601long =  't'? hour24 [:.] minute [:.] second frac;
iso8601normtz =  't'? hour24 [:.] minute [:.] secondlz space? (tzcorrection | tz);
gnunocolon       = 't'? hour24lz minutelz;
iso8601nocolon   = 't'? hour24lz minutelz secondlz;
americanshort    = month "/" day;
american         = month "/" day "/" year;
iso8601dateslash = year4 "/" monthlz "/" daylz "/"?;
dateslash        = year4 "/" month "/" day;
iso8601date4     = year4withsign "-" monthlz "-" daylz;
iso8601date2     = year2 "-" monthlz "-" daylz;
iso8601datex     = yearx "-" monthlz "-" daylz;
gnudateshorter   = year4 "-" month;
gnudateshort     = year "-" month "-" day;
pointeddate4     = day [.\t-] month [.-] year4;
pointeddate2     = day [.\t] month "." year2;
datefull         = day ([ \t.-])* monthtext ([ \t.-])* year;
datenoday        = monthtext ([ .\t-])* year4;
datenodayrev     = year4 ([ .\t-])* monthtext;
datetextual      = monthtext ([ .\t-])* day [,.stndrh\t ]+ year;
datenoyear       = monthtext ([ .\t-])* day ([,.stndrh\t ]+|[\000]);
datenoyearrev    = day ([ .\t-])* monthtext;
datenocolon      = year4 monthlz daylz;
soap             = year4 "-" monthlz "-" daylz "T" hour24lz ":" minutelz ":" secondlz frac tzcorrection?;
xmlrpc           = year4 monthlz daylz "T" hour24 ":" minutelz ":" secondlz;
xmlrpcnocolon    = year4 monthlz daylz 't' hour24 minutelz secondlz;
wddx             = year4 "-" month "-" day "T" hour24 ":" minute ":" second;
pgydotd          = year4 [.-]? dayofyear;
pgtextshort      = monthabbr "-" daylz "-" year;
pgtextreverse    = year "-" monthabbr "-" daylz;
mssqltime        = hour12 ":" minutelz ":" secondlz [:.] [0-9]+ meridian;
isoweekday       = year4 "-"? "W" weekofyear "-"? [0-7];
isoweek          = year4 "-"? "W" weekofyear;
exif             = year4 ":" monthlz ":" daylz " " hour24lz ":" minutelz ":" secondlz;
firstdayof       = 'first day of';
lastdayof        = 'last day of';
backof           = 'back of ' hour24 (space? meridian)?;
frontof          = 'front of ' hour24 (space? meridian)?;
clf              = day "/" monthabbr "/" year4 ":" hour24lz ":" minutelz ":" secondlz space tzcorrection;
timestamp        = "@" "-"? [0-9]+;
timestampms      = "@" "-"? [0-9]+ "." [0-9]{0,6};
dateshortwithtimeshort12  = datenoyear timeshort12;
dateshortwithtimelong12   = datenoyear timelong12;
dateshortwithtimeshort  = datenoyear timeshort24;
dateshortwithtimelong   = datenoyear timelong24;
dateshortwithtimelongtz = datenoyear iso8601normtz;
reltextnumber = 'first'|'second'|'third'|'fourth'|'fifth'|'sixth'|'seventh'|'eight'|'eighth'|'ninth'|'tenth'|'eleventh'|'twelfth';
reltexttext = 'next'|'last'|'previous'|'this';
reltextunit = 'ms' | 'µs' | (('msec'|'millisecond'|'µsec'|'microsecond'|'usec'|'sec'|'second'|'min'|'minute'|'hour'|'day'|'fortnight'|'forthnight'|'month'|'year') 's'?) | 'weeks' | daytext;
relnumber = ([+-]*[ \t]*[0-9]{1,13});
relative = relnumber space? (reltextunit | 'week' );
relativetext = (reltextnumber|reltexttext) space reltextunit;
relativetextweek = reltexttext space 'week';
weekdayof        = (reltextnumber|reltexttext) space (dayfulls|dayfull|dayabbr) space 'of';
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Yesterday,
    Now,
    Noon,
    Today,
    Tomorrow,
    Timestamp,
    TimestampMs,
    FirstLastDayOf,
    BackFrontOf,
    WeekdayOf,
    Time12,
    MssqlTime,
    Time24,
    GnuNoColon,
    IsoNoColon,
    American,
    IsoDate4,
    IsoDate2,
    IsoDateX,
    GnuDateShorter,
    GnuDateShort,
    DateFull,
    Pointed4,
    Pointed2,
    DateNoDay,
    DateNoDayRev,
    DateTextual,
    DateNoYearRev,
    DateNoColon,
    XmlRpc,
    PgYdotd,
    IsoWeekDay,
    IsoWeek,
    PgTextShort,
    PgTextReverse,
    Clf,
    Year4,
    Ago,
    DayText,
    RelTextWeek,
    RelText,
    MonthText,
    Tz,
    DateShortTime12,
    DateShortTime,
    Relative,
    Skip,
    Error,
}

/// The scanner rules of `parse_date.re`, in source order (which breaks ties).
const RULES: &[(&str, Action)] = &[
    ("'yesterday'", Action::Yesterday),
    ("'now'", Action::Now),
    ("'noon'", Action::Noon),
    ("'midnight' | 'today'", Action::Today),
    ("'tomorrow'", Action::Tomorrow),
    ("timestamp", Action::Timestamp),
    ("timestampms", Action::TimestampMs),
    ("firstdayof | lastdayof", Action::FirstLastDayOf),
    ("backof | frontof", Action::BackFrontOf),
    ("weekdayof", Action::WeekdayOf),
    ("timetiny12 | timeshort12 | timelong12", Action::Time12),
    ("mssqltime", Action::MssqlTime),
    ("timetiny24 | timeshort24 | timelong24 | iso8601long", Action::Time24),
    ("gnunocolon", Action::GnuNoColon),
    ("iso8601nocolon", Action::IsoNoColon),
    ("americanshort | american", Action::American),
    ("iso8601date4 | iso8601dateslash | dateslash", Action::IsoDate4),
    ("iso8601date2", Action::IsoDate2),
    ("iso8601datex", Action::IsoDateX),
    ("gnudateshorter", Action::GnuDateShorter),
    ("gnudateshort", Action::GnuDateShort),
    ("datefull", Action::DateFull),
    ("pointeddate4", Action::Pointed4),
    ("pointeddate2", Action::Pointed2),
    ("datenoday", Action::DateNoDay),
    ("datenodayrev", Action::DateNoDayRev),
    ("datetextual | datenoyear", Action::DateTextual),
    ("datenoyearrev", Action::DateNoYearRev),
    ("datenocolon", Action::DateNoColon),
    ("xmlrpc | xmlrpcnocolon | soap | wddx | exif", Action::XmlRpc),
    ("pgydotd", Action::PgYdotd),
    ("isoweekday", Action::IsoWeekDay),
    ("isoweek", Action::IsoWeek),
    ("pgtextshort", Action::PgTextShort),
    ("pgtextreverse", Action::PgTextReverse),
    ("clf", Action::Clf),
    ("year4", Action::Year4),
    ("ago", Action::Ago),
    ("daytext", Action::DayText),
    ("relativetextweek", Action::RelTextWeek),
    ("relativetext", Action::RelText),
    ("monthfull | monthabbr", Action::MonthText),
    ("tzcorrection | tz", Action::Tz),
    ("dateshortwithtimeshort12 | dateshortwithtimelong12", Action::DateShortTime12),
    ("dateshortwithtimeshort | dateshortwithtimelong | dateshortwithtimelongtz", Action::DateShortTime),
    ("relative", Action::Relative),
    ("[.,]", Action::Skip),
    ("space", Action::Skip),
    ("\"\\000\" | \"\\n\"", Action::Skip),
    ("any", Action::Error),
];

struct Rule {
    pat: Pat,
    action: Action,
    /// Bytes a match can start with (a quick pre-filter).
    first: Box<[bool; 256]>,
}

fn first_bytes(p: &Pat, out: &mut [bool; 256]) -> bool {
    // Returns whether `p` can match the empty string.
    match p {
        Pat::Lit(l, ci) => {
            match l.first() {
                Some(&b) => {
                    out[b as usize] = true;
                    if *ci {
                        out[b.to_ascii_lowercase() as usize] = true;
                        out[b.to_ascii_uppercase() as usize] = true;
                    }
                    false
                }
                None => true,
            }
        }
        Pat::Class(c) => {
            for (i, v) in c.iter().enumerate() {
                if *v {
                    out[i] = true;
                }
            }
            false
        }
        Pat::Seq(v) => {
            for x in v {
                if !first_bytes(x, out) {
                    return false;
                }
            }
            true
        }
        Pat::Alt(v) => {
            let mut nullable = false;
            for x in v {
                nullable |= first_bytes(x, out);
            }
            nullable
        }
        Pat::Rep(inner, min, _) => {
            let n = first_bytes(inner, out);
            n || *min == 0
        }
    }
}

static COMPILED: Lazy<Vec<Rule>> = Lazy::new(|| {
    let mut defs: HashMap<String, Pat> = HashMap::new();
    for line in DEFINITIONS.lines() {
        let line = line.trim();
        let Some((name, body)) = line.split_once(" = ").or_else(|| line.split_once('=')) else { continue };
        let body = body.trim().trim_end_matches(';');
        let pat = {
            let mut p = PatParser { s: body.as_bytes(), i: 0, defs: &defs };
            p.alt()
        };
        defs.insert(name.trim().to_string(), pat);
    }
    RULES
        .iter()
        .map(|(src, action)| {
            let mut p = PatParser { s: src.as_bytes(), i: 0, defs: &defs };
            let pat = p.alt();
            let mut first = Box::new([false; 256]);
            if first_bytes(&pat, &mut first) {
                first = Box::new([true; 256]);
            }
            Rule { pat, action: *action, first }
        })
        .collect()
});

// ---------------------------------------------------------------------------------------
// Parsed time (timelib_time)
// ---------------------------------------------------------------------------------------

/// `timelib_time` zone information as produced by the parser.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ZoneKind {
    None,
    Offset,
    Abbr(String),
    Id(TimeZone),
}

#[derive(Debug, Clone)]
struct Rel {
    y: i64,
    m: i64,
    d: i64,
    h: i64,
    i: i64,
    s: i64,
    us: i64,
    weekday: i64,
    weekday_behavior: i64,
    first_last_day_of: i64,
    have_weekday_relative: bool,
    have_special_relative: bool,
    special_type: i64,
    special_amount: i64,
}

#[derive(Debug, Clone)]
struct Tl {
    y: i64,
    m: i64,
    d: i64,
    h: i64,
    i: i64,
    s: i64,
    us: i64,
    z: i64,
    dst: i64,
    zone: ZoneKind,
    have_time: i64,
    have_date: bool,
    have_zone: i64,
    have_relative: bool,
    rel: Rel,
    errors: usize,
}

const SPECIAL_WEEKDAY: i64 = 1;
const SPECIAL_DAY_OF_WEEK_IN_MONTH: i64 = 2;
const SPECIAL_LAST_DAY_OF_WEEK_IN_MONTH: i64 = 3;
const FIRST_DAY_OF_MONTH: i64 = 1;
const LAST_DAY_OF_MONTH: i64 = 2;

impl Tl {
    fn new() -> Tl {
        Tl {
            y: UNSET,
            m: UNSET,
            d: UNSET,
            h: UNSET,
            i: UNSET,
            s: UNSET,
            us: UNSET,
            z: UNSET,
            dst: UNSET,
            zone: ZoneKind::None,
            have_time: 0,
            have_date: false,
            have_zone: 0,
            have_relative: false,
            rel: Rel {
                y: 0,
                m: 0,
                d: 0,
                h: 0,
                i: 0,
                s: 0,
                us: 0,
                weekday: 0,
                weekday_behavior: 0,
                first_last_day_of: 0,
                have_weekday_relative: false,
                have_special_relative: false,
                special_type: 0,
                special_amount: 0,
            },
            errors: 0,
        }
    }

    fn unhave_time(&mut self) {
        self.have_time = 0;
        self.h = 0;
        self.i = 0;
        self.s = 0;
        self.us = 0;
    }

    /// `TIMELIB_HAVE_TIME()`; false = "Double time specification".
    fn have_time(&mut self) -> bool {
        if self.have_time != 0 {
            self.errors += 1;
            return false;
        }
        self.have_time = 1;
        self.h = 0;
        self.i = 0;
        self.s = 0;
        self.us = 0;
        true
    }

    /// `TIMELIB_HAVE_DATE()`; false = "Double date specification".
    fn have_date(&mut self) -> bool {
        if self.have_date {
            self.errors += 1;
            return false;
        }
        self.have_date = true;
        true
    }

    fn unhave_date(&mut self) {
        self.have_date = false;
        self.d = 0;
        self.m = 0;
        self.y = 0;
    }

    fn have_weekday_relative(&mut self) {
        self.have_relative = true;
        self.rel.have_weekday_relative = true;
    }

    fn have_special_relative(&mut self) {
        self.have_relative = true;
        self.rel.have_special_relative = true;
    }

    /// `TIMELIB_HAVE_TZ()`; false = the token is skipped (second zone) or an error.
    fn have_tz(&mut self) -> bool {
        if self.have_zone != 0 {
            if self.have_zone > 1 {
                self.errors += 1;
            }
            self.have_zone += 1;
            return false;
        }
        self.have_zone += 1;
        true
    }
}

// ---------------------------------------------------------------------------------------
// Token helpers (ports of the static helpers of parse_date.re)
// ---------------------------------------------------------------------------------------

/// A token: bytes with C-string semantics (reads past the end yield NUL).
struct Tok {
    b: Vec<u8>,
    p: usize,
}

impl Tok {
    fn c(&self) -> u8 {
        self.b.get(self.p).copied().unwrap_or(0)
    }
    fn at(&self, k: usize) -> u8 {
        self.b.get(self.p + k).copied().unwrap_or(0)
    }
    fn done(&self) -> bool {
        self.c() == 0
    }
}

fn strtoll(digits: &[u8]) -> Option<i64> {
    // `digits`: optional sign followed by ASCII digits (C strtoll on that prefix).
    let (neg, rest) = match digits.first() {
        Some(b'-') => (true, &digits[1..]),
        Some(b'+') => (false, &digits[1..]),
        _ => (false, digits),
    };
    let mut v: i64 = 0;
    for &c in rest.iter().take_while(|c| c.is_ascii_digit()) {
        v = v.checked_mul(10)?.checked_add((c - b'0') as i64)?;
    }
    Some(if neg { -v } else { v })
}

/// `timelib_get_nr_ex()`: (number, scanned length).
fn get_nr_ex(t: &mut Tok, max_length: usize) -> (i64, usize) {
    while !t.c().is_ascii_digit() {
        if t.c() == 0 {
            return (UNSET, 0);
        }
        t.p += 1;
    }
    let begin = t.p;
    while t.c().is_ascii_digit() && t.p - begin < max_length {
        t.p += 1;
    }
    (strtoll(&t.b[begin..t.p]).unwrap_or(i64::MAX), t.p - begin)
}

fn get_nr(t: &mut Tok, max_length: usize) -> i64 {
    get_nr_ex(t, max_length).0
}

/// `timelib_skip_day_suffix()`.
fn skip_day_suffix(t: &mut Tok) {
    if matches!(t.c(), b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
        return;
    }
    let two = [t.c().to_ascii_lowercase(), t.at(1).to_ascii_lowercase()];
    if matches!(&two, b"nd" | b"rd" | b"st" | b"th") {
        t.p += 2;
    }
}

/// `timelib_get_frac_nr()`.
fn get_frac_nr(t: &mut Tok) -> i64 {
    while t.c() != b'.' && t.c() != b':' && !t.c().is_ascii_digit() {
        if t.c() == 0 {
            return UNSET;
        }
        t.p += 1;
    }
    let begin = t.p;
    while t.c() == b'.' || t.c() == b':' || t.c().is_ascii_digit() {
        t.p += 1;
    }
    let end = t.p;
    let s = &t.b[begin + 1..end];
    // strtod(): the leading digits (and one '.') form the number.
    let mut num = String::new();
    let mut seen_dot = false;
    for &c in s {
        if c.is_ascii_digit() {
            num.push(c as char);
        } else if c == b'.' && !seen_dot {
            seen_dot = true;
            num.push('.');
        } else {
            break;
        }
    }
    let v: f64 = num.parse().unwrap_or(0.0);
    (v * 10f64.powi(7 - (end - begin) as i32)) as i64
}

/// `timelib_get_signed_nr()`.
fn get_signed_nr(tl: &mut Tl, t: &mut Tok, max_length: usize) -> i64 {
    while !t.c().is_ascii_digit() && t.c() != b'+' && t.c() != b'-' {
        if t.c() == 0 {
            tl.errors += 1;
            return 0;
        }
        t.p += 1;
    }
    let mut neg = false;
    while t.c() == b'+' || t.c() == b'-' {
        if t.c() == b'-' {
            neg = !neg;
        }
        t.p += 1;
    }
    while !t.c().is_ascii_digit() {
        if t.c() == 0 {
            tl.errors += 1;
            return 0;
        }
        t.p += 1;
    }
    let begin = t.p;
    while t.c().is_ascii_digit() && t.p - begin < max_length {
        t.p += 1;
    }
    match strtoll(&t.b[begin..t.p]) {
        Some(v) => {
            if neg {
                -v
            } else {
                v
            }
        }
        None => {
            tl.errors += 1;
            0
        }
    }
}

/// `timelib_meridian()`: the hour correction for `am`/`pm`.
fn meridian(t: &mut Tok, h: i64) -> i64 {
    let mut retval = 0;
    while !matches!(t.c(), b'A' | b'a' | b'P' | b'p') {
        if t.c() == 0 {
            return 0;
        }
        t.p += 1;
    }
    if matches!(t.c(), b'a' | b'A') {
        if h == 12 {
            retval = -12;
        }
    } else if h != 12 {
        retval = 12;
    }
    t.p += 1;
    if t.c() == b'.' {
        t.p += 1;
    }
    if matches!(t.c(), b'M' | b'm') {
        t.p += 1;
    }
    if t.c() == b'.' {
        t.p += 1;
    }
    retval
}

fn word(t: &mut Tok, keep: impl Fn(u8) -> bool) -> String {
    let begin = t.p;
    while t.c() != 0 && keep(t.c()) {
        t.p += 1;
    }
    String::from_utf8_lossy(&t.b[begin..t.p]).to_ascii_lowercase()
}

const RELTEXT: &[(&str, i64, i64)] = &[
    ("first", 0, 1),
    ("next", 0, 1),
    ("second", 0, 2),
    ("third", 0, 3),
    ("fourth", 0, 4),
    ("fifth", 0, 5),
    ("sixth", 0, 6),
    ("seventh", 0, 7),
    ("eight", 0, 8),
    ("eighth", 0, 8),
    ("ninth", 0, 9),
    ("tenth", 0, 10),
    ("eleventh", 0, 11),
    ("twelfth", 0, 12),
    ("last", 0, -1),
    ("previous", 0, -1),
    ("this", 1, 0),
];

/// `timelib_get_relative_text()`: (amount, behavior).
fn get_relative_text(t: &mut Tok, behavior: &mut i64) -> i64 {
    while matches!(t.c(), b' ' | b'\t' | b'-' | b'/') {
        t.p += 1;
    }
    let w = word(t, |c| c.is_ascii_alphabetic());
    let mut value = 0;
    for (name, beh, v) in RELTEXT {
        if *name == w {
            value = *v;
            *behavior = *beh;
        }
    }
    value
}

const MONTHS: &[(&str, i64)] = &[
    ("jan", 1),
    ("feb", 2),
    ("mar", 3),
    ("apr", 4),
    ("may", 5),
    ("jun", 6),
    ("jul", 7),
    ("aug", 8),
    ("sep", 9),
    ("sept", 9),
    ("oct", 10),
    ("nov", 11),
    ("dec", 12),
    ("i", 1),
    ("ii", 2),
    ("iii", 3),
    ("iv", 4),
    ("v", 5),
    ("vi", 6),
    ("vii", 7),
    ("viii", 8),
    ("ix", 9),
    ("x", 10),
    ("xi", 11),
    ("xii", 12),
    ("january", 1),
    ("february", 2),
    ("march", 3),
    ("april", 4),
    ("june", 6),
    ("july", 7),
    ("august", 8),
    ("september", 9),
    ("october", 10),
    ("november", 11),
    ("december", 12),
];

/// `timelib_lookup_month()`.
fn lookup_month(t: &mut Tok) -> i64 {
    let w = word(t, |c| c.is_ascii_alphabetic());
    MONTHS.iter().find(|(n, _)| *n == w).map(|(_, v)| *v).unwrap_or(0)
}

/// `timelib_get_month()`.
fn get_month(t: &mut Tok) -> i64 {
    while matches!(t.c(), b' ' | b'\t' | b'-' | b'.' | b'/') {
        t.p += 1;
    }
    lookup_month(t)
}

/// `timelib_eat_spaces()`.
fn eat_spaces(t: &mut Tok) {
    loop {
        if matches!(t.c(), b' ' | b'\t') {
            t.p += 1;
        } else if t.c() == 0xe2 && t.at(1) == 0x80 && t.at(2) == 0xaf {
            t.p += 3;
        } else if t.c() == 0xc2 && t.at(1) == 0xa0 {
            t.p += 2;
        } else {
            break;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Micro,
    Second,
    Minute,
    Hour,
    Day,
    Month,
    Year,
    Weekday,
    Special,
}

fn relunit(w: &str) -> Option<(Unit, i64)> {
    Some(match w {
        "ms" | "msec" | "msecs" | "millisecond" | "milliseconds" => (Unit::Micro, 1000),
        "µs" | "usec" | "usecs" | "µsec" | "µsecs" | "microsecond" | "microseconds" => (Unit::Micro, 1),
        "sec" | "secs" | "second" | "seconds" => (Unit::Second, 1),
        "min" | "mins" | "minute" | "minutes" => (Unit::Minute, 1),
        "hour" | "hours" => (Unit::Hour, 1),
        "day" | "days" => (Unit::Day, 1),
        "week" | "weeks" => (Unit::Day, 7),
        "fortnight" | "fortnights" | "forthnight" | "forthnights" => (Unit::Day, 14),
        "month" | "months" => (Unit::Month, 1),
        "year" | "years" => (Unit::Year, 1),
        "mondays" | "monday" | "mon" => (Unit::Weekday, 1),
        "tuesdays" | "tuesday" | "tue" => (Unit::Weekday, 2),
        "wednesdays" | "wednesday" | "wed" => (Unit::Weekday, 3),
        "thursdays" | "thursday" | "thu" => (Unit::Weekday, 4),
        "fridays" | "friday" | "fri" => (Unit::Weekday, 5),
        "saturdays" | "saturday" | "sat" => (Unit::Weekday, 6),
        "sundays" | "sunday" | "sun" => (Unit::Weekday, 0),
        "weekday" | "weekdays" => (Unit::Special, SPECIAL_WEEKDAY),
        _ => return None,
    })
}

/// `timelib_lookup_relunit()`.
fn lookup_relunit(t: &mut Tok) -> Option<(Unit, i64)> {
    let w = word(t, |c| !matches!(c, b' ' | b',' | b'\t' | b';' | b':' | b'/' | b'.' | b'-' | b'(' | b')'));
    relunit(&w)
}

/// `timelib_set_relative()`; `keep_time` = `TIMELIB_TIME_PART_KEEP`.
fn set_relative(tl: &mut Tl, t: &mut Tok, amount: i64, behavior: i64, keep_time: bool) {
    let Some((unit, mult)) = lookup_relunit(t) else { return };
    let add = |e: &mut i64, errors: &mut usize| match amount.checked_mul(mult).and_then(|v| e.checked_add(v)) {
        Some(v) => *e = v,
        None => *errors += 1,
    };
    match unit {
        Unit::Micro => add(&mut tl.rel.us, &mut tl.errors),
        Unit::Second => add(&mut tl.rel.s, &mut tl.errors),
        Unit::Minute => add(&mut tl.rel.i, &mut tl.errors),
        Unit::Hour => add(&mut tl.rel.h, &mut tl.errors),
        Unit::Day => add(&mut tl.rel.d, &mut tl.errors),
        Unit::Month => add(&mut tl.rel.m, &mut tl.errors),
        Unit::Year => add(&mut tl.rel.y, &mut tl.errors),
        Unit::Weekday => {
            tl.have_weekday_relative();
            if !keep_time {
                tl.unhave_time();
            }
            tl.rel.d += (if amount > 0 { amount - 1 } else { amount }) * 7;
            tl.rel.weekday = mult;
            tl.rel.weekday_behavior = behavior;
        }
        Unit::Special => {
            tl.have_special_relative();
            if !keep_time {
                tl.unhave_time();
            }
            tl.rel.special_type = mult;
            tl.rel.special_amount = amount;
        }
    }
}

/// `timelib_timezone_lookup` (`timezonemap.h`): the first entry per abbreviation, as
/// `(abbreviation, total UTC offset, is_dst)`.
const ABBREVIATIONS: &[(&str, i32, bool)] = &[
    ("acdt", 37800, true), ("acst", 34200, false), ("addt", -7200, true), ("adt", -10800, true), ("aedt", 39600, true),
    ("aest", 36000, false), ("ahdt", -32400, true), ("ahst", -36000, false), ("akdt", -28800, true), ("akst", -32400, false),
    ("amt", -13840, false), ("apt", -10800, true), ("ast", -14400, false), ("awdt", 32400, true), ("awst", 28800, false),
    ("awt", -10800, true), ("bdst", 7200, true), ("bdt", -36000, true), ("bmt", -14309, false), ("bst", 3600, true),
    ("cast", 34200, false), ("cat", 7200, false), ("cddt", -14400, true), ("cdt", -18000, true), ("cemt", 10800, true),
    ("cest", 7200, true), ("cet", 3600, false), ("cmt", -15408, false), ("cpt", -18000, true), ("cst", -21600, false),
    ("cwt", -18000, true), ("chst", 36000, false), ("dmt", -1521, false), ("eat", 10800, false), ("eddt", -10800, true),
    ("edt", -14400, true), ("eest", 10800, true), ("eet", 7200, false), ("emt", -26248, false), ("ept", -14400, true),
    ("est", -18000, false), ("ewt", -14400, true), ("ffmt", -14660, false), ("fmt", -4056, false), ("gdt", 39600, true),
    ("gmt", 0, false), ("gst", 36000, false), ("hdt", -34200, true), ("hkst", 32400, true), ("hkt", 28800, false),
    ("hmt", -19776, false), ("hpt", -34200, true), ("hst", -36000, false), ("hwt", -34200, true), ("iddt", 14400, true),
    ("idt", 10800, true), ("imt", 25025, false), ("ist", 7200, false), ("jdt", 36000, true), ("jmt", 8440, false),
    ("jst", 32400, false), ("kdt", 36000, true), ("kmt", 5736, false), ("kst", 30600, false), ("lst", 9394, true),
    ("mddt", -18000, true), ("mdst", 16279, true), ("mdt", -21600, true), ("mest", 7200, true), ("met", 3600, false),
    ("mmt", 9017, false), ("mpt", -21600, true), ("msd", 14400, true), ("msk", 10800, false), ("mst", -25200, false),
    ("mwt", -21600, true), ("nddt", -5400, true), ("ndt", -9052, true), ("npt", -9000, true), ("nst", -12600, false),
    ("nwt", -9000, true), ("nzdt", 46800, true), ("nzmt", 41400, false), ("nzst", 43200, false), ("pddt", -21600, true),
    ("pdt", -25200, true), ("pkst", 21600, true), ("pkt", 18000, false), ("plmt", 25590, false), ("pmt", -13236, false),
    ("ppmt", -17340, false), ("ppt", -25200, true), ("pst", -28800, false), ("pwt", -25200, true), ("qmt", -18840, false),
    ("rmt", 5794, false), ("sast", 7200, false), ("sdmt", -16800, false), ("sjmt", -20173, false), ("smt", -13884, false),
    ("sst", -39600, false), ("tbmt", 10751, false), ("tmt", 12344, false), ("uct", 0, false), ("utc", 0, false),
    ("wast", 7200, true), ("wat", 3600, false), ("wemt", 7200, true), ("west", 3600, true), ("wet", 0, false),
    ("wib", 25200, false), ("wita", 28800, false), ("wit", 32400, false), ("wmt", 5040, false), ("yddt", -25200, true),
    ("ydt", -28800, true), ("ypt", -28800, true), ("yst", -32400, false), ("ywt", -28800, true), ("a", 3600, false),
    ("b", 7200, false), ("c", 10800, false), ("d", 14400, false), ("e", 18000, false), ("f", 21600, false),
    ("g", 25200, false), ("h", 28800, false), ("i", 32400, false), ("k", 36000, false), ("l", 39600, false),
    ("m", 43200, false), ("n", -3600, false), ("o", -7200, false), ("p", -10800, false), ("q", -14400, false),
    ("r", -18000, false), ("s", -21600, false), ("t", -25200, false), ("u", -28800, false), ("v", -32400, false),
    ("w", -36000, false), ("x", -39600, false), ("y", -43200, false), ("z", 0, false),
];

/// `abbr_search( $word, -1, 0 )`: total offset and DST flag of a zone abbreviation.
pub(crate) fn abbr_search(word: &str) -> Option<(i32, bool)> {
    let w = word.to_ascii_lowercase();
    if w == "utc" || w == "gmt" {
        return Some((0, false));
    }
    ABBREVIATIONS.iter().find(|(a, _, _)| *a == w).map(|(_, o, d)| (*o, *d))
}

/// `timelib_parse_tz_cor()`: `None` = not found.
fn parse_tz_cor(t: &mut Tok) -> Option<i64> {
    let begin = t.p;
    while t.c().is_ascii_digit() || t.c() == b':' {
        t.p += 1;
    }
    let s = &t.b[begin..t.p];
    let num = |from: usize| strtoll(&s[from.min(s.len())..]).unwrap_or(0);
    let hour = |v: i64| v * 3600;
    let min = |v: i64| v * 60;
    match s.len() {
        1 | 2 => Some(hour(num(0))),
        3 | 4 => {
            if s[1] == b':' {
                Some(hour(num(0)) + min(num(2)))
            } else if s[2] == b':' {
                Some(hour(num(0)) + min(num(3)))
            } else {
                let v = num(0);
                Some(hour(v / 100) + min(v % 100))
            }
        }
        5 if s[2] == b':' => Some(hour(num(0)) + min(num(3))),
        6 => {
            let v = num(0);
            Some(hour(v / 10000) + min((v / 100) % 100) + v % 100)
        }
        8 if s[2] == b':' && s[5] == b':' => Some(hour(num(0)) + min(num(3)) + num(6)),
        _ => None,
    }
}

/// `timelib_parse_zone()`: sets the zone of `tl`; returns false when not found.
fn parse_zone(tl: &mut Tl, t: &mut Tok) -> bool {
    let mut paren = 0;
    while matches!(t.c(), b' ' | b'\t' | b'(') {
        if t.c() == b'(' {
            paren += 1;
        }
        t.p += 1;
    }
    if t.c() == b'G' && t.at(1) == b'M' && t.at(2) == b'T' && matches!(t.at(3), b'+' | b'-') {
        t.p += 3;
    }
    let found = if t.c() == b'+' || t.c() == b'-' {
        let neg = t.c() == b'-';
        t.p += 1;
        tl.zone = ZoneKind::Offset;
        tl.dst = 0;
        match parse_tz_cor(t) {
            Some(v) => {
                tl.z = if neg { -v } else { v };
                true
            }
            None => {
                tl.z = 0;
                false
            }
        }
    } else {
        let begin = t.p;
        while t.c().is_ascii_alphanumeric() || matches!(t.c(), b'/' | b'_' | b'-' | b'+') {
            t.p += 1;
        }
        let w = String::from_utf8_lossy(&t.b[begin..t.p]).into_owned();
        let mut found = false;
        let mut offset = 0i64;
        if w.len() < 6
            && let Some((off, dst)) = abbr_search(&w) {
                offset = off as i64 - if dst { 3600 } else { 0 };
                tl.dst = dst as i64;
                tl.zone = ZoneKind::Abbr(w.to_ascii_uppercase());
                found = true;
            }
        if (!found || w == "UTC")
            && let Some(tz) = TimeZone::from_identifier(&w) {
                tl.zone = ZoneKind::Id(tz);
                found = true;
            }
        tl.z = offset;
        found
    };
    while paren > 0 && t.c() == b')' {
        t.p += 1;
        paren -= 1;
    }
    found
}

fn process_year(y: i64, len: usize) -> i64 {
    if y == UNSET || len >= 4 {
        y
    } else if y < 100 {
        if y < 70 { y + 2000 } else { y + 1900 }
    } else {
        y
    }
}

/// `timelib_day_of_week()` (0 = Sunday).
fn day_of_week(y: i64, m: i64, d: i64) -> i64 {
    (days_from_civil(y, m, d) + 4).rem_euclid(7)
}

/// `timelib_daynr_from_weeknr()`.
fn daynr_from_weeknr(iy: i64, iw: i64, id: i64) -> i64 {
    let dow = day_of_week(iy, 1, 1);
    let day = -(if dow > 4 { dow - 7 } else { dow });
    day + (iw - 1) * 7 + id
}

// ---------------------------------------------------------------------------------------
// The scanner
// ---------------------------------------------------------------------------------------

fn run_action(tl: &mut Tl, action: Action, tok: &[u8]) {
    let mut b = tok.to_vec();
    // C-string semantics: the token ends at the first NUL.
    if let Some(n) = b.iter().position(|&c| c == 0) {
        b.truncate(n);
    }
    let t = &mut Tok { b, p: 0 };
    match action {
        Action::Yesterday => {
            tl.have_relative = true;
            tl.unhave_time();
            tl.rel.d = -1;
        }
        Action::Now => {}
        Action::Noon => {
            tl.unhave_time();
            tl.have_time();
            tl.h = 12;
        }
        Action::Today => tl.unhave_time(),
        Action::Tomorrow => {
            tl.have_relative = true;
            tl.unhave_time();
            tl.rel.d = 1;
        }
        Action::Timestamp | Action::TimestampMs => {
            tl.have_relative = true;
            tl.unhave_date();
            tl.unhave_time();
            if !tl.have_tz() {
                return;
            }
            let is_negative = t.at(1) == b'-';
            let i = get_signed_nr(tl, t, 24);
            let mut us = 0;
            if action == Action::TimestampMs {
                let before = t.p;
                let v = get_signed_nr(tl, t, 6);
                us = (v as f64 * 10f64.powi(7 - (t.p - before) as i32)) as i64;
                if is_negative {
                    us = -us;
                }
            }
            tl.y = 1970;
            tl.m = 1;
            tl.d = 1;
            tl.h = 0;
            tl.i = 0;
            tl.s = 0;
            tl.us = 0;
            tl.rel.s += i;
            if action == Action::TimestampMs {
                tl.rel.us = us;
            }
            tl.zone = ZoneKind::Offset;
            tl.z = 0;
            tl.dst = 0;
        }
        Action::FirstLastDayOf => {
            tl.have_relative = true;
            tl.rel.first_last_day_of = if matches!(t.c(), b'l' | b'L') { LAST_DAY_OF_MONTH } else { FIRST_DAY_OF_MONTH };
        }
        Action::BackFrontOf => {
            tl.unhave_time();
            tl.have_time();
            if t.c() == b'b' {
                tl.h = get_nr(t, 2);
                tl.i = 15;
            } else {
                tl.h = get_nr(t, 2) - 1;
                tl.i = 45;
            }
            if !t.done() {
                eat_spaces(t);
                tl.h += meridian(t, tl.h);
            }
        }
        Action::WeekdayOf => {
            tl.have_relative = true;
            tl.have_special_relative();
            let mut behavior = 0;
            let i = get_relative_text(t, &mut behavior);
            eat_spaces(t);
            if i > 0 {
                tl.rel.special_type = SPECIAL_DAY_OF_WEEK_IN_MONTH;
                set_relative(tl, t, i, 1, false);
            } else {
                tl.rel.special_type = SPECIAL_LAST_DAY_OF_WEEK_IN_MONTH;
                set_relative(tl, t, i, behavior, false);
            }
        }
        Action::Time12 => {
            if !tl.have_time() {
                return;
            }
            tl.h = get_nr(t, 2);
            if t.c() == b':' || t.c() == b'.' {
                tl.i = get_nr(t, 2);
                if t.c() == b':' || t.c() == b'.' {
                    tl.s = get_nr(t, 2);
                }
            }
            eat_spaces(t);
            tl.h += meridian(t, tl.h);
        }
        Action::MssqlTime => {
            if !tl.have_time() {
                return;
            }
            tl.h = get_nr(t, 2);
            tl.i = get_nr(t, 2);
            if t.c() == b':' || t.c() == b'.' {
                tl.s = get_nr(t, 2);
                if t.c() == b':' || t.c() == b'.' {
                    tl.us = get_frac_nr(t);
                }
            }
            eat_spaces(t);
            tl.h += meridian(t, tl.h);
        }
        Action::Time24 => {
            if !tl.have_time() {
                return;
            }
            tl.h = get_nr(t, 2);
            if t.c() == b':' || t.c() == b'.' {
                tl.i = get_nr(t, 2);
                if t.c() == b':' || t.c() == b'.' {
                    tl.s = get_nr(t, 2);
                    if t.c() == b'.' {
                        tl.us = get_frac_nr(t);
                    }
                }
            }
            if !t.done() && !parse_zone(tl, t) {
                tl.errors += 1;
            }
        }
        Action::GnuNoColon => match tl.have_time {
            0 => {
                tl.h = get_nr(t, 2);
                tl.i = get_nr(t, 2);
                tl.s = 0;
                tl.have_time += 1;
            }
            1 => {
                tl.y = get_nr(t, 4);
                tl.have_time += 1;
            }
            _ => tl.errors += 1,
        },
        Action::IsoNoColon => {
            if !tl.have_time() {
                return;
            }
            tl.h = get_nr(t, 2);
            tl.i = get_nr(t, 2);
            tl.s = get_nr(t, 2);
            if !t.done() && !parse_zone(tl, t) {
                tl.errors += 1;
            }
        }
        Action::American => {
            if !tl.have_date() {
                return;
            }
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
            if t.c() == b'/' {
                let (y, len) = get_nr_ex(t, 4);
                tl.y = process_year(y, len);
            }
        }
        Action::IsoDate4 => {
            if !tl.have_date() {
                return;
            }
            tl.y = get_signed_nr(tl, t, 4);
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
        }
        Action::IsoDate2 | Action::GnuDateShort => {
            if !tl.have_date() {
                return;
            }
            let (y, len) = get_nr_ex(t, 4);
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
            tl.y = process_year(y, len);
        }
        Action::IsoDateX => {
            if !tl.have_date() {
                return;
            }
            tl.y = get_signed_nr(tl, t, 19);
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
        }
        Action::GnuDateShorter => {
            if !tl.have_date() {
                return;
            }
            let (y, len) = get_nr_ex(t, 4);
            tl.m = get_nr(t, 2);
            tl.d = 1;
            tl.y = process_year(y, len);
        }
        Action::DateFull => {
            if !tl.have_date() {
                return;
            }
            tl.d = get_nr(t, 2);
            skip_day_suffix(t);
            tl.m = get_month(t);
            let (y, len) = get_nr_ex(t, 4);
            tl.y = process_year(y, len);
        }
        Action::Pointed4 => {
            if !tl.have_date() {
                return;
            }
            tl.d = get_nr(t, 2);
            tl.m = get_nr(t, 2);
            tl.y = get_nr(t, 4);
        }
        Action::Pointed2 => {
            if !tl.have_date() {
                return;
            }
            tl.d = get_nr(t, 2);
            tl.m = get_nr(t, 2);
            let (y, len) = get_nr_ex(t, 2);
            tl.y = process_year(y, len);
        }
        Action::DateNoDay => {
            if !tl.have_date() {
                return;
            }
            tl.m = get_month(t);
            let (y, len) = get_nr_ex(t, 4);
            tl.d = 1;
            tl.y = process_year(y, len);
        }
        Action::DateNoDayRev => {
            if !tl.have_date() {
                return;
            }
            let (y, len) = get_nr_ex(t, 4);
            tl.m = get_month(t);
            tl.d = 1;
            tl.y = process_year(y, len);
        }
        Action::DateTextual | Action::PgTextShort => {
            if !tl.have_date() {
                return;
            }
            tl.m = get_month(t);
            tl.d = get_nr(t, 2);
            let (y, len) = get_nr_ex(t, 4);
            tl.y = process_year(y, len);
        }
        Action::DateNoYearRev => {
            if !tl.have_date() {
                return;
            }
            tl.d = get_nr(t, 2);
            skip_day_suffix(t);
            tl.m = get_month(t);
        }
        Action::DateNoColon => {
            if !tl.have_date() {
                return;
            }
            tl.y = get_nr(t, 4);
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
        }
        Action::XmlRpc => {
            if !tl.have_time() || !tl.have_date() {
                return;
            }
            tl.y = get_nr(t, 4);
            tl.m = get_nr(t, 2);
            tl.d = get_nr(t, 2);
            tl.h = get_nr(t, 2);
            tl.i = get_nr(t, 2);
            tl.s = get_nr(t, 2);
            if t.c() == b'.' {
                tl.us = get_frac_nr(t);
                if !t.done() && !parse_zone(tl, t) {
                    tl.errors += 1;
                }
            }
        }
        Action::PgYdotd => {
            if !tl.have_date() {
                return;
            }
            let (y, len) = get_nr_ex(t, 4);
            tl.d = get_nr(t, 3);
            tl.m = 1;
            tl.y = process_year(y, len);
        }
        Action::IsoWeekDay | Action::IsoWeek => {
            if !tl.have_date() {
                return;
            }
            tl.have_relative = true;
            tl.y = get_nr(t, 4);
            let w = get_nr(t, 2);
            let d = if action == Action::IsoWeekDay { get_nr(t, 1) } else { 1 };
            tl.m = 1;
            tl.d = 1;
            tl.rel.d = daynr_from_weeknr(tl.y, w, d);
        }
        Action::PgTextReverse => {
            if !tl.have_date() {
                return;
            }
            let (y, len) = get_nr_ex(t, 4);
            tl.m = get_month(t);
            tl.d = get_nr(t, 2);
            tl.y = process_year(y, len);
        }
        Action::Clf => {
            if !tl.have_time() || !tl.have_date() {
                return;
            }
            tl.d = get_nr(t, 2);
            tl.m = get_month(t);
            tl.y = get_nr(t, 4);
            tl.h = get_nr(t, 2);
            tl.i = get_nr(t, 2);
            tl.s = get_nr(t, 2);
            eat_spaces(t);
            if !parse_zone(tl, t) {
                tl.errors += 1;
            }
        }
        Action::Year4 => tl.y = get_nr(t, 4),
        Action::Ago => {
            let r = &mut tl.rel;
            r.y = -r.y;
            r.m = -r.m;
            r.d = -r.d;
            r.h = -r.h;
            r.i = -r.i;
            r.s = -r.s;
            r.weekday = -r.weekday;
            if r.weekday == 0 {
                r.weekday = -7;
            }
            if r.have_special_relative && r.special_type == SPECIAL_WEEKDAY {
                r.special_amount = -r.special_amount;
            }
        }
        Action::DayText => {
            tl.have_relative = true;
            tl.have_weekday_relative();
            tl.unhave_time();
            if let Some((_, mult)) = lookup_relunit(t) {
                tl.rel.weekday = mult;
            }
            if tl.rel.weekday_behavior != 2 {
                tl.rel.weekday_behavior = 1;
            }
        }
        Action::RelTextWeek => {
            tl.have_relative = true;
            while !t.done() {
                let before = t.p;
                let mut behavior = 0;
                let i = get_relative_text(t, &mut behavior);
                eat_spaces(t);
                set_relative(tl, t, i, behavior, false);
                tl.rel.weekday_behavior = 2;
                if t.p == before {
                    break;
                }
                if !tl.rel.have_weekday_relative {
                    tl.have_weekday_relative();
                    tl.rel.weekday = 1;
                }
            }
        }
        Action::RelText => {
            tl.have_relative = true;
            while !t.done() {
                let before = t.p;
                let mut behavior = 0;
                let i = get_relative_text(t, &mut behavior);
                eat_spaces(t);
                set_relative(tl, t, i, behavior, false);
                if t.p == before {
                    break;
                }
            }
        }
        Action::MonthText => {
            if !tl.have_date() {
                return;
            }
            tl.m = lookup_month(t);
        }
        Action::Tz => {
            if !tl.have_tz() {
                return;
            }
            eat_spaces(t);
            if !parse_zone(tl, t) {
                tl.errors += 1;
            }
        }
        Action::DateShortTime12 | Action::DateShortTime => {
            if !tl.have_date() {
                return;
            }
            tl.m = get_month(t);
            tl.d = get_nr(t, 2);
            if !tl.have_time() {
                return;
            }
            tl.h = get_nr(t, 2);
            tl.i = get_nr(t, 2);
            let sep = if action == Action::DateShortTime12 { t.c() == b':' || t.c() == b'.' } else { t.c() == b':' };
            if sep {
                tl.s = get_nr(t, 2);
                if t.c() == b'.' {
                    tl.us = get_frac_nr(t);
                }
            }
            if action == Action::DateShortTime12 {
                tl.h += meridian(t, tl.h);
            } else if !t.done() && !parse_zone(tl, t) {
                tl.errors += 1;
            }
        }
        Action::Relative => {
            tl.have_relative = true;
            while !t.done() {
                let before = t.p;
                let i = get_signed_nr(tl, t, 24);
                eat_spaces(t);
                set_relative(tl, t, i, 1, true);
                if t.p == before {
                    break;
                }
            }
        }
        Action::Skip => {}
        Action::Error => tl.errors += 1,
    }
}

/// Fast path for the overwhelmingly common MySQL `YYYY-MM-DD HH:MM:SS` (same result as
/// the `iso8601date4` + `timelong24` rules).
fn fast_mysql(s: &[u8], tl: &mut Tl) -> bool {
    if s.len() != 19 {
        return false;
    }
    let d = |i: usize| s[i].is_ascii_digit();
    if !(d(0) && d(1) && d(2) && d(3) && s[4] == b'-' && d(5) && d(6) && s[7] == b'-' && d(8) && d(9) && s[10] == b' ')
        || !(d(11) && d(12) && s[13] == b':' && d(14) && d(15) && s[16] == b':' && d(17) && d(18))
    {
        return false;
    }
    let n = |i: usize, l: usize| s[i..i + l].iter().fold(0i64, |a, c| a * 10 + (c - b'0') as i64);
    let (m, dd, h, i, sec) = (n(5, 2), n(8, 2), n(11, 2), n(14, 2), n(17, 2));
    // monthlz / daylz / hour24 / minute / second ranges of the grammar.
    if m > 12 || dd > 31 || h > 24 || i > 59 || sec > 60 {
        return false;
    }
    tl.have_date = true;
    tl.y = n(0, 4);
    tl.m = m;
    tl.d = dd;
    tl.have_time = 1;
    tl.h = h;
    tl.i = i;
    tl.s = sec;
    tl.us = 0;
    true
}

/// `timelib_strtotime()`: `None` when the string has parse errors.
fn scan(input: &str) -> Option<Tl> {
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c');
    let raw = input.as_bytes();
    let mut a = 0;
    let mut e = raw.len();
    while a < e && is_space(raw[a]) {
        a += 1;
    }
    while e > a && is_space(raw[e - 1]) {
        e -= 1;
    }
    let s = &raw[a..e];
    if s.is_empty() {
        return None;
    }
    let mut tl = Tl::new();
    if fast_mysql(s, &mut tl) {
        return Some(tl);
    }
    let mut buf = s.to_vec();
    buf.extend_from_slice(&[0u8; 8]);
    let rules = &*COMPILED;
    let mut pos = 0;
    while pos < s.len() {
        let c = buf[pos] as usize;
        let mut best: Option<(usize, Action)> = None;
        for r in rules {
            if !r.first[c] {
                continue;
            }
            if let Some(len) = r.pat.longest(&buf, pos)
                && len > 0 && best.is_none_or(|(l, _)| len > l) {
                    best = Some((len, r.action));
                }
        }
        let (len, action) = best.unwrap_or((1, Action::Error));
        run_action(&mut tl, action, &buf[pos..pos + len]);
        pos += len;
        if tl.errors > 0 {
            return None;
        }
    }
    Some(tl)
}

// ---------------------------------------------------------------------------------------
// Resolution (timelib_fill_holes + timelib_update_ts)
// ---------------------------------------------------------------------------------------

/// `timelib_do_normalize()` on (y, m, d, h, i, s, us).
fn normalize(t: &mut Tl) {
    let carry = |v: &mut i64, hi: &mut i64, base: i64| {
        *hi += v.div_euclid(base);
        *v = v.rem_euclid(base);
    };
    carry(&mut t.us, &mut t.s, 1_000_000);
    carry(&mut t.s, &mut t.i, 60);
    carry(&mut t.i, &mut t.h, 60);
    carry(&mut t.h, &mut t.d, 24);
    let m0 = t.m - 1;
    t.y += m0.div_euclid(12);
    t.m = m0.rem_euclid(12) + 1;
    let days = days_from_civil(t.y, t.m, 1) + t.d - 1;
    let (y, m, d) = civil_from_days(days);
    t.y = y;
    t.m = m as i64;
    t.d = d as i64;
}

/// `do_adjust_for_weekday()`.
fn adjust_for_weekday(t: &mut Tl) {
    let current_dow = day_of_week(t.y, t.m, t.d);
    if t.rel.weekday_behavior == 2 {
        if current_dow == 0 && t.rel.weekday != 0 {
            t.rel.weekday -= 7;
        }
        if t.rel.weekday == 0 && current_dow != 0 {
            t.rel.weekday = 7;
        }
        t.d -= current_dow;
        t.d += t.rel.weekday;
        return;
    }
    let mut difference = t.rel.weekday - current_dow;
    if (t.rel.d < 0 && difference < 0) || (t.rel.d >= 0 && difference <= -t.rel.weekday_behavior) {
        difference += 7;
    }
    if t.rel.weekday >= 0 {
        t.d += difference;
    } else {
        t.d -= 7 - (t.rel.weekday.abs() - current_dow);
    }
    t.rel.have_weekday_relative = false;
}

/// `do_adjust_special_weekday()`.
fn adjust_special_weekday(t: &mut Tl) {
    let count = t.rel.special_amount;
    let dow = day_of_week(t.y, t.m, t.d);
    t.d += (count / 5) * 7;
    let rem = count % 5;
    if count > 0 {
        if rem == 0 {
            if dow == 0 {
                t.d -= 2;
            } else if dow == 6 {
                t.d -= 1;
            }
        } else if dow == 6 {
            t.d += 1;
        } else if dow + rem > 5 {
            t.d += 2;
        }
    } else if rem == 0 {
        if dow == 6 {
            t.d += 2;
        } else if dow == 0 {
            t.d += 1;
        }
    } else if dow == 0 {
        t.d -= 1;
    } else if dow + rem < 1 {
        t.d -= 2;
    }
    t.d += rem;
}

/// `timelib_update_ts()` up to (and excluding) the time zone adjustment: the local
/// wall-clock seconds.
fn update_local(t: &mut Tl) -> i64 {
    // do_adjust_special_early()
    if t.rel.have_special_relative {
        match t.rel.special_type {
            SPECIAL_DAY_OF_WEEK_IN_MONTH => {
                t.d = 1;
                t.m += t.rel.m;
                t.rel.m = 0;
            }
            SPECIAL_LAST_DAY_OF_WEEK_IN_MONTH => {
                t.d = 1;
                t.m += t.rel.m + 1;
                t.rel.m = 0;
            }
            _ => {}
        }
    }
    let first_last = |t: &mut Tl| match t.rel.first_last_day_of {
        FIRST_DAY_OF_MONTH => t.d = 1,
        LAST_DAY_OF_MONTH => {
            t.d = 0;
            t.m += 1;
        }
        _ => {}
    };
    first_last(t);
    normalize(t);
    // do_adjust_relative()
    if t.rel.have_weekday_relative {
        adjust_for_weekday(t);
    }
    normalize(t);
    if t.have_relative {
        t.us += t.rel.us;
        t.s += t.rel.s;
        t.i += t.rel.i;
        t.h += t.rel.h;
        t.d += t.rel.d;
        t.m += t.rel.m;
        t.y += t.rel.y;
    }
    first_last(t);
    normalize(t);
    // do_adjust_special()
    if t.rel.have_special_relative && t.rel.special_type == SPECIAL_WEEKDAY {
        adjust_special_weekday(t);
    }
    normalize(t);
    days_from_civil(t.y, t.m, t.d) * 86_400 + t.h * 3600 + t.i * 60 + t.s
}

/// Offset info of a tz-database zone at `ts`: (offset, is_dst).
fn id_info(tz: &TimeZone, ts: i64) -> (i64, bool) {
    let z = tz.info_at(ts);
    (z.offset as i64, z.dst)
}

/// Start of the period containing `ts` (the last offset transition at or before `ts`),
/// searched within the preceding two days; `i64::MIN` if there is none in that window.
fn transition_time(tz: &TimeZone, ts: i64) -> i64 {
    let off = id_info(tz, ts).0;
    let mut lo = ts - 2 * 86_400;
    if id_info(tz, lo).0 == off {
        return i64::MIN;
    }
    let mut hi = ts;
    // invariant: offset(lo) != off, offset(hi) == off
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if id_info(tz, mid).0 == off {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// `do_adjust_timezone()` for tz-database zones: local seconds → unix timestamp.
fn adjust_id_zone(tz: &TimeZone, sse: i64, have_zone: bool, dst: bool) -> i64 {
    let (current_offset, current_is_dst) = id_info(tz, sse);
    let after_offset = id_info(tz, sse - current_offset).0;
    let mut actual_offset = after_offset;
    let mut actual_tt: Option<i64> = None; // lazily computed transition time of `actual`
    let mut actual_at = sse - current_offset;
    if current_offset == after_offset && have_zone {
        if current_offset >= 0 && dst && !current_is_dst {
            let earlier_offset = id_info(tz, sse - current_offset - 7200).0;
            if earlier_offset != after_offset {
                let after_tt = transition_time(tz, sse - current_offset);
                if sse - earlier_offset < after_tt {
                    actual_offset = earlier_offset;
                    actual_at = sse - current_offset - 7200;
                }
            }
        } else if current_offset <= 0 && current_is_dst && !dst {
            let later_offset = id_info(tz, sse - current_offset + 7200).0;
            if later_offset != after_offset {
                let later_tt = transition_time(tz, sse - current_offset + 7200);
                if sse - later_offset >= later_tt {
                    actual_offset = later_offset;
                    actual_at = sse - current_offset + 7200;
                    actual_tt = Some(later_tt);
                }
            }
        }
    }
    if current_offset == actual_offset {
        return sse - current_offset;
    }
    let tt = actual_tt.unwrap_or_else(|| transition_time(tz, actual_at));
    let in_transition = tt != i64::MIN && (sse - actual_offset) >= tt + (current_offset - actual_offset) && (sse - actual_offset) < tt;
    if !in_transition { sse - actual_offset } else { sse - current_offset }
}

/// `date_create( $string, $timezone )` with the current time `now` (unix seconds,
/// microseconds): `None` where PHP returns `false`.
pub fn date_create(input: &str, tz: &TimeZone, now: (i64, u32)) -> Option<DateTime> {
    let input = if input.is_empty() { "now" } else { input };
    let now_dt = DateTime { ts: now.0, us: now.1, tz: tz.clone() };
    let mut t = scan(input)?;
    if input.len() == 3 && input.eq_ignore_ascii_case("now") {
        return Some(now_dt);
    }
    // timelib_fill_holes( parsed, now, TIMELIB_NO_CLOBBER )
    let np = now_dt.parts();
    if t.have_date && t.have_time == 0 {
        t.h = 0;
        t.i = 0;
        t.s = 0;
        t.us = 0;
    }
    if t.y != UNSET || t.m != UNSET || t.d != UNSET || t.h != UNSET || t.i != UNSET || t.s != UNSET {
        if t.us == UNSET {
            t.us = 0;
        }
    } else if t.us == UNSET {
        t.us = np.micro as i64;
    }
    let fill = |v: &mut i64, n: i64| {
        if *v == UNSET {
            *v = n;
        }
    };
    fill(&mut t.y, np.year);
    fill(&mut t.m, np.month as i64);
    fill(&mut t.d, np.day as i64);
    fill(&mut t.h, np.hour as i64);
    fill(&mut t.i, np.minute as i64);
    fill(&mut t.s, np.second as i64);
    // z/dst are only filled when the string carried no tz-database zone (an unset dst
    // stays "truthy" for do_adjust_timezone(), like timelib's TIMELIB_UNSET).
    if !matches!(t.zone, ZoneKind::Id(_)) {
        fill(&mut t.dst, np.zone.dst as i64);
    }
    let have_zone = t.have_zone > 0;
    let zone = match std::mem::replace(&mut t.zone, ZoneKind::None) {
        ZoneKind::None => match tz {
            TimeZone::Offset(o) => {
                t.z = *o as i64;
                ZoneKind::Offset
            }
            TimeZone::Abbr { abbr, offset, dst } => {
                t.z = *offset as i64 - if *dst { 3600 } else { 0 };
                t.dst = *dst as i64;
                ZoneKind::Abbr(abbr.clone())
            }
            TimeZone::Id { .. } => ZoneKind::Id(tz.clone()),
        },
        other => other,
    };
    // Absurd magnitudes (PHP overflows silently) are rejected instead of panicking.
    const LIMIT: i64 = 100_000_000_000;
    let r = &t.rel;
    if [t.y, t.m, t.d, r.y, r.m].iter().any(|v| v.abs() > LIMIT)
        || [t.h, t.i, t.s, t.us, r.d, r.h, r.i, r.s, r.us, t.z].iter().any(|v| v.abs() > LIMIT * 1000)
    {
        return None;
    }
    let sse = update_local(&mut t);
    let (ts, out_tz) = match zone {
        ZoneKind::Offset => (sse - t.z, TimeZone::Offset(t.z as i32)),
        ZoneKind::Abbr(abbr) => {
            let total = t.z + t.dst * 3600;
            (sse - total, TimeZone::Abbr { abbr, offset: total as i32, dst: t.dst != 0 })
        }
        ZoneKind::Id(z) => (adjust_id_zone(&z, sse, have_zone, t.dst != 0), z),
        ZoneKind::None => (sse, TimeZone::utc()),
    };
    Some(DateTime { ts, us: t.us.clamp(0, 999_999) as u32, tz: out_tz })
}

/// `date_create_immutable_from_format( $format, $datetime, $timezone )` /
/// `DateTime::createFromFormat()` (timelib's `timelib_parse_from_format()` +
/// `php_date_initialize()`), for the numeric date/time format characters WordPress uses:
///
/// * `Y` (1-4 digits), `y` (2 digits, `< 70` → 20xx), `m`/`n`, `d`/`j`, `H`/`G` (1-2 digits),
///   `i`, `s` (exactly 2 digits) — each must start with a digit;
/// * `' '` matches zero or more spaces/tabs (and NBSP / NNBSP);
/// * `!` resets every field to the Unix epoch, `|` resets the fields not parsed yet;
/// * `\x` and any other non-letter character match literally.
///
/// Out-of-range values overflow like PHP (`2024-02-30` → March 1st, hour `24` → next day);
/// trailing data, missing data, an unexpected character or a NUL byte (PHP: `ValueError`)
/// give `None` (PHP `false`). Fields absent from the format come from `now` (seconds,
/// microseconds) in `tz`. Other format letters are not supported and give `None`.
///
/// `date_create_immutable_from_format( 'Y-m-d H:i:s', $mysql_date, $tz )` (feeds,
/// `get_post_datetime()`) is the main use; see [`crate::date::date_create_from_mysql`].
pub fn date_create_from_format(format: &str, datetime: &str, tz: &TimeZone, now: (i64, u32)) -> Option<DateTime> {
    if datetime.contains('\0') {
        return None;
    }
    let s = datetime.as_bytes();
    let f = format.as_bytes();
    let at = |i: usize| -> u8 { s.get(i).copied().unwrap_or(0) };
    #[derive(Clone, Copy, Default)]
    struct F {
        y: Option<i64>,
        m: Option<i64>,
        d: Option<i64>,
        h: Option<i64>,
        i: Option<i64>,
        s: Option<i64>,
        us: Option<i64>,
    }
    let epoch = F { y: Some(1970), m: Some(1), d: Some(1), h: Some(0), i: Some(0), s: Some(0), us: Some(0) };
    let reset_unset = |t: &mut F| {
        t.y = t.y.or(epoch.y);
        t.m = t.m.or(epoch.m);
        t.d = t.d.or(epoch.d);
        t.h = t.h.or(epoch.h);
        t.i = t.i.or(epoch.i);
        t.s = t.s.or(epoch.s);
        t.us = t.us.or(epoch.us);
    };
    // timelib_get_nr_ex(): up to `max` digits (the caller checked the first one).
    let nr = |p: &mut usize, max: usize| -> (i64, usize) {
        let start = *p;
        while *p < s.len() && *p - start < max && s[*p].is_ascii_digit() {
            *p += 1;
        }
        let v = datetime[start..*p].parse::<i64>().unwrap_or(0);
        (v, *p - start)
    };
    let mut t = F::default();
    let mut p = 0usize;
    let mut fi = 0usize;
    while fi < f.len() && p < s.len() {
        let fc = f[fi];
        match fc {
            b'd' | b'j' | b'm' | b'n' | b'Y' | b'y' | b'H' | b'G' | b'i' | b's' => {
                // TIMELIB_CHECK_NUMBER
                if !at(p).is_ascii_digit() {
                    return None;
                }
                let max = if fc == b'Y' { 4 } else { 2 };
                let (v, len) = nr(&mut p, max);
                match fc {
                    b'd' | b'j' => t.d = Some(v),
                    b'm' | b'n' => t.m = Some(v),
                    b'Y' => t.y = Some(v),
                    b'y' => t.y = Some(process_year(v, len)),
                    b'H' | b'G' => t.h = Some(v),
                    b'i' | b's' => {
                        if len != 2 {
                            return None;
                        }
                        if fc == b'i' {
                            t.i = Some(v);
                        } else {
                            t.s = Some(v);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            b' ' => {
                // timelib_eat_spaces(): spaces, tabs, NNBSP (U+202F) and NBSP (U+00A0).
                loop {
                    if matches!(at(p), b' ' | b'\t') {
                        p += 1;
                    } else if at(p) == 0xe2 && at(p + 1) == 0x80 && at(p + 2) == 0xaf {
                        p += 3;
                    } else if at(p) == 0xc2 && at(p + 1) == 0xa0 {
                        p += 2;
                    } else {
                        break;
                    }
                }
            }
            b'!' => t = epoch,
            b'|' => reset_unset(&mut t),
            b'\\' => {
                fi += 1;
                if fi >= f.len() || at(p) != f[fi] {
                    return None;
                }
                p += 1;
            }
            c if c.is_ascii_alphabetic() => {
                tracing::warn!("date_create_from_format: unsupported format character {:?}", c as char);
                return None;
            }
            c => {
                if at(p) != c {
                    return None;
                }
                p += 1;
            }
        }
        fi += 1;
    }
    if p < s.len() {
        // "Trailing data"
        return None;
    }
    // Trailing reset specifiers are valid; anything else is "Data missing".
    while fi < f.len() {
        match f[fi] {
            b'+' => {}
            b'!' => t = epoch,
            b'|' => reset_unset(&mut t),
            _ => return None,
        }
        fi += 1;
    }
    // A parsed time part zeroes the unparsed ones.
    if t.h.is_some() || t.i.is_some() || t.s.is_some() || t.us.is_some() {
        t.h = t.h.or(Some(0));
        t.i = t.i.or(Some(0));
        t.s = t.s.or(Some(0));
        t.us = t.us.or(Some(0));
    }
    // timelib_fill_holes( TIMELIB_NO_CLOBBER ) from now in `tz`.
    let np = DateTime { ts: now.0, us: now.1, tz: tz.clone() }.parts();
    let any = t.y.is_some() || t.m.is_some() || t.d.is_some() || t.h.is_some() || t.i.is_some() || t.s.is_some();
    let us = t.us.unwrap_or(if any { 0 } else { np.micro as i64 });
    let sse = crate::datetime::local_seconds(
        t.y.unwrap_or(np.year),
        t.m.unwrap_or(np.month as i64),
        t.d.unwrap_or(np.day as i64),
        t.h.unwrap_or(np.hour as i64),
        t.i.unwrap_or(np.minute as i64),
        t.s.unwrap_or(np.second as i64),
    );
    let ts = match tz {
        TimeZone::Offset(o) => sse - *o as i64,
        TimeZone::Abbr { offset, .. } => sse - *offset as i64,
        TimeZone::Id { .. } => adjust_id_zone(tz, sse, false, false),
    };
    Some(DateTime { ts, us: us.clamp(0, 999_999) as u32, tz: tz.clone() })
}

/// `new DateTimeZone( $timezone )` parsing (`timezone_initialize()`): offsets
/// (`+05:30`, `-0800`, `GMT+2`), abbreviations (`EST`, `CEST`, military letters) and
/// tz-database identifiers. `None` where PHP throws.
pub fn parse_timezone(name: &str) -> Option<TimeZone> {
    if name.contains('\0') {
        return None;
    }
    let mut tl = Tl::new();
    let t = &mut Tok { b: name.as_bytes().to_vec(), p: 0 };
    if !parse_zone(&mut tl, t) || !t.done() {
        return None;
    }
    match tl.zone {
        ZoneKind::Offset => {
            if tl.z >= 360_000 || tl.z <= -360_000 {
                return None;
            }
            Some(TimeZone::Offset(tl.z as i32))
        }
        ZoneKind::Abbr(abbr) => {
            let dst = tl.dst > 0;
            Some(TimeZone::Abbr { abbr, offset: (tl.z + if dst { 3600 } else { 0 }) as i32, dst })
        }
        ZoneKind::Id(z) => Some(z),
        ZoneKind::None => None,
    }
}

/// PHP `strtotime( $datetime, $base_timestamp )` with WordPress' default time zone (UTC):
/// `None` where PHP returns `false`.
pub fn strtotime(input: &str, now: i64) -> Option<i64> {
    if input.trim().is_empty() {
        // strtotime('') is false (empty string error), unlike date_create('').
        return None;
    }
    date_create(input, &TimeZone::utc(), (now, 0)).map(|d| d.ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(s: &str, tz: &str) -> Option<String> {
        let tz = TimeZone::new(tz).unwrap();
        // 2026-12-08 04:54:31.326 UTC (a Tuesday).
        date_create(s, &tz, (1_796_705_671, 326_000)).map(|d| d.format("Y-m-d H:i:s.u|e|T|P|U"))
    }

    #[test]
    fn grammar_compiles_and_matches() {
        assert!(COMPILED.len() == RULES.len());
        assert_eq!(fmt("2023-11-14 22:13:20", "UTC").unwrap(), "2023-11-14 22:13:20.000000|UTC|UTC|+00:00|1700000000");
    }

    #[test]
    fn matches_php_relative_formats() {
        // Captured from PHP 8.3 date_create( $s, new DateTimeZone( $tz ) ) at the same "now".
        let cases = [
            ("first day of next month", "UTC", "2027-01-01 04:54:31.326000|UTC|UTC|+00:00|1798779271"),
            ("last day of this month", "UTC", "2026-12-31 04:54:31.326000|UTC|UTC|+00:00|1798692871"),
            ("first monday of january 2024", "UTC", "2024-01-01 00:00:00.000000|UTC|UTC|+00:00|1704067200"),
            ("2023-W46", "UTC", "2023-11-13 00:00:00.000000|UTC|UTC|+00:00|1699833600"),
            ("2023-W46-2", "Europe/Paris", "2023-11-14 00:00:00.000000|Europe/Paris|CET|+01:00|1699916400"),
            ("next week", "UTC", "2026-12-14 04:54:31.326000|UTC|UTC|+00:00|1797224071"),
            ("2023", "UTC", "2026-12-08 20:23:00.000000|UTC|UTC|+00:00|1796761380"),
            ("1999", "UTC", "1999-12-08 04:54:31.000000|UTC|UTC|+00:00|944628871"),
            ("2023-11-14 22:13:20 PST", "UTC", "2023-11-14 22:13:20.000000|PST|PST|-08:00|1700028800"),
            ("2023-11-14 22:13:20 IST", "UTC", "2023-11-14 22:13:20.000000|IST|IST|+02:00|1699992800"),
        ];
        for (s, tz, want) in cases {
            assert_eq!(fmt(s, tz).as_deref(), Some(want), "{s} [{tz}]");
        }
        assert_eq!(fmt("2023-11-14 22:13:20 europe/paris", "UTC"), None);
        assert_eq!(fmt("garbage", "UTC"), None);
    }
}
