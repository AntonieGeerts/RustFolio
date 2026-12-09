//! Port of `WP_HTML_Doctype_Info` (`wp-includes/html-api/class-wp-html-doctype-info.php`).

/// Port of `WP_HTML_Doctype_Info`: the parsed contents of a DOCTYPE token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctypeInfo {
    /// `$name` (lower-cased), if any.
    pub name: Option<String>,
    /// `$public_identifier`, if any.
    pub public_identifier: Option<String>,
    /// `$system_identifier`, if any.
    pub system_identifier: Option<String>,
    /// `$indicated_compatibility_mode`: `"quirks"`, `"limited-quirks"` or `"no-quirks"`.
    pub indicated_compatibility_mode: &'static str,
}

const QUIRKS_PUBLIC_PREFIXES: &[&str] = &[
    "+//silmaril//dtd html pro v0r11 19970101//",
    "-//as//dtd html 3.0 aswedit + extensions//",
    "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    "-//ietf//dtd html 2.0 level 1//",
    "-//ietf//dtd html 2.0 level 2//",
    "-//ietf//dtd html 2.0 strict level 1//",
    "-//ietf//dtd html 2.0 strict level 2//",
    "-//ietf//dtd html 2.0 strict//",
    "-//ietf//dtd html 2.0//",
    "-//ietf//dtd html 2.1e//",
    "-//ietf//dtd html 3.0//",
    "-//ietf//dtd html 3.2 final//",
    "-//ietf//dtd html 3.2//",
    "-//ietf//dtd html 3//",
    "-//ietf//dtd html level 0//",
    "-//ietf//dtd html level 1//",
    "-//ietf//dtd html level 2//",
    "-//ietf//dtd html level 3//",
    "-//ietf//dtd html strict level 0//",
    "-//ietf//dtd html strict level 1//",
    "-//ietf//dtd html strict level 2//",
    "-//ietf//dtd html strict level 3//",
    "-//ietf//dtd html strict//",
    "-//ietf//dtd html//",
    "-//metrius//dtd metrius presentational//",
    "-//microsoft//dtd internet explorer 2.0 html strict//",
    "-//microsoft//dtd internet explorer 2.0 html//",
    "-//microsoft//dtd internet explorer 2.0 tables//",
    "-//microsoft//dtd internet explorer 3.0 html strict//",
    "-//microsoft//dtd internet explorer 3.0 html//",
    "-//microsoft//dtd internet explorer 3.0 tables//",
    "-//netscape comm. corp.//dtd html//",
    "-//netscape comm. corp.//dtd strict html//",
    "-//o'reilly and associates//dtd html 2.0//",
    "-//o'reilly and associates//dtd html extended 1.0//",
    "-//o'reilly and associates//dtd html extended relaxed 1.0//",
    "-//sq//dtd html 2.0 hotmetal + extensions//",
    "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    "-//spyglass//dtd html 2.0 extended//",
    "-//sun microsystems corp.//dtd hotjava html//",
    "-//sun microsystems corp.//dtd hotjava strict html//",
    "-//w3c//dtd html 3 1995-03-24//",
    "-//w3c//dtd html 3.2 draft//",
    "-//w3c//dtd html 3.2 final//",
    "-//w3c//dtd html 3.2//",
    "-//w3c//dtd html 3.2s draft//",
    "-//w3c//dtd html 4.0 frameset//",
    "-//w3c//dtd html 4.0 transitional//",
    "-//w3c//dtd html experimental 19960712//",
    "-//w3c//dtd html experimental 970421//",
    "-//w3c//dtd w3 html//",
    "-//w3o//dtd w3 html 3.0//",
    "-//webtechs//dtd mozilla html 2.0//",
    "-//webtechs//dtd mozilla html//",
];

impl DoctypeInfo {
    fn new(
        name: Option<String>,
        public_identifier: Option<String>,
        system_identifier: Option<String>,
        force_quirks: bool,
    ) -> Self {
        let mode = Self::compute_mode(&name, &public_identifier, &system_identifier, force_quirks);
        DoctypeInfo {
            name,
            public_identifier,
            system_identifier,
            indicated_compatibility_mode: mode,
        }
    }

    fn compute_mode(
        name: &Option<String>,
        public: &Option<String>,
        system: &Option<String>,
        force_quirks: bool,
    ) -> &'static str {
        if force_quirks {
            return "quirks";
        }
        if name.as_deref() == Some("html") && public.is_none() && system.is_none() {
            return "no-quirks";
        }
        if name.as_deref() != Some("html") {
            return "quirks";
        }
        let public = public.as_deref().unwrap_or("").to_ascii_lowercase();
        let system = system.as_deref().unwrap_or("").to_ascii_lowercase();
        if public == "-//w3o//dtd w3 html strict 3.0//en//"
            || public == "-/w3c/dtd html 4.0 transitional/en"
            || public == "html"
        {
            return "quirks";
        }
        if system == "http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd" {
            return "quirks";
        }
        if public.is_empty() {
            return "no-quirks";
        }
        if QUIRKS_PUBLIC_PREFIXES.iter().any(|p| public.starts_with(p)) {
            return "quirks";
        }
        let html401 = public.starts_with("-//w3c//dtd html 4.01 frameset//")
            || public.starts_with("-//w3c//dtd html 4.01 transitional//");
        if system.is_empty() && html401 {
            return "quirks";
        }
        if public.starts_with("-//w3c//dtd xhtml 1.0 frameset//")
            || public.starts_with("-//w3c//dtd xhtml 1.0 transitional//")
        {
            return "limited-quirks";
        }
        if !system.is_empty() && html401 {
            return "limited-quirks";
        }
        "no-quirks"
    }

    /// `WP_HTML_Doctype_Info::from_doctype_token()`.
    pub fn from_doctype_token(doctype_html: &str) -> Option<DoctypeInfo> {
        let mut name: Option<String> = None;
        let mut public_id: Option<String> = None;
        let mut system_id: Option<String> = None;

        let raw = doctype_html.as_bytes();
        if raw.len() < 10 || !raw[..9].eq_ignore_ascii_case(b"<!DOCTYPE") {
            return None;
        }
        let end = raw.len() - 1;
        let mut at = 9;
        if raw[end] != b'>' || raw[at..].iter().take_while(|&&c| c != b'>').count() + at < end {
            return None;
        }

        let html = doctype_html.replace("\r\n", "\n").replace('\r', "\n");
        let h = html.as_bytes();
        let end = h.len() - 1;
        let ws = b" \t\n\x0c\r";
        let spn = |at: usize, max: usize| {
            h[at.min(h.len())..]
                .iter()
                .take(max)
                .take_while(|c| ws.contains(c))
                .count()
        };
        let cspn = |at: usize, set: &[u8], max: usize| {
            h[at.min(h.len())..]
                .iter()
                .take(max)
                .take_while(|c| !set.contains(c))
                .count()
        };
        let s = |a: usize, l: usize| {
            String::from_utf8_lossy(&h[a.min(h.len())..(a + l).min(h.len())]).into_owned()
        };

        at += spn(at, usize::MAX);
        if at >= end {
            return Some(Self::new(name, public_id, system_id, true));
        }

        let name_length = cspn(at, ws, end - at);
        name = Some(
            s(at, name_length)
                .to_ascii_lowercase()
                .replace('\0', "\u{FFFD}"),
        );
        at += name_length;
        at += spn(at, end.saturating_sub(at));
        if at >= end {
            return Some(Self::new(name, public_id, system_id, false));
        }
        if at + 6 >= end {
            return Some(Self::new(name, public_id, system_id, true));
        }

        
        let parse_public = if h[at..at + 6].eq_ignore_ascii_case(b"PUBLIC") {
            at += 6;
            at += spn(at, end.saturating_sub(at));
            if at >= end {
                return Some(Self::new(name, public_id, system_id, true));
            }
            true
        } else if h[at..at + 6].eq_ignore_ascii_case(b"SYSTEM") {
            at += 6;
            at += spn(at, end.saturating_sub(at));
            if at >= end {
                return Some(Self::new(name, public_id, system_id, true));
            }
            false
        } else {
            return Some(Self::new(name, public_id, system_id, true));
        };

        if parse_public {
            let closer_quote = h[at];
            if closer_quote != b'"' && closer_quote != b'\'' {
                return Some(Self::new(name, public_id, system_id, true));
            }
            at += 1;
            let len = cspn(at, &[closer_quote], end.saturating_sub(at));
            public_id = Some(s(at, len).replace('\0', "\u{FFFD}"));
            at += len;
            if at >= end || h[at] != closer_quote {
                return Some(Self::new(name, public_id, system_id, true));
            }
            at += 1;
            at += spn(at, end.saturating_sub(at));
            if at >= end {
                return Some(Self::new(name, public_id, system_id, false));
            }
        }

        let closer_quote = h[at];
        if closer_quote != b'"' && closer_quote != b'\'' {
            return Some(Self::new(name, public_id, system_id, true));
        }
        at += 1;
        let len = cspn(at, &[closer_quote], end.saturating_sub(at));
        system_id = Some(s(at, len).replace('\0', "\u{FFFD}"));
        at += len;
        if at >= end || h[at] != closer_quote {
            return Some(Self::new(name, public_id, system_id, true));
        }
        Some(Self::new(name, public_id, system_id, false))
    }
}
