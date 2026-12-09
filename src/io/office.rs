//! Office files written natively (T-18), with no heavy dependency: a small
//! ZIP writer over `flate2`, `.xlsx` (Excel / LibreOffice) and `.ods`
//! spreadsheets with real numbers and total formulas, `.odt` documents
//! with tables, and LibreOffice `.odt` templates filled with `{{chave}}`
//! values from the model (contracts, descriptive memorials, proposals).

use std::fmt::Write as _;
use std::io::Write as _;

use flate2::{Compression, Crc, write::DeflateEncoder};

use crate::domain::schedules::custom::{Cell, ScheduleResult};

/// Largest office file read, inflated, in bytes.
const MAX_INFLATED: u64 = 64 << 20;

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A ZIP archive (deflated entries; `stored` ones kept as they are).
pub fn zip(entries: &[(&str, Vec<u8>, bool)]) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data, stored) in entries {
        let mut crc = Crc::new();
        crc.update(data);
        let packed = if *stored {
            data.clone()
        } else {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(data).map_err(|e| e.to_string())?;
            encoder.finish().map_err(|e| e.to_string())?
        };
        let method: u16 = if *stored { 0 } else { 8 };
        let offset = u32::try_from(out.len()).map_err(|_| "Arquivo grande demais.")?;
        let size = u32::try_from(data.len()).map_err(|_| "Arquivo grande demais.")?;
        let packed_size = u32::try_from(packed.len()).map_err(|_| "Arquivo grande demais.")?;
        let name_len = u16::try_from(name.len()).map_err(|_| "Nome grande demais.")?;
        // Local header.
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0x21, 0]); // time, date (1980-01-01)
        out.extend_from_slice(&crc.sum().to_le_bytes());
        out.extend_from_slice(&packed_size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        // Central directory entry.
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&[0, 0, 0x21, 0]);
        central.extend_from_slice(&crc.sum().to_le_bytes());
        central.extend_from_slice(&packed_size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attributes
        central.extend_from_slice(&[0; 4]); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).map_err(|_| "Arquivos demais.")?;
    let directory_at = u32::try_from(out.len()).map_err(|_| "Arquivo grande demais.")?;
    let directory_len = u32::try_from(central.len()).map_err(|_| "Arquivo grande demais.")?;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&directory_len.to_le_bytes());
    out.extend_from_slice(&directory_at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// `A`, `B`, ..., `Z`, `AA`...
fn column_letter(index: usize) -> String {
    let mut n = index + 1;
    let mut out = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.insert(0, char::from(b'A' + rem as u8));
        n = (n - 1) / 26;
    }
    out
}

/// One spreadsheet row: values and, for total rows, `SUM` formulas.
enum SheetCell {
    Text(String),
    Number(f64),
    Sum { value: f64, from: usize, to: usize },
    Blank,
}

/// The rows of a schedule as a spreadsheet: the header, the rows (and
/// group subtotals) and the grand total with formulas over the rows.
fn sheet_rows(result: &ScheduleResult) -> Vec<(bool, Vec<SheetCell>)> {
    let mut rows: Vec<(bool, Vec<SheetCell>)> = vec![(
        true,
        result
            .headers
            .iter()
            .map(|h| SheetCell::Text(h.clone()))
            .collect(),
    )];
    let first_data = 2; // spreadsheet row of the first data row
    let mut data_rows: Vec<usize> = Vec::new();
    let mut groups = result.groups.iter().peekable();
    for (index, row) in result.rows.iter().enumerate() {
        rows.push((
            false,
            row.iter()
                .map(|cell| match cell {
                    Cell::Number(value) => SheetCell::Number(*value),
                    Cell::Text(text) => SheetCell::Text(text.clone()),
                    Cell::Empty => SheetCell::Blank,
                    Cell::Error(_) => SheetCell::Text("#ERRO".to_owned()),
                })
                .collect(),
        ));
        data_rows.push(rows.len());
        if let Some(group) = groups.peek()
            && group.end == index + 1
        {
            let from = rows.len() - (group.end - group.start) + 1;
            let to = rows.len();
            let cells = group
                .subtotals
                .iter()
                .enumerate()
                .map(|(c, value)| match value {
                    Some(value) => SheetCell::Sum {
                        value: *value,
                        from,
                        to,
                    },
                    None if c == 0 => SheetCell::Text(format!("Subtotal {}", group.name)),
                    None => SheetCell::Blank,
                })
                .collect();
            rows.push((true, cells));
            groups.next();
        }
    }
    if let Some(totals) = &result.totals {
        let last = rows.len();
        let has_groups = !result.groups.is_empty();
        let cells = totals
            .iter()
            .enumerate()
            .map(|(c, value)| match value {
                // With subtotals in between, the total adds the data rows only.
                Some(value) if !has_groups => SheetCell::Sum {
                    value: *value,
                    from: first_data,
                    to: last,
                },
                Some(value) => SheetCell::Number(*value),
                None if c == 0 => SheetCell::Text("Total".to_owned()),
                None => SheetCell::Blank,
            })
            .collect();
        rows.push((true, cells));
    }
    let _ = data_rows;
    rows
}

/// The schedule as an `.xlsx` workbook (numbers as numbers, totals as
/// `SUM` formulas, the header in bold).
pub fn schedule_xlsx(result: &ScheduleResult) -> Result<Vec<u8>, String> {
    let mut sheet = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    for (r, (bold, cells)) in sheet_rows(result).iter().enumerate() {
        let row = r + 1;
        let _ = write!(sheet, "<row r=\"{row}\">");
        for (c, cell) in cells.iter().enumerate() {
            let reference = format!("{}{row}", column_letter(c));
            let style = if *bold { " s=\"1\"" } else { "" };
            match cell {
                SheetCell::Text(text) => {
                    let _ = write!(
                        sheet,
                        "<c r=\"{reference}\" t=\"inlineStr\"{style}><is><t>{}</t></is></c>",
                        xml(text)
                    );
                }
                SheetCell::Number(value) => {
                    let _ = write!(sheet, "<c r=\"{reference}\"{style}><v>{value}</v></c>");
                }
                SheetCell::Sum { value, from, to } => {
                    let column = column_letter(c);
                    let _ = write!(
                        sheet,
                        "<c r=\"{reference}\"{style}><f>SUM({column}{from}:{column}{to})</f><v>{value}</v></c>"
                    );
                }
                SheetCell::Blank => {}
            }
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    let name = xml(&result
        .title
        .chars()
        .take(31)
        .collect::<String>()
        .replace(['/', '\\', '?', '*', '[', ']', ':'], " "));
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
        if name.trim().is_empty() {
            "Tabela".to_owned()
        } else {
            name
        }
    );
    let entries: Vec<(&str, Vec<u8>, bool)> = vec![
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>".as_bytes().to_vec(), false),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".as_bytes().to_vec(), false),
        ("xl/workbook.xml", workbook.into_bytes(), false),
        ("xl/_rels/workbook.xml.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>".as_bytes().to_vec(), false),
        ("xl/styles.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf fontId=\"0\"/><xf fontId=\"1\" applyFont=\"1\"/></cellXfs></styleSheet>".as_bytes().to_vec(), false),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes(), false),
    ];
    zip(&entries)
}

const ODF_MANIFEST_SPREADSHEET: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>";

/// The schedule as an `.ods` spreadsheet (LibreOffice).
pub fn schedule_ods(result: &ScheduleResult) -> Result<Vec<u8>, String> {
    let mut content = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:of=\"urn:oasis:names:tc:opendocument:xmlns:of:1.2\" office:version=\"1.2\"><office:body><office:spreadsheet>",
    );
    let _ = write!(
        content,
        "<table:table table:name=\"{}\">",
        xml(&result.title)
    );
    for (_, cells) in sheet_rows(result) {
        content.push_str("<table:table-row>");
        for (c, cell) in cells.iter().enumerate() {
            match cell {
                SheetCell::Text(text) => {
                    let _ = write!(
                        content,
                        "<table:table-cell office:value-type=\"string\"><text:p>{}</text:p></table:table-cell>",
                        xml(text)
                    );
                }
                SheetCell::Number(value) => {
                    let _ = write!(
                        content,
                        "<table:table-cell office:value-type=\"float\" office:value=\"{value}\"><text:p>{}</text:p></table:table-cell>",
                        format!("{value:.2}").replace('.', ",")
                    );
                }
                SheetCell::Sum { value, from, to } => {
                    let column = column_letter(c);
                    let _ = write!(
                        content,
                        "<table:table-cell table:formula=\"of:=SUM([.{column}{from}:.{column}{to}])\" office:value-type=\"float\" office:value=\"{value}\"><text:p>{}</text:p></table:table-cell>",
                        format!("{value:.2}").replace('.', ",")
                    );
                }
                SheetCell::Blank => content.push_str("<table:table-cell/>"),
            }
        }
        content.push_str("</table:table-row>");
    }
    content.push_str("</table:table></office:spreadsheet></office:body></office:document-content>");
    zip(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
            true,
        ),
        (
            "META-INF/manifest.xml",
            ODF_MANIFEST_SPREADSHEET.as_bytes().to_vec(),
            false,
        ),
        ("content.xml", content.into_bytes(), false),
    ])
}

/// A text document: a title, paragraphs and schedules as tables (`.odt`).
pub fn odt_document(
    title: &str,
    paragraphs: &[String],
    tables: &[ScheduleResult],
) -> Result<Vec<u8>, String> {
    let mut content = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" office:version=\"1.2\"><office:body><office:text>",
    );
    let _ = write!(
        content,
        "<text:h text:outline-level=\"1\">{}</text:h>",
        xml(title)
    );
    for paragraph in paragraphs {
        let _ = write!(content, "<text:p>{}</text:p>", xml(paragraph));
    }
    for (index, result) in tables.iter().enumerate() {
        let table = result.as_table();
        let _ = write!(
            content,
            "<text:h text:outline-level=\"2\">{}</text:h>",
            xml(&table.title)
        );
        let _ = write!(
            content,
            "<table:table table:name=\"Tabela{}\"><table:table-column table:number-columns-repeated=\"{}\"/>",
            index + 1,
            table.headers.len().max(1)
        );
        let mut lines = vec![table.headers.clone()];
        lines.extend(table.rows.iter().cloned());
        if let Some(footer) = &table.footer {
            lines.push(footer.clone());
        }
        for line in lines {
            content.push_str("<table:table-row>");
            for cell in line {
                let _ = write!(
                    content,
                    "<table:table-cell><text:p>{}</text:p></table:table-cell>",
                    xml(&cell)
                );
            }
            content.push_str("</table:table-row>");
        }
        content.push_str("</table:table>");
    }
    content.push_str("</office:text></office:body></office:document-content>");
    let manifest = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>";
    zip(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.text".to_vec(),
            true,
        ),
        ("META-INF/manifest.xml", manifest.as_bytes().to_vec(), false),
        ("content.xml", content.into_bytes(), false),
    ])
}

/// Fills a LibreOffice `.odt` template: every `{{chave}}` in its text
/// (content and styles: headers, footers) becomes the value of `chave`.
/// Returns the new document and the keys left without a value.
pub fn fill_odt_template(
    template: &[u8],
    values: &[(String, String)],
) -> Result<(Vec<u8>, Vec<String>), String> {
    let entries = super::container::unzip(template, MAX_INFLATED)
        .map_err(|_| "O modelo .odt está corrompido ou não é um documento ODF.".to_owned())?;
    if !entries.iter().any(|(name, _)| name == "content.xml") {
        return Err("O modelo não é um documento .odt (falta content.xml).".to_owned());
    }
    let mut missing: Vec<String> = Vec::new();
    let mut out: Vec<(String, Vec<u8>, bool)> = Vec::new();
    for (name, data) in entries {
        if name == "content.xml" || name == "styles.xml" {
            let text =
                String::from_utf8(data).map_err(|_| "O modelo tem texto inválido.".to_owned())?;
            let mut filled = String::with_capacity(text.len());
            let mut rest = text.as_str();
            while let Some(start) = rest.find("{{") {
                filled.push_str(&rest[..start]);
                let after = &rest[start + 2..];
                let Some(end) = after.find("}}") else {
                    filled.push_str(&rest[start..]);
                    rest = "";
                    break;
                };
                let raw_key = &after[..end];
                // A stray literal `{{` must not swallow XML tags or a later `{{key}}`.
                if raw_key.contains('<') || raw_key.contains('>') || raw_key.contains("{{") {
                    filled.push_str("{{");
                    rest = after;
                    continue;
                }
                let key = raw_key.trim();
                match values.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                    Some((_, value)) => filled.push_str(&xml(value)),
                    None => {
                        if !missing.iter().any(|m| m == key) {
                            missing.push(key.to_owned());
                        }
                        filled.push_str(&rest[start..start + 2 + end + 2]);
                    }
                }
                rest = &after[end + 2..];
            }
            filled.push_str(rest);
            out.push((name, filled.into_bytes(), false));
        } else {
            let stored = name == "mimetype" || (data.is_empty() && name.ends_with('/'));
            out.push((name, data, stored));
        }
    }
    // The mimetype goes first, stored, as ODF asks.
    out.sort_by_key(|(name, _, _)| name != "mimetype");
    let borrowed: Vec<(&str, Vec<u8>, bool)> = out
        .iter()
        .map(|(name, data, stored)| (name.as_str(), data.clone(), *stored))
        .collect();
    Ok((zip(&borrowed)?, missing))
}

/// Builds a multi-worksheet `.xlsx` workbook from `(sheet_name, rows)` tuples
/// (first row of each sheet is styled bold as the header).
pub fn multi_sheet_xlsx(sheets: &[(&str, Vec<Vec<String>>)]) -> Result<Vec<u8>, String> {
    if sheets.is_empty() {
        return Err("Nenhuma aba informada para a planilha .xlsx.".to_owned());
    }
    let mut content_types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    let mut wb_sheets = String::new();
    let mut wb_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut owned_entries: Vec<(String, Vec<u8>)> = Vec::new();

    for (idx, (title, rows)) in sheets.iter().enumerate() {
        let sheet_no = idx + 1;
        let rid = format!("rId{sheet_no}");
        let clean_name = xml(&title
            .chars()
            .take(31)
            .collect::<String>()
            .replace(['/', '\\', '?', '*', '[', ']', ':'], " "));
        let sheet_name = if clean_name.trim().is_empty() {
            format!("Aba{sheet_no}")
        } else {
            clean_name
        };
        let _ = write!(
            content_types,
            "<Override PartName=\"/xl/worksheets/sheet{sheet_no}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
        let _ = write!(
            wb_sheets,
            "<sheet name=\"{sheet_name}\" sheetId=\"{sheet_no}\" r:id=\"{rid}\"/>"
        );
        let _ = write!(
            wb_rels,
            "<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{sheet_no}.xml\"/>"
        );

        let mut sheet_xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
        );
        for (r, row) in rows.iter().enumerate() {
            let row_no = r + 1;
            let style = if r == 0 { " s=\"1\"" } else { "" };
            let _ = write!(sheet_xml, "<row r=\"{row_no}\">");
            for (c, val) in row.iter().enumerate() {
                if val.is_empty() {
                    continue;
                }
                let cell_ref = format!("{}{row_no}", column_letter(c));
                if r > 0
                    && let Ok(num) = val.parse::<f64>()
                    && num.is_finite()
                {
                    let _ = write!(sheet_xml, "<c r=\"{cell_ref}\"><v>{num}</v></c>");
                } else {
                    let _ = write!(
                        sheet_xml,
                        "<c r=\"{cell_ref}\" t=\"inlineStr\"{style}><is><t>{}</t></is></c>",
                        xml(val)
                    );
                }
            }
            sheet_xml.push_str("</row>");
        }
        sheet_xml.push_str("</sheetData></worksheet>");
        owned_entries.push((
            format!("xl/worksheets/sheet{sheet_no}.xml"),
            sheet_xml.into_bytes(),
        ));
    }

    let styles_rid = format!("rId{}", sheets.len() + 1);
    let _ = write!(
        wb_rels,
        "<Relationship Id=\"{styles_rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>"
    );
    content_types.push_str("</Types>");
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{wb_sheets}</sheets></workbook>"
    );

    let mut entries: Vec<(&str, Vec<u8>, bool)> = vec![
        ("[Content_Types].xml", content_types.into_bytes(), false),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
                .as_bytes()
                .to_vec(),
            false,
        ),
        ("xl/workbook.xml", workbook.into_bytes(), false),
        ("xl/_rels/workbook.xml.rels", wb_rels.into_bytes(), false),
        (
            "xl/styles.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf fontId=\"0\"/><xf fontId=\"1\" applyFont=\"1\"/></cellXfs></styleSheet>"
                .as_bytes()
                .to_vec(),
            false,
        ),
    ];
    for (name, data) in &owned_entries {
        entries.push((name.as_str(), data.clone(), false));
    }
    zip(&entries)
}

/// Exports a multi-worksheet **COBie 2.4** Excel workbook (`.xlsx`) containing
/// `Facility`, `Floor`, `Space`, `Type`, `Component`, and `Attribute` sheets
/// with GUIDs, classification codes, custom parameters, and constructive
/// fire/thermal/acoustic performance tags (Phase 5.3).
pub fn cobie_xlsx(project: &crate::domain::model::Project) -> Result<Vec<u8>, String> {
    use crate::domain::classification::ClassificationSystem;
    use crate::domain::element::Element;
    use crate::domain::guid::Guid;
    use std::collections::BTreeSet;

    let project_name = if project.name.trim().is_empty() {
        "Edificação Trazo"
    } else {
        project.name.trim()
    };
    let active_floor_name = project.active_floor().map_or("Térreo", |f| f.name.as_str());

    // 1. Facility
    let facility_rows = vec![
        vec![
            "Name".to_owned(),
            "Category".to_owned(),
            "ProjectName".to_owned(),
            "SiteName".to_owned(),
            "LinearUnits".to_owned(),
            "AreaUnits".to_owned(),
            "VolumeUnits".to_owned(),
            "CurrencyUnit".to_owned(),
            "ExternalSystem".to_owned(),
            "ExternalObject".to_owned(),
            "ExternalIdentifier".to_owned(),
        ],
        vec![
            project_name.to_owned(),
            "Building".to_owned(),
            project_name.to_owned(),
            project.sheet.title_block.address.clone(),
            "meters".to_owned(),
            "square meters".to_owned(),
            "cubic meters".to_owned(),
            "BRL".to_owned(),
            "Trazo".to_owned(),
            "IfcBuilding".to_owned(),
            project.guids.project.to_ifc_global_id(),
        ],
    ];

    // 2. Floor
    let mut floor_rows = vec![vec![
        "Name".to_owned(),
        "Category".to_owned(),
        "Elevation".to_owned(),
        "Height".to_owned(),
        "ExternalSystem".to_owned(),
        "ExternalObject".to_owned(),
        "ExternalIdentifier".to_owned(),
    ]];
    if project.floors.levels.is_empty() {
        floor_rows.push(vec![
            active_floor_name.to_owned(),
            "Floor".to_owned(),
            "0.0".to_owned(),
            format!("{:.2}", project.wall_height),
            "Trazo".to_owned(),
            "IfcBuildingStorey".to_owned(),
            project.guids.project.to_ifc_global_id(),
        ]);
    } else {
        for fl in &project.floors.levels {
            let fl_guid = project
                .guids
                .element_guid(fl.id)
                .map(Guid::to_ifc_global_id)
                .unwrap_or_else(|| format!("FLOOR-{}", fl.id));
            floor_rows.push(vec![
                fl.name.clone(),
                "Floor".to_owned(),
                format!("{:.3}", fl.elevation_m),
                format!("{:.2}", fl.ceiling_height_m),
                "Trazo".to_owned(),
                "IfcBuildingStorey".to_owned(),
                fl_guid,
            ]);
        }
    }

    // 3. Space
    let mut space_rows = vec![vec![
        "Name".to_owned(),
        "Category".to_owned(),
        "FloorName".to_owned(),
        "Description".to_owned(),
        "GrossArea".to_owned(),
        "NetArea".to_owned(),
        "UsableHeight".to_owned(),
        "ExternalSystem".to_owned(),
        "ExternalObject".to_owned(),
        "ExternalIdentifier".to_owned(),
    ]];
    for r in &project.rooms {
        let el = Element::Room(r.id);
        let cls = project
            .element_classification(el, ClassificationSystem::Cobie24)
            .or_else(|| project.element_classification(el, project.classification.active_system))
            .map(|a| format!("{} : {}", a.code, a.title))
            .unwrap_or_else(|| "COBie.Space".to_owned());
        let gid = project
            .guids
            .element_guid(r.id)
            .map(Guid::to_ifc_global_id)
            .unwrap_or_default();
        let area = project.room_area(r).unwrap_or(0.0);
        space_rows.push(vec![
            r.display_name().to_owned(),
            cls,
            active_floor_name.to_owned(),
            r.display_name().to_owned(),
            format!("{area:.2}"),
            format!("{area:.2}"),
            format!("{:.2}", project.wall_height),
            "Trazo".to_owned(),
            "IfcSpace".to_owned(),
            gid,
        ]);
    }

    // 4. Type
    let mut type_rows = vec![vec![
        "Name".to_owned(),
        "Category".to_owned(),
        "AssetType".to_owned(),
        "FireRating".to_owned(),
        "ThermalTransmittanceU".to_owned(),
        "AcousticRatingDb".to_owned(),
        "ExternalSystem".to_owned(),
    ]];
    let mut seen_types: BTreeSet<String> = BTreeSet::new();
    for el in project.classifiable_elements() {
        let Some(tk) = project.element_type_key(el) else {
            continue;
        };
        if !seen_types.insert(tk.clone()) {
            continue;
        }
        let cls = project
            .element_classification(el, ClassificationSystem::Cobie24)
            .or_else(|| project.element_classification(el, project.classification.active_system))
            .map(|a| format!("{} : {}", a.code, a.title))
            .unwrap_or_else(|| project.element_style_category(el).label().to_owned());
        let perf = project.element_performance(el);
        type_rows.push(vec![
            tk,
            cls,
            "Fixed".to_owned(),
            perf.map(|p| p.fire_rating.clone()).unwrap_or_default(),
            perf.and_then(|p| p.thermal_u_w_m2k)
                .map(|v| format!("{v:.2}"))
                .unwrap_or_default(),
            perf.and_then(|p| p.acoustic_db)
                .map(|v| format!("{v:.0}"))
                .unwrap_or_default(),
            "Trazo".to_owned(),
        ]);
    }

    // 5. Component & 6. Attribute
    let mut component_rows = vec![vec![
        "Name".to_owned(),
        "TypeName".to_owned(),
        "Space".to_owned(),
        "Description".to_owned(),
        "ExternalSystem".to_owned(),
        "ExternalObject".to_owned(),
        "ExternalIdentifier".to_owned(),
        "TagNumber".to_owned(),
    ]];
    let mut attribute_rows = vec![vec![
        "Name".to_owned(),
        "Category".to_owned(),
        "SheetName".to_owned(),
        "RowName".to_owned(),
        "Value".to_owned(),
        "Unit".to_owned(),
        "ExternalSystem".to_owned(),
    ]];

    for el in project.classifiable_elements() {
        if matches!(el, Element::Room(_) | Element::Terrain(_)) {
            continue;
        }
        let row_name = project.element_display_label(el);
        let type_name = project
            .element_type_key(el)
            .unwrap_or_else(|| project.element_style_category(el).label().to_owned());
        let space = match el {
            Element::Fixture(id) => project
                .fixtures
                .iter()
                .find(|f| f.id == id)
                .and_then(|f| project.room_for_fixture(f))
                .map_or(active_floor_name, |rm| rm.display_name()),
            _ => active_floor_name,
        };
        let ifc_obj = match el {
            Element::Wall(_) => "IfcWall",
            Element::Opening(_) => "IfcOpeningElement",
            Element::Fixture(_) => "IfcFurnishingElement",
            Element::Run(_) => "IfcDistributionFlowElement",
            _ => "IfcBuildingElement",
        };
        let gid = project
            .guids
            .element_guid(el.id())
            .map(Guid::to_ifc_global_id)
            .unwrap_or_default();
        component_rows.push(vec![
            row_name.clone(),
            type_name,
            space.to_owned(),
            project.element_style_category(el).label().to_owned(),
            "Trazo".to_owned(),
            ifc_obj.to_owned(),
            gid,
            format!("E-{}", el.id()),
        ]);

        // Performance attributes
        if let Some(perf) = project.element_performance(el) {
            if !perf.fire_rating.trim().is_empty() {
                attribute_rows.push(vec![
                    "FireRating".to_owned(),
                    "Performance".to_owned(),
                    "Component".to_owned(),
                    row_name.clone(),
                    perf.fire_rating.clone(),
                    String::new(),
                    "Trazo".to_owned(),
                ]);
            }
            if let Some(u) = perf.thermal_u_w_m2k {
                attribute_rows.push(vec![
                    "ThermalTransmittanceU".to_owned(),
                    "Performance".to_owned(),
                    "Component".to_owned(),
                    row_name.clone(),
                    format!("{u:.2}"),
                    "W/(m2.K)".to_owned(),
                    "Trazo".to_owned(),
                ]);
            }
            if let Some(db) = perf.acoustic_db {
                attribute_rows.push(vec![
                    "AcousticRating".to_owned(),
                    "Performance".to_owned(),
                    "Component".to_owned(),
                    row_name.clone(),
                    format!("{db:.0}"),
                    "dB".to_owned(),
                    "Trazo".to_owned(),
                ]);
            }
        }
        // Custom / formula parameters
        for (def, val) in project.custom_parameters_of(el) {
            if let Some(val) = val {
                let text = val.as_text();
                if !text.trim().is_empty() {
                    attribute_rows.push(vec![
                        def.name.clone(),
                        "Parameter".to_owned(),
                        "Component".to_owned(),
                        row_name.clone(),
                        text,
                        def.kind.label().to_owned(),
                        "Trazo".to_owned(),
                    ]);
                }
            }
        }
    }

    let sheets: [(&str, Vec<Vec<String>>); 6] = [
        ("Facility", facility_rows),
        ("Floor", floor_rows),
        ("Space", space_rows),
        ("Type", type_rows),
        ("Component", component_rows),
        ("Attribute", attribute_rows),
    ];
    multi_sheet_xlsx(&sheets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::schedules::custom::Group;

    fn result() -> ScheduleResult {
        ScheduleResult {
            title: "Pintura".to_owned(),
            headers: vec!["Ambiente".to_owned(), "Área".to_owned()],
            numeric: vec![false, true],
            rows: vec![
                vec![Cell::Text("Sala".to_owned()), Cell::Number(12.0)],
                vec![Cell::Text("Quarto".to_owned()), Cell::Number(6.5)],
            ],
            elements: Vec::new(),
            groups: Vec::<Group>::new(),
            totals: Some(vec![None, Some(18.5)]),
        }
    }

    #[test]
    fn spreadsheets_hold_numbers_and_total_formulas_inside_a_valid_zip() {
        let xlsx = schedule_xlsx(&result()).unwrap();
        let files = crate::io::container::unzip(&xlsx, 1 << 20).unwrap();
        let sheet = files
            .iter()
            .find(|(name, _)| name == "xl/worksheets/sheet1.xml")
            .map(|(_, data)| String::from_utf8(data.clone()).unwrap())
            .unwrap();
        assert!(sheet.contains("<c r=\"B2\"><v>12</v></c>"), "{sheet}");
        assert!(sheet.contains("<f>SUM(B2:B3)</f><v>18.5</v>"), "{sheet}");
        assert!(sheet.contains("t=\"inlineStr\" s=\"1\"><is><t>Ambiente</t>"));
        assert_eq!(column_letter(0), "A");
        assert_eq!(column_letter(26), "AA");

        let ods = schedule_ods(&result()).unwrap();
        assert_eq!(&ods[30..38], b"mimetype");
        let files = crate::io::container::unzip(&ods, 1 << 20).unwrap();
        let content = String::from_utf8(
            files
                .iter()
                .find(|(n, _)| n == "content.xml")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        assert!(content.contains("office:value=\"6.5\""));
        assert!(content.contains("of:=SUM([.B2:.B3])"));
    }

    #[test]
    fn odt_templates_fill_their_keys_and_report_the_missing_ones() {
        let template = odt_document(
            "Contrato",
            &["Obra: {{obra}} · Cliente: {{cliente}} · {{desconhecida}}".to_owned()],
            &[result()],
        )
        .unwrap();
        let (filled, missing) = fill_odt_template(
            &template,
            &[
                ("obra".to_owned(), "Casa & quintal".to_owned()),
                ("cliente".to_owned(), "Maria".to_owned()),
            ],
        )
        .unwrap();
        assert_eq!(missing, vec!["desconhecida".to_owned()]);
        let files = crate::io::container::unzip(&filled, 1 << 20).unwrap();
        assert_eq!(files[0].0, "mimetype");
        let content = String::from_utf8(
            files
                .iter()
                .find(|(n, _)| n == "content.xml")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        assert!(content.contains("Obra: Casa &amp; quintal · Cliente: Maria"));
        assert!(content.contains("<table:table-cell><text:p>Quarto</text:p>"));
        assert!(fill_odt_template(b"not a zip", &[]).is_err());
    }

    #[test]
    fn odt_template_handles_more_than_64_entries_and_stray_braces() {
        let mut owned: Vec<(String, Vec<u8>, bool)> = vec![
            (
                "mimetype".to_owned(),
                b"application/vnd.oasis.opendocument.text".to_vec(),
                true,
            ),
            (
                "content.xml".to_owned(),
                b"<text:p>Nota {{ solta</text:p><text:p>Obra: {{obra}}</text:p>".to_vec(),
                false,
            ),
            ("Pictures/".to_owned(), Vec::new(), true),
        ];
        for i in 0..70 {
            owned.push((format!("Pictures/img-{i}.bin"), vec![i as u8; 4], false));
        }
        let borrowed: Vec<(&str, Vec<u8>, bool)> = owned
            .iter()
            .map(|(n, d, s)| (n.as_str(), d.clone(), *s))
            .collect();
        let template = zip(&borrowed).unwrap();
        let (filled, missing) =
            fill_odt_template(&template, &[("obra".to_owned(), "Residência".to_owned())]).unwrap();
        assert!(missing.is_empty(), "unexpected missing keys: {missing:?}");
        let entries = crate::io::container::unzip(&filled, 1 << 20).unwrap();
        assert_eq!(entries.len(), 73);
        let content = String::from_utf8(
            entries
                .into_iter()
                .find(|(n, _)| n == "content.xml")
                .unwrap()
                .1,
        )
        .unwrap();
        assert!(content.contains("Nota {{ solta"));
        assert!(content.contains("Obra: Residência"));
    }

    #[test]
    fn cobie_xlsx_exports_all_six_worksheets_and_performance_attributes() {
        use crate::domain::classification::{ClassificationTarget, PerformanceSpec};
        use crate::domain::element::Element;
        use crate::domain::samples::SampleProject;

        let mut p = SampleProject::CasaTerrea.build();
        p.ensure_all_guids();
        let wall_key = p.element_type_key(Element::Wall(p.walls[0].id)).unwrap();
        p.classification.set_performance(
            ClassificationTarget::Type { type_key: wall_key },
            PerformanceSpec {
                fire_rating: "TRRF 90 min".to_owned(),
                thermal_u_w_m2k: Some(1.95),
                acoustic_db: Some(46.0),
                notes: "NBR 15575".to_owned(),
            },
        );

        let bytes = cobie_xlsx(&p).unwrap();
        let entries = crate::io::container::unzip(&bytes, 2 << 20).unwrap();
        let wb = String::from_utf8(
            entries
                .iter()
                .find(|(n, _)| n == "xl/workbook.xml")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        for name in [
            "Facility",
            "Floor",
            "Space",
            "Type",
            "Component",
            "Attribute",
        ] {
            assert!(
                wb.contains(&format!("name=\"{name}\"")),
                "missing sheet {name}"
            );
        }
        let attr_sheet = String::from_utf8(
            entries
                .iter()
                .find(|(n, _)| n == "xl/worksheets/sheet6.xml")
                .unwrap()
                .1
                .clone(),
        )
        .unwrap();
        assert!(attr_sheet.contains("TRRF 90 min"));
        assert!(attr_sheet.contains("ThermalTransmittanceU"));
        assert!(attr_sheet.contains("AcousticRating"));
    }
}
