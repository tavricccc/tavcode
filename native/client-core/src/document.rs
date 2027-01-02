//! Readable text and tables from office files and archives. Port of
//! `archived/apps/web/src/lib/documentPreview.ts`.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};

const MAX_ENTRIES: usize = 10_000;
const MAX_UNPACKED: u64 = 12 * 1024 * 1024;
pub const MAX_ROWS: usize = 500;
pub const MAX_COLUMNS: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    pub content: SectionContent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SectionContent {
    Text(String),
    Rows(Vec<Vec<String>>),
}

/// Whether `sections` can read a file with this lowercase extension.
pub fn is_supported(ext: &str) -> bool {
    matches!(
        ext,
        "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "zip" | "docm" | "xlsm" | "pptm"
    )
}

pub fn sections(bytes: &[u8], ext: &str) -> Result<Vec<Section>, String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "檔案損壞或格式不符".to_string())?;
    if archive.len() > MAX_ENTRIES {
        return Err("壓縮檔項目過多".into());
    }
    let mut names: Vec<String> = archive.file_names().filter_map(|name| Some(name.ok()?.into_owned())).collect();
    names.sort_by_key(|name| natural_key(name));
    if ext == "zip" {
        return Ok(vec![Section {
            title: format!("{} 個項目", names.len()),
            content: SectionContent::Text(names.join("\n")),
        }]);
    }

    let mut left = MAX_UNPACKED;
    let mut read = |name: &str| -> Result<String, String> {
        let file = archive.by_name(name).map_err(|e| e.to_string())?;
        let mut raw = String::new();
        // Counts the bytes that really come out: the size in the header can lie.
        let size = file
            .take(left + 1)
            .read_to_string(&mut raw)
            .map_err(|_| "文件格式錯誤".to_string())? as u64;
        left = left.checked_sub(size).ok_or_else(|| "文件解壓後過大".to_string())?;
        Ok(raw)
    };

    const SHARED: &str = "xl/sharedStrings.xml";
    let shared = if names.iter().any(|n| n == SHARED) {
        let raw = read(SHARED)?;
        let doc = parse(&raw)?;
        elements(doc.root(), "si").map(text_of).collect()
    } else {
        Vec::new()
    };
    let parts: Vec<&String> = names.iter().filter(|name| is_part(name)).collect();
    if parts.is_empty() {
        return Err("無法讀取文件內容".into());
    }
    let mut out = Vec::with_capacity(parts.len());
    for (index, name) in parts.into_iter().enumerate() {
        let raw = read(name)?;
        let doc = parse(&raw)?;
        out.push(if name.starts_with("xl/") {
            Section {
                title: format!("工作表 {}", index + 1),
                content: SectionContent::Rows(sheet_rows(&doc, &shared)),
            }
        } else {
            let lines: Vec<String> = elements(doc.root(), "p").map(text_of).collect();
            Section {
                title: if name.starts_with("ppt/") {
                    format!("投影片 {}", index + 1)
                } else {
                    String::new()
                },
                content: SectionContent::Text(lines.join("\n")),
            }
        });
    }
    Ok(out)
}

fn is_part(name: &str) -> bool {
    let numbered = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(".xml"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    matches!(name, "word/document.xml" | "content.xml")
        || numbered("ppt/slides/slide")
        || numbered("xl/worksheets/sheet")
}

/// Sorts `slide10` after `slide2`.
fn natural_key(name: &str) -> (String, u64, String) {
    let start = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let rest = &name[start..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let number = rest[..end].parse().unwrap_or(0);
    (name[..start].to_owned(), number, rest[end..].to_owned())
}

/// Files with a DTD are refused by the parser, so entities cannot expand.
fn parse(raw: &str) -> Result<Document<'_>, String> {
    Document::parse(raw).map_err(|_| "文件格式錯誤".to_string())
}

fn elements<'a, 'i: 'a>(root: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    root.descendants().filter(move |n| n.is_element() && n.tag_name().name() == tag)
}

fn text_of(node: Node) -> String {
    node.descendants().filter(Node::is_text).filter_map(|n| n.text()).collect()
}

fn sheet_rows(doc: &Document, shared: &[String]) -> Vec<Vec<String>> {
    elements(doc.root(), "row")
        .take(MAX_ROWS)
        .map(|row| {
            let mut cells: HashMap<usize, String> = HashMap::new();
            let mut width = 0;
            for cell in elements(row, "c") {
                let column = cell.attribute("r").and_then(column_index).unwrap_or(width);
                if column >= MAX_COLUMNS {
                    continue;
                }
                let value = elements(cell, "v").next().map_or_else(|| text_of(cell), text_of);
                let value = if cell.attribute("t") == Some("s") {
                    value.parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default()
                } else {
                    value
                };
                cells.insert(column, value);
                width = width.max(column + 1);
            }
            (0..width).map(|i| cells.remove(&i).unwrap_or_default()).collect()
        })
        .collect()
}

/// `C7` → 2. None without a column name, or for one no spreadsheet has.
fn column_index(reference: &str) -> Option<usize> {
    let letters = reference.bytes().take_while(u8::is_ascii_uppercase);
    let mut index = 0usize;
    let mut count = 0;
    for letter in letters {
        count += 1;
        if count > 4 {
            return Some(usize::MAX);
        }
        index = index * 26 + (letter - b'A') as usize + 1;
    }
    index.checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_paragraphs_slides_in_order_and_sheet_columns() {
        let word = archive(&[(
            "word/document.xml",
            r#"<w:d xmlns:w="w"><w:p><w:t>甲</w:t><w:t>乙</w:t></w:p><w:p><w:t>丙</w:t></w:p></w:d>"#,
        )]);
        assert_eq!(sections(&word, "docx").unwrap()[0].content, SectionContent::Text("甲乙\n丙".into()));

        let slides = archive(&[
            ("ppt/slides/slide10.xml", r#"<a:d xmlns:a="a"><a:p>ten</a:p></a:d>"#),
            ("ppt/slides/slide2.xml", r#"<a:d xmlns:a="a"><a:p>two</a:p></a:d>"#),
        ]);
        let read = sections(&slides, "pptx").unwrap();
        assert_eq!(read[0].content, SectionContent::Text("two".into()));
        assert_eq!(read[1].title, "投影片 2");

        let sheet = archive(&[
            ("xl/sharedStrings.xml", "<sst><si><t>名稱</t></si></sst>"),
            (
                "xl/worksheets/sheet1.xml",
                r#"<w><row><c r="A1" t="s"><v>0</v></c><c r="C1"><v>3</v></c><c r="ZZZ1"><v>9</v></c></row></w>"#,
            ),
        ]);
        assert_eq!(
            sections(&sheet, "xlsx").unwrap()[0].content,
            SectionContent::Rows(vec![vec!["名稱".into(), String::new(), "3".into()]])
        );
    }

    #[test]
    fn refuses_entities_oversized_and_broken_files() {
        let entities = archive(&[(
            "word/document.xml",
            r#"<!DOCTYPE x [<!ENTITY a "aaaa">]><x><p>&a;</p></x>"#,
        )]);
        assert!(sections(&entities, "docx").is_err());
        let huge = archive(&[("content.xml", &" ".repeat(MAX_UNPACKED as usize + 1))]);
        assert_eq!(sections(&huge, "odt").unwrap_err(), "文件解壓後過大");
        assert!(sections(b"nope", "docx").is_err());
    }
}
