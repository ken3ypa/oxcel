use std::collections::HashMap;
use std::io::{Read, Seek, Write};

use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::xml::{
    detect_xml_prefix, extract_attr, extract_prefixed_attr, qname, split_elements, xml_unescape,
};

const MAX_ZIP_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ZIP_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

pub(super) fn normalize_zip_path(raw: &str) -> String {
    let unified = raw.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) fn resolve_rel_target(base_dir: &str, target: &str) -> String {
    let decoded = percent_decode_path(&xml_unescape(target));
    let unified = decoded.replace('\\', "/");
    if let Some(abs) = unified.strip_prefix('/') {
        normalize_zip_path(abs)
    } else if base_dir.is_empty() {
        normalize_zip_path(&unified)
    } else {
        normalize_zip_path(&format!("{base_dir}/{unified}"))
    }
}

pub(super) fn read_entry_bytes_limited<R: Read>(
    reader: R,
    name: &str,
    total_read: &mut u64,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    reader
        .take(MAX_ZIP_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading {name}: {e}"))?;
    let len = buf.len() as u64;
    if len > MAX_ZIP_ENTRY_BYTES {
        return Err(format!(
            "Zip entry {name:?} exceeds safety decompression limit ({MAX_ZIP_ENTRY_BYTES} bytes)"
        ));
    }
    *total_read = total_read.saturating_add(len);
    if *total_read > MAX_ZIP_TOTAL_BYTES {
        return Err(format!(
            "Archive total decompressed size exceeds safety limit ({MAX_ZIP_TOTAL_BYTES} bytes)"
        ));
    }
    Ok(buf)
}

pub(super) fn read_entry_string_limited<R: Read>(
    reader: R,
    name: &str,
    total_read: &mut u64,
) -> Result<String, String> {
    let bytes = read_entry_bytes_limited(reader, name, total_read)?;
    String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 in {name}: {e}"))
}

pub(super) fn read_zip_string_by_norm<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entry_index_by_norm: &HashMap<String, (usize, String)>,
    norm: &str,
    total_read: &mut u64,
) -> Result<Option<String>, String> {
    let Some(&(idx, ref raw_name)) = entry_index_by_norm.get(norm) else {
        return Ok(None);
    };
    let entry = archive
        .by_index(idx)
        .map_err(|e| format!("Failed reading zip entry {idx}: {e}"))?;
    read_entry_string_limited(entry, raw_name, total_read).map(Some)
}

pub(super) fn write_zip_bytes<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    options: SimpleFileOptions,
    bytes: &[u8],
) -> Result<(), String> {
    writer
        .start_file(name, options)
        .map_err(|e| format!("Failed starting {name}: {e}"))?;
    writer
        .write_all(bytes)
        .map_err(|e| format!("Failed writing {name}: {e}"))
}

pub(super) struct PackageRel {
    pub(super) id: String,
    pub(super) rel_type: String,
    pub(super) target: String,
    pub(super) external: bool,
}

pub(super) fn parse_relationships(rels_xml: &str, base_dir: &str) -> Vec<PackageRel> {
    let rel_prefix = detect_xml_prefix(rels_xml, "Relationship")
        .map(|(p, _)| p)
        .unwrap_or("");
    let rel_tag = qname(rel_prefix, "Relationship");
    let mut out = Vec::new();
    for elem in split_elements(rels_xml, &rel_tag) {
        let (Some(id), Some(target)) = (extract_attr(elem, "Id"), extract_attr(elem, "Target"))
        else {
            continue;
        };
        let rel_type = extract_attr(elem, "Type")
            .map(xml_unescape)
            .unwrap_or_default();
        let external =
            extract_attr(elem, "TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external"));
        let resolved = if external {
            target.to_string()
        } else {
            resolve_rel_target(base_dir, target)
        };
        out.push(PackageRel {
            id: id.to_string(),
            rel_type,
            target: resolved,
            external,
        });
    }
    out
}

pub(super) fn parent_dir_of(norm_path: &str) -> &str {
    match norm_path.rfind('/') {
        Some(idx) => &norm_path[..idx],
        None => "",
    }
}

pub(super) fn rels_path_for(norm_path: &str) -> String {
    match norm_path.rfind('/') {
        Some(idx) => format!("{}/_rels/{}.rels", &norm_path[..idx], &norm_path[idx + 1..]),
        None => format!("_rels/{norm_path}.rels"),
    }
}

pub(super) fn parse_workbook_sheet_targets(
    workbook_xml: &str,
    rels: &[PackageRel],
) -> Vec<(String, Option<String>)> {
    let mut rel_targets: HashMap<&str, &str> = HashMap::new();
    for r in rels {
        if !r.external {
            rel_targets.insert(r.id.as_str(), r.target.as_str());
        }
    }

    let wb_prefix = detect_xml_prefix(workbook_xml, "sheet")
        .map(|(p, _)| p)
        .unwrap_or("");
    let sheet_tag = qname(wb_prefix, "sheet");
    let mut sheets = Vec::new();
    for elem in split_elements(workbook_xml, &sheet_tag) {
        if let Some(sheet_name) = extract_attr(elem, "name") {
            let rid = extract_attr(elem, "r:id").or_else(|| extract_prefixed_attr(elem, "id"));
            let target = rid.and_then(|id| rel_targets.get(id).map(|&s| s.to_string()));
            sheets.push((xml_unescape(sheet_name), target));
        }
    }
    sheets
}
