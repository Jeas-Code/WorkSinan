use super::zip::{read_zip_entries, read_zip_entry_prefix, unescape_xml, ZipEntry};

const MAX_XLSX_SHEETS: usize = 64;
const MAX_SHARED_STRINGS_XML_BYTES: usize = 24 * 1024 * 1024;
const MAX_SHEET_XML_BYTES: usize = 8 * 1024 * 1024;
const MAX_XLSX_OUTPUT_BYTES: usize = 450_000;

fn collect_shared_strings(xml: &str) -> Vec<String> {
    let mut items = Vec::new();
    // <si> 之间可能有多段 <t>（富文本），按 <si> 分组拼接
    for si in xml.split("<si").skip(1) {
        let body = si.split("</si>").next().unwrap_or("");
        let mut text = String::new();
        for part in body.split("<t").skip(1) {
            let value = part
                .split_once('>')
                .map(|(_, rest)| rest)
                .unwrap_or("")
                .split("</t>")
                .next()
                .unwrap_or("");
            text.push_str(value);
        }
        items.push(unescape_xml(&text));
    }
    items
}

fn column_index(reference: &str) -> usize {
    let mut index = 0usize;
    for ch in reference.chars() {
        if ch.is_ascii_alphabetic() {
            index = index
                .saturating_mul(26)
                .saturating_add(ch.to_ascii_uppercase() as usize - 'A' as usize + 1);
        } else {
            break;
        }
    }
    index.saturating_sub(1)
}

fn sheet_rows(xml: &str, shared: &[String], gaps: &mut Vec<String>) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for row_xml in xml.split("<row").skip(1) {
        // 先看行标签本身：<row .../> 是空行，不能把后面行当成自己的内容
        let Some(row_open_end) = row_xml.find('>') else {
            continue;
        };
        if row_xml[..row_open_end].ends_with('/') {
            continue;
        }
        let Some(row_end) = row_xml.find("</row>") else {
            continue;
        };
        let body = &row_xml[row_open_end + 1..row_end];
        let number = row_xml[..row_open_end]
            .split_once("r=\"")
            .and_then(|(_, n)| n.split('"').next())
            .and_then(|n| n.parse::<usize>().ok());
        let mut row: Vec<String> = Vec::new();
        for cell in body.split("<c ").skip(1) {
            let Some(open_end) = cell.find('>') else {
                continue;
            };
            let open = &cell[..open_end];
            // <c r="B1"/> 是空单元格，不能把下一个单元格的内容当成自己的
            let self_closing = open.ends_with('/');
            let inner = if self_closing {
                ""
            } else {
                &cell[open_end + 1..]
            };
            let reference = open
                .split("r=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("");
            let cell_type = open
                .split("t=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("");
            let value = if self_closing {
                String::new()
            } else if cell_type == "inlineStr" {
                let mut text = String::new();
                for part in inner.split("<t").skip(1) {
                    let chunk = part
                        .split_once('>')
                        .map(|(_, rest)| rest)
                        .unwrap_or("")
                        .split("</t>")
                        .next()
                        .unwrap_or("");
                    text.push_str(chunk);
                }
                unescape_xml(&text)
            } else {
                let raw = inner
                    .split("<v>")
                    .nth(1)
                    .and_then(|rest| rest.split("</v>").next())
                    .unwrap_or("");
                if cell_type == "s" {
                    raw.trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| shared.get(index).cloned())
                        .unwrap_or_default()
                } else {
                    unescape_xml(raw)
                }
            };
            let mut value = value;
            if let Some((_, f)) = inner
                .split_once("<f")
                .filter(|(_, f)| f.starts_with(['>', ' ', '/']))
            {
                let formula = f
                    .split_once('>')
                    .and_then(|(_, v)| v.split_once("</f>"))
                    .map(|(expr, _)| unescape_xml(expr))
                    .unwrap_or_default();
                if formula.is_empty() || value.is_empty() || formula.contains(['!', '[']) {
                    gaps.push(format!("{reference} 公式或缓存值缺失或跨表"));
                }
                value.push_str(&format!(" 〔公式 {reference}={formula}〕"));
            }
            let column = column_index(reference);
            if column >= 256 {
                gaps.push(format!("超出列范围 {reference}"));
                continue;
            }
            while row.len() < column {
                row.push(String::new());
            }
            if column < row.len() {
                gaps.push(format!("异常列顺序 {reference}"));
                continue;
            }
            row.push(value);
        }
        if row.iter().any(|cell| !cell.trim().is_empty()) {
            row.insert(
                0,
                number.map(|n| n.to_string()).unwrap_or_else(|| "?".into()),
            );
            rows.push(row);
            if rows.len() >= 4096 {
                gaps.push("达到 4096 行上限".into());
                break;
            }
        }
    }
    rows
}

fn rows_to_markdown(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let cols = rows.iter().map(|row| row.len()).max().unwrap_or(0).min(257);
    if cols == 0 {
        return String::new();
    }
    let render = |row: &Vec<String>| {
        let cells: Vec<String> = (0..cols)
            .map(|index| {
                row.get(index)
                    .cloned()
                    .unwrap_or_default()
                    .replace('|', "\\|")
                    .replace('\n', " ")
            })
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut out = String::new();
    out.push_str(&render(&rows[0]));
    out.push('\n');
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in rows.iter().skip(1) {
        out.push_str(&render(row));
        out.push('\n');
    }
    out
}

pub(super) fn xlsx_to_markdown(bytes: &[u8]) -> Result<String, String> {
    let entries = read_zip_entries(bytes)?;
    let shared = entries
        .iter()
        .find(|entry| entry.name == "xl/sharedStrings.xml")
        .map(|entry| read_zip_entry_prefix(bytes, entry, MAX_SHARED_STRINGS_XML_BYTES))
        .transpose()?
        .map(|data| collect_shared_strings(&String::from_utf8_lossy(&data)))
        .unwrap_or_default();

    let mut sheets: Vec<&ZipEntry> = entries
        .iter()
        .filter(|entry| {
            entry.name.starts_with("xl/worksheets/sheet") && entry.name.ends_with(".xml")
        })
        .collect();
    if sheets.is_empty() {
        return Err("找不到工作表，可能不是 Excel 文档".to_string());
    }
    sheets.sort_by_key(|entry| {
        entry
            .name
            .trim_start_matches("xl/worksheets/sheet")
            .trim_end_matches(".xml")
            .parse::<usize>()
            .unwrap_or(0)
    });

    // 工作表名在 workbook.xml 里，顺序一般与 sheetN.xml 对应
    let names: Vec<String> = entries
        .iter()
        .find(|entry| entry.name == "xl/workbook.xml")
        .map(|entry| read_zip_entry_prefix(bytes, entry, MAX_SHEET_XML_BYTES))
        .transpose()?
        .map(|data| {
            String::from_utf8_lossy(&data)
                .split("<sheet ")
                .skip(1)
                .filter_map(|part| {
                    part.split("name=\"")
                        .nth(1)
                        .and_then(|rest| rest.split('"').next())
                        .map(unescape_xml)
                })
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();

    let total_sheets = sheets.len();
    let mut truncated_notice = total_sheets > MAX_XLSX_SHEETS
        || entries.iter().any(|e| {
            e.name == "xl/sharedStrings.xml" && e.uncompressed_size > MAX_SHARED_STRINGS_XML_BYTES
        });
    let mut out = String::new();
    for (index, entry) in sheets.iter().take(MAX_XLSX_SHEETS).enumerate() {
        let xml = read_zip_entry_prefix(bytes, entry, MAX_SHEET_XML_BYTES)?;
        let mut gaps = Vec::new();
        if entry.uncompressed_size > MAX_SHEET_XML_BYTES {
            gaps.push("工作表 XML 未读取完整".into());
        }
        let rows = sheet_rows(&String::from_utf8_lossy(&xml), &shared, &mut gaps);
        if !gaps.is_empty() {
            out.push_str(&format!(
                "> 未完整读取 {}：{}\n",
                entry.name,
                gaps.iter().take(6).cloned().collect::<Vec<_>>().join("、")
            ));
        }
        let table = rows_to_markdown(&rows);
        if table.trim().is_empty() {
            continue;
        }
        {
            let name = names
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("工作表 {}", index + 1));
            out.push_str(&format!("## {name}（首列为原行号，后续从 A 列起）\n\n"));
        }
        out.push_str(&table);
        out.push('\n');
        if out.len() >= MAX_XLSX_OUTPUT_BYTES {
            truncated_notice = true;
            break;
        }
    }
    if out.trim().is_empty() {
        return Err("工作表里没有可提取的内容".to_string());
    }
    if truncated_notice {
        out.push_str("> 工作表数量或内容较大，已仅提取前部分内容。\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::xlsx_to_markdown;
    use crate::import::zip::stored_zip;

    #[test]
    fn tracks_row_401_column_y_sheet_21_and_formula_gaps() {
        let mut xml = String::from("<sheetData>");
        for i in 1..=400 {
            xml.push_str(&format!(r#"<row r="{i}"><c r="A{i}"><v>1</v></c></row>"#))
        }
        xml.push_str(r#"<row r="401"><c r="Y401"><v>1200000</v></c><c r="Z401"><f>Y401-A401</f><v>999</v></c><c r="AA401"><f>Y401</f></c></row></sheetData>"#);
        let names: Vec<_> = (1..=21)
            .map(|i| format!("xl/worksheets/sheet{i}.xml"))
            .collect();
        let sheets: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, k)| {
                (
                    k.as_str(),
                    if i == 20 {
                        xml.as_str()
                    } else {
                        "<sheetData/>"
                    },
                )
            })
            .collect();
        let text = xlsx_to_markdown(&stored_zip(&sheets)).unwrap();
        for token in [
            "工作表 21",
            "| 401 |",
            "1200000",
            "公式 Z401=Y401-A401",
            "未完整读取",
            "AA401",
        ] {
            assert!(text.contains(token), "{token}");
        }
    }
    #[test]
    fn xlsx_reader_builds_markdown_table() {
        let sheet = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
            <row r="2"><c r="A2"><v>1</v></c><c r="B2" t="s"><v>2</v></c></row>
        </sheetData></worksheet>"#;
        let shared = r#"<sst><si><t>名称</t></si><si><t>数量</t></si><si><t>苹果</t></si></sst>"#;
        let bytes = stored_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let text = xlsx_to_markdown(&bytes).unwrap();
        assert!(text.contains("| 名称 | 数量 |"), "{text}");
        assert!(text.contains("| 1 | 苹果 |"), "{text}");
    }

    #[test]
    fn xlsx_skips_self_closing_cells_and_rows() {
        let xml = r#"<sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"/><c r="C1" t="s"><v>1</v></c></row>
            <row r="2"/>
            <row r="3"><c r="A3"><v>9</v></c></row>
        </sheetData>"#;
        let shared = r#"<sst><si><t>左</t></si><si><t>右</t></si></sst>"#;
        let bytes = stored_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", xml),
        ]);
        let text = xlsx_to_markdown(&bytes).unwrap();
        assert!(
            text.contains("| 左 |  | 右 |"),
            "空单元格不能吃掉后面的内容: {text}"
        );
        assert!(text.contains("| 9 |"), "{text}");
        // 自闭合空行不应把下一行的内容算成自己的
        assert!(!text.contains("| 9 |  | 右 |"), "{text}");
    }
}
