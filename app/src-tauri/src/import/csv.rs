fn parse_csv_line(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quotes && chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            }
            ',' | '\t' if !in_quotes => {
                cells.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    cells.push(current.trim().to_string());
    cells
}

pub(super) fn csv_to_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(500)
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let rows: Vec<Vec<String>> = lines.iter().map(|line| parse_csv_line(line)).collect();
    let cols = rows.iter().map(|row| row.len()).max().unwrap_or(0).min(24);
    if cols == 0 {
        return String::new();
    }
    let mut out = String::new();
    let render = |row: &Vec<String>| {
        let mut cells: Vec<String> = Vec::with_capacity(cols);
        for index in 0..cols {
            let value = row.get(index).cloned().unwrap_or_default();
            cells.push(value.replace('|', "\\|").replace('\n', " "));
        }
        format!("| {} |", cells.join(" | "))
    };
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

#[cfg(test)]
mod tests {
    use super::csv_to_markdown;
    use crate::import::summary_of;

    #[test]
    fn csv_becomes_table_and_escapes_pipes() {
        let text = csv_to_markdown("a,b\n1,\"x|y\"\n");
        assert!(text.contains("| a | b |"));
        assert!(text.contains("x\\|y"));
        // 纯表格文档的摘要不应该是表头本身
        assert_eq!(summary_of(&text), "");
    }
}
