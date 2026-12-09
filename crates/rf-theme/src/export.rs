//! Site export (block-template-utils.php): `wp_generate_block_templates_export_file()` —
//! the active theme with its templates, template parts and merged theme.json, as a ZIP
//! archive — plus the small ZIP writer it needs (PHP's `ZipArchive`).

use crate::block_templates::{_remove_theme_attribute_from_template_part_block, TemplateQuery, get_block_templates, wp_is_theme_directory_ignored};
use indexmap::IndexMap;
use rf_core::{Ctx, Value, WpError};
use std::io::Write;

/// The entries of an archive in `ZipArchive` order: name → content (`None` for an empty
/// directory). Adding a name that exists replaces its content in place
/// (`ZipArchive::FL_OVERWRITE`, the PHP 8 default).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ZipEntries(pub IndexMap<String, Option<Vec<u8>>>);

impl ZipEntries {
    /// `ZipArchive::addEmptyDir( $dirname )`.
    pub fn add_empty_dir(&mut self, name: &str) {
        let name = format!("{}/", name.trim_end_matches('/'));
        self.0.insert(name, None);
    }

    /// `ZipArchive::addFromString( $name, $content )` / `addFile()`.
    pub fn add_from_string(&mut self, name: &str, content: impl Into<Vec<u8>>) {
        self.0.insert(name.to_string(), Some(content.into()));
    }

    /// Writes the archive (deflated entries, like `ZipArchive`'s default compression).
    pub fn write_zip(&self, out: &mut impl Write) -> std::io::Result<()> {
        let mut central = Vec::new();
        let mut offset: u32 = 0;
        let mut count: u16 = 0;
        // DOS date/time: 1980-01-01 00:00 (deterministic output).
        let (dos_time, dos_date): (u16, u16) = (0, (1 << 5) | 1);
        for (name, content) in &self.0 {
            let data = content.as_deref().unwrap_or(&[]);
            let crc = crc32fast::hash(data);
            let (method, payload): (u16, Vec<u8>) = if content.is_some() && !data.is_empty() {
                let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(data)?;
                (8, enc.finish()?)
            } else {
                (0, Vec::new())
            };
            let name_b = name.as_bytes();
            let mut local = Vec::with_capacity(30 + name_b.len());
            local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes()); // version needed
            local.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
            local.extend_from_slice(&method.to_le_bytes());
            local.extend_from_slice(&dos_time.to_le_bytes());
            local.extend_from_slice(&dos_date.to_le_bytes());
            local.extend_from_slice(&crc.to_le_bytes());
            local.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            local.extend_from_slice(&(data.len() as u32).to_le_bytes());
            local.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name_b);
            out.write_all(&local)?;
            out.write_all(&payload)?;

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&(0x0300u16 | 20).to_le_bytes()); // made by: Unix
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0x0800u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&dos_time.to_le_bytes());
            central.extend_from_slice(&dos_date.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra
            central.extend_from_slice(&0u16.to_le_bytes()); // comment
            central.extend_from_slice(&0u16.to_le_bytes()); // disk
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            let mode: u32 = if content.is_none() { 0o040755 } else { 0o100644 };
            let external = (mode << 16) | if content.is_none() { 0x10 } else { 0 };
            central.extend_from_slice(&external.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_b);

            offset += (local.len() + payload.len()) as u32;
            count += 1;
        }
        out.write_all(&central)?;
        let mut end = Vec::with_capacity(22);
        end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&count.to_le_bytes());
        end.extend_from_slice(&count.to_le_bytes());
        end.extend_from_slice(&(central.len() as u32).to_le_bytes());
        end.extend_from_slice(&offset.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        out.write_all(&end)
    }
}

/// `get_temp_dir()`: `WP_TEMP_DIR` when defined, else the system temporary directory
/// (with a trailing slash).
pub fn get_temp_dir(ctx: &Ctx) -> String {
    if let Some(d) = ctx.cfg().constant("WP_TEMP_DIR").filter(|d| !d.is_empty()) {
        return rf_core::util::trailingslashit(d);
    }
    rf_core::util::trailingslashit(&std::env::temp_dir().to_string_lossy())
}

fn collect_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    // RecursiveDirectoryIterator follows the directory order of the file system; sort for
    // deterministic archives.
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            collect_files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The archive entries `wp_generate_block_templates_export_file()` writes, in order.
pub fn block_templates_export_entries(ctx: &Ctx) -> ZipEntries {
    let mut zip = ZipEntries::default();
    zip.add_empty_dir("templates");
    zip.add_empty_dir("parts");

    // Get path of the theme.
    let theme_path = crate::util::wp_normalize_path(&crate::dirs::get_stylesheet_directory(ctx));
    // Make a copy of the current theme.
    let mut files = Vec::new();
    collect_files(std::path::Path::new(&theme_path), &mut files);
    for file in files {
        let file_path = crate::util::wp_normalize_path(&file.to_string_lossy());
        let relative_path = file_path.get(theme_path.len() + 1..).unwrap_or("").to_string();
        if !wp_is_theme_directory_ignored(&relative_path)
            && let Ok(bytes) = std::fs::read(&file)
        {
            zip.add_from_string(&relative_path, bytes);
        }
    }

    // Load templates into the zip file.
    for template in get_block_templates(ctx, &TemplateQuery::default(), "wp_template") {
        let blocks = rf_blocks::parse_blocks(&template.content);
        let content = rf_blocks::serialize::traverse_and_serialize_blocks(
            &blocks,
            &mut rf_blocks::serialize::BlockVisitors {
                pre: Some(Box::new(|block, _, _| {
                    _remove_theme_attribute_from_template_part_block(block);
                    String::new()
                })),
                post: None,
            },
        );
        zip.add_from_string(&format!("templates/{}.html", template.slug.as_deref().unwrap_or("")), content);
    }

    // Load template parts into the zip file.
    for part in get_block_templates(ctx, &TemplateQuery::default(), "wp_template_part") {
        zip.add_from_string(&format!("parts/{}.html", part.slug.as_deref().unwrap_or("")), part.content);
    }

    // Load theme.json into the zip file.
    let mut tree = (*rf_themejson::resolver::get_theme_data(ctx, false)).clone();
    // Merge with user data.
    tree.merge(&rf_themejson::resolver::get_user_data(ctx));
    let mut theme_json_raw = tree.get_data();
    // If a version is defined, add a schema.
    if theme_json_raw.get("version").is_some_and(rf_core::php::truthy) {
        let theme_json_version = format!("wp/{}", rf_core::WP_VERSION.get(..3).unwrap_or(rf_core::WP_VERSION));
        let mut m = rf_core::Map::new();
        m.insert("$schema".into(), Value::String(format!("https://schemas.wp.org/{theme_json_version}/theme.json")));
        if let Value::Object(o) = theme_json_raw {
            for (k, v) in o {
                m.insert(k, v);
            }
        }
        theme_json_raw = Value::Object(m);
    }
    // Convert to a string.
    let flags = rf_core::util::JsonFlags { pretty_print: true, unescaped_slashes: true, unescaped_unicode: true, ..Default::default() };
    let theme_json_encoded = rf_core::util::php_json_encode(&theme_json_raw, flags);
    // Replace 4 spaces with a tab.
    static FOUR: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?m)^(?: {4})+").unwrap());
    let theme_json_tabbed = FOUR.replace_all(&theme_json_encoded, |c: &regex::Captures| "\t".repeat(c[0].len() / 4));
    zip.add_from_string("theme.json", theme_json_tabbed.into_owned());
    zip
}

/// `wp_generate_block_templates_export_file()`: writes the export archive to the temporary
/// directory and returns its path.
pub fn wp_generate_block_templates_export_file(ctx: &Ctx) -> Result<String, WpError> {
    let obscura = rf_core::util::wp_generate_password(12, false, false);
    let theme_name = crate::util::basename(&crate::dirs::get_stylesheet(ctx));
    let filename = format!("{}{theme_name}{obscura}.zip", get_temp_dir(ctx));
    let entries = block_templates_export_entries(ctx);
    let unable = || WpError::new("unable_to_create_zip", rf_l10n::__(ctx, "Unable to open export file (archive) for writing.", "default"));
    let mut file = std::fs::File::create(&filename).map_err(|_| unable())?;
    entries.write_zip(&mut file).map_err(|_| unable())?;
    Ok(filename)
}
