//! Local, version-bound evidence. The desktop editor remains a raw reader.
//! Consumers generating conclusions must use the filtered view.
use crate::{db, workspace, AppState};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tauri::{Emitter, State};
mod checks;
pub use checks::*;
type Res<T> = Result<T, String>;
fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}
pub fn digest(data: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for b in Sha256::digest(data) {
        let _ = write!(text, "{b:02x}");
    }
    text
}
pub fn current(c: &Connection, id: &str) -> Res<i64> {
    c.query_row("SELECT v.id FROM kb_versions v JOIN documents d ON d.id=v.doc WHERE v.doc=? ORDER BY v.id DESC LIMIT 1",[id],|r|r.get(0)).map_err(sql)
}
fn source_header(raw: &str) -> Option<(String, String)> {
    let (header, _) = raw.strip_prefix("---\n")?.split_once("\n---")?;
    let m = serde_yaml::from_str::<serde_yaml::Value>(header).ok()?;
    Some((
        m["source"].as_str()?.to_owned(),
        m["sourceHash"].as_str().unwrap_or("").to_owned(),
    ))
}
pub fn describe_source(c: &Connection, rel: &str, raw: &str) -> Res<()> {
    let Some((src, hash)) = source_header(raw) else {
        return Ok(());
    };
    c.execute("UPDATE kb_versions SET origin=?2,source_hash=?3 WHERE id=(SELECT max(v.id) FROM kb_versions v JOIN documents d ON d.id=v.doc WHERE d.rel_path=?1) AND origin=''",params![rel,src,hash]).map_err(sql)?;
    Ok(())
}
pub fn bind_import(c: &Connection, root: &Path, rel: &str, folder: &str, path: &str) -> Res<()> {
    let d = db::get_document_by_rel(c, rel)?.ok_or("资料未入库")?;
    let raw = workspace::read_document(root, rel)?;
    c.execute("INSERT INTO kb_sources(doc,folder,path,imported,raw_digest) VALUES(?,?,?,?,?) ON CONFLICT(doc) DO UPDATE SET imported=excluded.imported,raw_digest=excluded.raw_digest,fault='',manual=0,folder=excluded.folder,path=excluded.path",
 params![d.id,folder,path,current(c,&d.id)?,digest(raw)]).map_err(sql)?;
    Ok(())
}
pub fn protect_edits(c: &Connection, root: &Path, rel: &str) -> Res<()> {
    let Some(d) = db::get_document_by_rel(c, rel)? else {
        return Err("目标文档不存在，需重新绑定".into());
    };
    let raw = workspace::read_document(root, rel)?;
    let saved: Option<(i64, String)> = c
        .query_row(
            "SELECT imported,raw_digest FROM kb_sources WHERE doc=?",
            [&d.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(sql)?;
    if !saved.is_some_and(|(v, h)| current(c, &d.id) == Ok(v) && h == digest(&raw)) {
        c.execute(
            "UPDATE kb_sources SET fault='保留人工修订，请核对原件' WHERE doc=?",
            [&d.id],
        )
        .map_err(sql)?;
        return Err("检测到人工修订或旧版缺少初始摘要，未覆盖原文".into());
    }
    db::record_document_version(c, &d.id, rel, &raw)?;
    Ok(())
}

pub fn critical(s: &str) -> bool {
    let t = s.to_lowercase();
    s.chars().any(|ch| ch.is_ascii_digit())
        || [
            "收入",
            "成本",
            "利润",
            "金额",
            "合同",
            "协议",
            "税",
            "政策",
            "法规",
            "生效",
            "截止",
            "日期",
            "付款",
            "银行",
            "账号",
            "身份证",
            "单价",
            "汇率",
            "工资",
            "薪酬",
            "负债",
            "资产",
            "余额",
            "发票",
            "元",
            "%",
            "￥",
            "$",
            "rate",
            "tax",
            "revenue",
            "contract",
            "balance",
            "price",
            "invoice",
            "policy",
            "salary",
        ]
        .iter()
        .any(|w| t.contains(w))
}
fn incomplete(s: &str) -> bool {
    [
        "未完整读取",
        "仅提取前部分",
        "导入时已截断",
        "未提取到纯文本层",
        "（空文档）",
    ]
    .iter()
    .any(|x| s.contains(x))
}
pub struct View {
    pub version: i64,
    pub lines: Vec<(usize, String, &'static str)>,
    pub fault: String,
    pub status: &'static str,
}
impl View {
    pub fn usable(&self) -> String {
        self.lines
            .iter()
            .filter(|(_, _, s)| *s == "confirmed")
            .map(|(_, v, _)| v.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn context(&self) -> String {
        let mut lines = Vec::new();
        for (_, v, s) in &self.lines {
            if *s == "confirmed" {
                lines.push(v.clone())
            } else if *s == "reference" && self.fault.is_empty() {
                lines.push(format!("[仅供查证，不作业务依据] {v}"))
            }
        }
        if lines.is_empty() {
            return "（依据待核实，禁止推断或从其他版本补全）".into();
        }
        if self.status != "confirmed" {
            lines.push("（部分内容未核实，不能根据缺失项推断结论）".into())
        }
        lines.join("\n")
    }
}
fn unavailable(c: &Connection, id: &str) -> Res<String> {
    let row:Option<(String,String,Option<String>)>=c.query_row("SELECT s.fault,s.path,w.path FROM kb_sources s LEFT JOIN watch_folders w ON w.id=s.folder AND w.enabled=1 WHERE s.doc=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(sql)?;
    if let Some((fault, path, dir)) = row {
        if !fault.is_empty() {
            return Ok(fault);
        }
        let Some(dir) = dir else {
            return Ok("授权已撤销".into());
        };
        if !Path::new(&path).starts_with(&dir) {
            return Ok("目录已更换".into());
        }
        if !Path::new(&dir).is_dir() {
            return Ok("目录离线".into());
        }
        let p = Path::new(&path);
        if !p.is_file() {
            return Ok("原件失联".into());
        }
        if p.is_symlink()
            || !p.canonicalize().is_ok_and(|v| {
                Path::new(&dir)
                    .canonicalize()
                    .is_ok_and(|d| v.starts_with(d))
            })
        {
            return Ok("来源已超出授权范围".into());
        }
        let Ok(meta) = p.metadata() else {
            return Ok("原件不可读".into());
        };
        let stamp = meta
            .modified()
            .ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|v| v.as_secs() as i64);
        let changed:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM kb_sources s JOIN watch_folder_records r ON r.folder_id=s.folder AND r.source_path=s.path WHERE s.doc=? AND (r.file_size<>? OR r.mtime_secs IS NOT ? OR (r.status='failed' AND s.manual=0)))",params![id,meta.len(),stamp],|r|r.get(0)).map_err(sql)?;
        if changed {
            return Ok("原件变化或读取失败，请扫描".into());
        }
    }
    Ok(String::new())
}
fn live_dependency(c: &Connection, version: i64, line: usize) -> Res<bool> {
    // UNION not UNION ALL: cycles must terminate and never create positive evidence.
    let bad:bool=c.query_row("WITH RECURSIVE deps(v,n) AS (
 SELECT parent,parent_line FROM kb_links WHERE child=?1 AND line=?2
 UNION SELECT parent,parent_line FROM kb_links JOIN deps ON child=v AND line=n)
 SELECT EXISTS(SELECT 1 FROM deps JOIN kb_versions a ON a.id=v LEFT JOIN documents d ON d.id=a.doc
 LEFT JOIN kb_sources s ON s.doc=a.doc WHERE v=?1 OR d.id IS NULL OR s.fault<>'' OR
 (SELECT max(id) FROM kb_versions WHERE doc=a.doc)<>v OR NOT EXISTS(SELECT 1 FROM kb_reviews r WHERE r.version=v AND r.line IN(0,n) AND r.id=(SELECT max(id) FROM kb_reviews WHERE version=v AND line IN(0,n)) AND r.decision IN('confirmed','auto') AND (r.expires='' OR r.expires>=?3)))",params![version,line,db::today_date_string()],|r|r.get(0)).map_err(sql)?;
    if bad {
        return Ok(false);
    }
    let mut st=c.prepare("SELECT v.doc FROM kb_links l JOIN kb_versions v ON v.id=l.parent WHERE l.child=? AND l.line=?").map_err(sql)?;
    let parents = st
        .query_map(params![version, line], |r| r.get::<_, String>(0))
        .map_err(sql)?;
    for parent in parents {
        let parent = parent.map_err(sql)?;
        if !unavailable(c, &parent)?.is_empty() {
            return Ok(false);
        }
        let dispute:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM conflict_tickets t JOIN canonical_facts f ON t.existing_fact_id=f.id WHERE f.source_doc_id=? AND t.status='open')",[parent],|r|r.get(0)).map_err(sql)?;
        if dispute {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn view(c: &Connection, id: &str) -> Res<View> {
    let version = current(c, id)?;
    let body: String = c
        .query_row("SELECT body FROM kb_versions WHERE id=?", [version], |r| {
            r.get(0)
        })
        .map_err(sql)?;
    let old:Option<(i64,String)>=c.query_row("SELECT id,body FROM kb_versions WHERE doc=?1 AND id<?2 AND project IS (SELECT project FROM kb_versions WHERE id=?2) ORDER BY id DESC LIMIT 1",params![id,version],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(sql)?;
    let prior: Vec<_> = old
        .as_ref()
        .map(|(_, s)| s.lines().collect())
        .unwrap_or_default();
    let mut fault = unavailable(c, id)?;
    if fault.is_empty() && body.trim().is_empty() {
        fault = "正文为空".into()
    }
    let mut st=c.prepare("SELECT r.line,r.decision,r.expires, r.resource IS NULL OR EXISTS(SELECT 1 FROM kb_sites s WHERE s.id=r.resource AND s.enabled AND s.expires>=?2 AND s.revision=r.resource_revision),r.evidence IS NULL OR EXISTS(SELECT 1 FROM kb_authority WHERE version=r.evidence) FROM kb_reviews r WHERE version=?1 ORDER BY id").map_err(sql)?;
    let today = db::today_date_string();
    let mut decisions = HashMap::new();
    let mut automatic = HashSet::new();
    let rows = st
        .query_map(params![version, today], |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })
        .map_err(sql)?;
    for r in rows {
        let (n, d, expires, web, authority) = r.map_err(sql)?;
        if n == 0 {
            decisions.clear();
            automatic.clear();
        }
        if d == "auto" {
            automatic.insert(n);
        } else {
            automatic.remove(&n);
        }
        let s = if !expires.is_empty() && expires < today {
            "expired"
        } else if !web || !authority {
            "pending"
        } else if matches!(d.as_str(), "auto" | "confirmed") {
            "confirmed"
        } else if d == "rejected" {
            "expired"
        } else {
            "pending"
        };
        decisions.insert(n, s);
    }
    let mut blocked = HashSet::new();
    let mut q=c.prepare("SELECT candidate_value,existing_value FROM conflict_tickets t LEFT JOIN fact_candidates a ON a.id=t.candidate_id LEFT JOIN canonical_facts f ON f.id=t.existing_fact_id WHERE t.status='open' AND (a.source_doc_id=?1 OR f.source_doc_id=?1)").map_err(sql)?;
    for pair in q
        .query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(sql)?
    {
        let (a, b) = pair.map_err(sql)?;
        blocked.extend([a, b].into_iter().filter(|x| !x.is_empty()));
    }
    let mut lines = Vec::new();
    let changed = old.as_ref().is_some_and(|(_, s)| s != &body);
    let gaps = incomplete(&body);
    let changed_key = changed
        && (body
            .lines()
            .enumerate()
            .any(|(i, s)| critical(s) && prior.get(i) != Some(&s))
            || prior.len() != body.lines().count());
    let mut disputed = false;
    let mut inherited = HashSet::new();
    if let Some((old_id, _)) = &old {
        let mut q=c.prepare("SELECT line FROM kb_reviews r WHERE version=?1 AND line>0 AND decision='confirmed' AND (expires='' OR expires>=?2) AND NOT EXISTS(SELECT 1 FROM kb_reviews newer WHERE newer.version=r.version AND newer.line IN(0,r.line) AND newer.id>r.id)").map_err(sql)?;
        for row in q
            .query_map(params![old_id, today], |r| r.get::<_, usize>(0))
            .map_err(sql)?
        {
            inherited.insert(row.map_err(sql)?);
        }
    }
    let dependencies: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM kb_links WHERE child=?)",
            [version],
            |r| r.get(0),
        )
        .map_err(sql)?;
    let scope_changed = changed
        && (prior.len() != body.lines().count()
            || body.lines().enumerate().any(|(i, s)| {
                prior.get(i) != Some(&s)
                    && (s.starts_with('#')
                        || ["客户", "月份", "期间", "币种", "单位", "主体"]
                            .iter()
                            .any(|w| s.contains(w)))
            }));
    for (i, s) in body.lines().enumerate() {
        if s.trim().is_empty() {
            continue;
        }
        let n = i + 1;
        let diff = changed && prior.get(i) != Some(&s);
        let derived = [
            "合计", "利润", "总额", "总计", "公式", "小计", "比例", "净额", "总结", "结论",
        ]
        .iter()
        .any(|w| s.contains(w));
        let conflict = blocked.iter().any(|v| s.contains(v));
        let state = if !fault.is_empty() {
            "pending"
        } else if conflict || (derived && !blocked.is_empty()) {
            "conflict"
        } else if let Some(x) = decisions.get(&n).or_else(|| decisions.get(&0)) {
            if *x == "confirmed"
                && automatic.contains(&n)
                && dependencies
                && !live_dependency(c, version, n)?
            {
                "pending"
            } else {
                *x
            }
        } else if changed_key && (derived || diff && critical(s)) {
            "conflict"
        } else if gaps || derived {
            "pending"
        } else if !scope_changed && !diff && !s.contains('|') && inherited.contains(&n) {
            "confirmed"
        } else if critical(s) {
            "pending"
        } else {
            "reference"
        };
        disputed |= state == "conflict";
        lines.push((n, s.to_string(), state));
    }
    if gaps && fault.is_empty() {
        fault = "解析有缺口，请核对原件".into()
    }
    let status = if disputed {
        "conflict"
    } else if lines.is_empty() || lines.iter().any(|l| l.2 == "pending") {
        "pending"
    } else if lines.iter().any(|l| l.2 == "expired") {
        "expired"
    } else if lines.iter().any(|l| l.2 == "reference") {
        "reference"
    } else {
        "confirmed"
    };
    Ok(View {
        version,
        lines,
        fault,
        status,
    })
}
pub fn context(c: &Connection, root: &Path, id: &str) -> Res<String> {
    let d = db::get_document_by_id(c, id)?.ok_or("文档不存在")?;
    let raw = workspace::read_document(root, &d.rel_path)?;
    let v = view(c, id)?;
    let matches: bool = c
        .query_row(
            "SELECT body=?2 FROM kb_versions WHERE id=?1",
            params![v.version, workspace::parse_markdown(&raw, "").body],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if !matches {
        return Err("原件变化，需先同步".into());
    }
    if v.lines.iter().any(|l| l.2 == "reference") && verify(c, id, 100)? > 0 {
        return Ok(view(c, id)?.context());
    }
    Ok(v.context())
}
pub fn scoped(c: &Connection, root: &Path, id: &str, project: Option<&str>) -> Res<String> {
    let raw = crate::projects::read_document(c, root, project, id)?;
    let fixed:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM share_grants WHERE document_id=? AND project_id=? AND mode='fixed')",params![id,project],|r|r.get(0)).map_err(sql)?;
    if fixed {
        // Never consult live text for a fixed grant.
        return Ok(snapshot_context(&raw));
    }
    context(c, root, id)
}
pub fn snapshot_context(raw: &str) -> String {
    workspace::parse_markdown(raw, "")
        .body
        .lines()
        .filter(|s| !critical(s) && !incomplete(s))
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn replace_task_sources(c: &Connection, t: &db::Task, sources: &[(String, i64)]) -> Res<()> {
    c.execute("DELETE FROM kb_task_sources WHERE task=?", [&t.id])
        .map_err(sql)?;
    for (id, version) in sources {
        c.execute(
            "INSERT INTO kb_task_sources(task,doc,version,project) VALUES(?,?,?,?)",
            params![t.id, id, version, t.project_id],
        )
        .map_err(sql)?;
    }
    Ok(())
}
pub fn conditional(c: &Connection, id: &str) -> bool {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM kb_deliveries WHERE task=? AND settled IS NULL)",
        [id],
        |r| r.get(0),
    )
    .unwrap_or(true)
}
pub fn location(lines: &[(usize, String, &'static str)], n: usize) -> String {
    let mut section = "";
    for (i, s, _) in lines {
        if *i > n {
            break;
        }
        if s.starts_with("## ") || s.starts_with("### 第 ") {
            section = s.trim_start_matches('#').trim()
        }
    }
    format!(
        "{} · 正文第 {n} 行",
        section.chars().take(80).collect::<String>()
    )
    .trim_start_matches(" · ")
    .to_string()
}
pub fn needs_review(c: &Connection, id: &str) -> bool {
    if conditional(c, id) {
        return true;
    }
    let Ok(mut stmt) = c.prepare("SELECT doc,version FROM kb_task_sources WHERE task=?") else {
        return true;
    };
    let Ok(rows) = stmt.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
    else {
        return true;
    };
    for row in rows {
        let Ok((doc, v)) = row else { return true };
        if !view(c, &doc).is_ok_and(|x| {
            x.version == v && x.fault.is_empty() && matches!(x.status, "confirmed" | "reference")
        }) {
            return true;
        }
    }
    false
}

pub fn available_fact(c: &Connection, f: &db::CanonicalFact) -> Res<bool> {
    let contested:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM conflict_tickets WHERE existing_fact_id=? AND status IN ('open','dismissed') AND existing_value=? AND NOT EXISTS(SELECT 1 FROM conflict_tickets newer WHERE newer.existing_fact_id=? AND newer.status IN('accepted_new','kept_old') AND newer.rowid>conflict_tickets.rowid))",params![f.id,f.fact_value,f.id],|r|r.get(0)).map_err(sql)?;
    if contested {
        return Ok(false);
    }
    let Some(id) = &f.source_doc_id else {
        return Ok(false);
    };
    let version: Option<i64> = c
        .query_row(
            "SELECT version FROM kb_fact_sources WHERE fact=?",
            [&f.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    let v = view(c, id)?;
    Ok(version == Some(v.version)
        && v.lines
            .iter()
            .any(|l| l.2 == "confirmed" && db::verify_source_quote(&l.1, &f.source_quote)))
}
pub fn confirm_quote(c: &Connection, f: &db::CanonicalFact) -> Res<()> {
    let Some(id) = &f.source_doc_id else {
        return Ok(());
    };
    let v = view(c, id)?;
    if !v.fault.is_empty() {
        return Err("证据失联或不完整，请先核对原件".into());
    }
    let n = v
        .lines
        .iter()
        .find(|l| db::verify_source_quote(&l.1, &f.source_quote))
        .ok_or("依据已变化，请重新查证")?
        .0;
    c.execute("INSERT INTO kb_reviews(version,line,decision,note,expires,actor,created) VALUES(?,?,'confirmed',?,'','桌面用户',?)",params![v.version,n,format!("冲突裁决 · {}",f.subject_key),db::now_string()]).map_err(sql)?;
    Ok(())
}

#[cfg(test)]
mod tests;
