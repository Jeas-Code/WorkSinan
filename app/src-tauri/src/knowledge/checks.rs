use super::*;
use crate::mcp::web;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

fn date(s: &str) -> Res<()> {
    if chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_err()
        || s < db::today_date_string().as_str()
    {
        return Err("请设置有效的截止日期".into());
    }
    Ok(())
}
fn website(url: &str) -> Res<reqwest::Url> {
    let u = web::validate_url_syntax_and_policy(url, &[])?;
    if u.scheme() != "https"
        || u.query().is_some()
        || u.fragment().is_some()
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("仅可授权不含参数或凭据的 HTTPS 公开原文地址".into());
    }
    Ok(u)
}
// Only user-entered public URLs. No user document text or client data in the request.
async fn fetch(url: &str) -> Res<String> {
    let u = website(url)?;
    let (host, addresses) = web::resolve_and_verify_public_dns(&u).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(&host, &addresses)
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(u).send().await.map_err(|_| "访问授权原文失败")?;
    if resp.status() != reqwest::StatusCode::OK {
        return Err("原文无法读取或发生跳转，需重新确认地址".into());
    }
    let mime = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !mime.starts_with("text/") {
        return Err("仅支持公开的文本或 HTML 正文".into());
    }
    let mut bytes = vec![];
    while let Some(part) = resp.chunk().await.map_err(|_| "原文接收不完整")? {
        if bytes.len() + part.len() > 2 * 1024 * 1024 {
            return Err("原文超过 2 MiB，未采用".into());
        }
        bytes.extend(part);
    }
    let raw = String::from_utf8(bytes).map_err(|_| "原文编码无法核实")?;
    let text = if mime.contains("html") {
        web::html_to_clean_text(&raw)
    } else {
        raw
    };
    if text.trim().is_empty() {
        return Err("没有可核对的原文".into());
    }
    Ok(text)
}
static ACTIVE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
struct Request(String);
impl Drop for Request {
    fn drop(&mut self) {
        if let Ok(mut a) = ACTIVE.get().unwrap().lock() {
            a.remove(&self.0);
        }
    }
}
#[tauri::command]
pub async fn kb_refresh_site(state: State<'_, AppState>, site: i64) -> Res<()> {
    refresh(&state.db, &state.config, site).await
}
type Database = std::sync::Arc<Mutex<Connection>>;
type Config = std::sync::Arc<std::sync::RwLock<crate::config::ConfigBundle>>;

// Choose in-process by topic; the HTTP request is always the exact pre-authorized URL.
pub async fn on_demand(db: &Database, config: &Config, question: &str) {
    let sites = {
        let Ok(c) = db.lock() else { return };
        let Ok(mut q)=c.prepare("SELECT id FROM kb_sites WHERE enabled AND expires>=? AND instr(?,topic)>0 AND (checked IS NULL OR substr(checked,1,10)<>?) ORDER BY length(topic) DESC,id LIMIT 3") else{return};
        let today = db::today_date_string();
        let Ok(rows) = q.query_map(params![today, question, today], |r| r.get::<_, i64>(0)) else {
            return;
        };
        rows.flatten().collect::<Vec<_>>()
    };
    for id in sites {
        let _ = refresh(db, config, id).await;
    }
}
async fn refresh(db: &Database, config: &Config, site: i64) -> Res<()> {
    let cfg = config.read().map_err(|_| "配置不可用")?.clone();
    if !cfg.tools.web_tools.enabled {
        return Err("联网工具已关闭".into());
    }
    let (url, rev): (String, i64) = db
        .lock()
        .map_err(|_| "数据库不可用")?
        .query_row(
            "SELECT url,revision FROM kb_sites WHERE id=? AND enabled=1 AND expires>=?",
            params![site, db::today_date_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "原文未授权或已过期")?;
    web::validate_url_syntax_and_policy(&url, &cfg.tools.web_tools.allowed_domains)?;
    if !ACTIVE
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "查证队列不可用")?
        .insert(url.clone())
    {
        return Err("该原文正在查证".into());
    }
    let _guard = Request(url.clone());
    let body = fetch(&url).await;
    if cfg.workspace_root != config.read().map_err(|_| "配置不可用")?.workspace_root {
        return Err("工作区已切换".into());
    }
    let c = db.lock().map_err(|_| "数据库不可用")?;
    if c.execute("UPDATE kb_sites SET revision=revision+(content IS NOT ?1),content=?1,checked=?2 WHERE id=?3 AND url=?4 AND revision=?5 AND enabled AND expires>=?6",params![body.as_ref().ok(),db::now_string(),site,url,rev,db::today_date_string()]).map_err(sql)?!=1{return Err("授权或版本已变化，已丢弃本次结果".into())}
    body.map(|_| ())
}

pub(super) fn values(c: &Connection, query: &str, p: impl rusqlite::Params) -> Res<Vec<Value>> {
    let mut st = c.prepare(query).map_err(sql)?;
    let rows = st.query_map(p, |r| r.get::<_, String>(0)).map_err(sql)?;
    rows.map(|s| serde_json::from_str(&s.map_err(sql)?).map_err(|e| e.to_string()))
        .collect()
}
fn inventory(c: &Connection, root: &Path) -> Res<Value> {
    let docs = db::list_documents(c, Some("knowledge"))?;
    let mut rows = Vec::new();
    for d in docs {
        let v = view(c, &d.id)?;
        let (mut src,p,authority,folder):(String,Option<String>,bool,Option<String>)=c.query_row("SELECT coalesce(s.path,nullif(v.origin,''),(SELECT '任务 '||task_id FROM archive_receipts a WHERE a.rel_path=d.rel_path LIMIT 1),''),p.name,EXISTS(SELECT 1 FROM kb_authority WHERE version=v.id),s.folder FROM kb_versions v JOIN documents d ON d.id=v.doc LEFT JOIN projects p ON p.id=v.project LEFT JOIN kb_sources s ON s.doc=v.doc WHERE v.id=?",[v.version],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(sql)?;
        if src.is_empty() {
            if let Ok(raw) = workspace::read_document(root, &d.rel_path) {
                if let Some((origin, _)) = source_header(&raw) {
                    src = origin;
                }
            }
        }
        rows.push(json!({"doc":d.id,"title":d.title,"path":d.rel_path,"version":v.version,"project":p,"status":v.status,"fault":v.fault,"source":src,"authority":authority,"folder":folder,"pending":v.lines.iter().filter(|l|l.2!="confirmed").count()}));
    }
    let sites=values(c,"SELECT json_object('id',id,'url',url,'topic',topic,'expires',expires,'published',published,'checked',checked,'ready',content IS NOT NULL) FROM kb_sites WHERE enabled ORDER BY id DESC",[])?;
    let candidates=values(c,"SELECT json_object('id',a.id,'subject',a.subject_key,'value',a.fact_value,'quote',a.source_quote,'doc',a.source_doc_id,'version',v.version,'source',a.source_rel_path) FROM fact_candidates a JOIN kb_fact_version v ON v.candidate=a.id WHERE a.status='pending' AND a.quote_verified ORDER BY a.created_at DESC",[])?;
    Ok(json!({"docs":rows,"sites":sites,"candidates":candidates}))
}
fn detail(c: &Connection, id: &str) -> Res<Value> {
    let v = view(c, id)?;
    let sources=values(c,"SELECT json_object('id',r.id,'path',r.source_path,'folder',r.folder_id,'target',r.target_rel_path) FROM watch_folder_records r JOIN watch_folders f ON f.id=r.folder_id AND f.enabled JOIN kb_versions v ON v.id=? WHERE r.source_path=v.origin OR (v.source_hash<>'' AND v.source_hash=r.content_hash) OR r.target_rel_path=(SELECT rel_path FROM documents WHERE id=v.doc) ORDER BY r.id DESC LIMIT 30",[v.version])?;
    let history=values(c,"SELECT json_object('id',id,'created',created,'source',origin,'hash',source_hash) FROM kb_versions WHERE doc=? ORDER BY id DESC",[id])?;
    let reviews=values(c,"SELECT json_object('id',r.id,'version',r.version,'line',line,'note',note,'decision',decision,'expires',expires,'actor',actor,'created',r.created) FROM kb_reviews r JOIN kb_versions v ON v.id=r.version WHERE v.doc=? ORDER BY r.id DESC LIMIT 100",[id])?;
    Ok(
        json!({"sources":sources,"version":v.version,"status":v.status,"fault":v.fault,"lines":v.lines,"history":history,"reviews":reviews}),
    )
}
fn assert_fresh(c: &Connection, root: &Path, id: &str, v: i64) -> Res<()> {
    if current(c, id)? != v {
        return Err("版本变化，请重新查证".into());
    }
    let d = db::get_document_by_id(c, id)?.ok_or("文档已删除")?;
    let body = workspace::parse_markdown(&workspace::read_document(root, &d.rel_path)?, "").body;
    if !c.query_row("SELECT body=? AND NOT EXISTS(SELECT 1 FROM projects WHERE id=project AND archived) FROM kb_versions WHERE id=?",params![body,v],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err("原件已变化或项目已归档".into())}
    let fault = unavailable(c, id)?;
    if !fault.is_empty() {
        return Err(fault);
    }
    Ok(())
}
// Exact whole-line evidence only. Model confidence and repeated summaries carry no vote.
pub(super) fn verify(c: &Connection, id: &str, limit: usize) -> Res<usize> {
    let v = view(c, id)?;
    if !v.fault.is_empty() {
        return Ok(0);
    }
    let mut changed = 0;
    let mut st=c.prepare("SELECT v.id,v.doc,d.title FROM kb_authority a JOIN kb_versions v ON a.version=v.id JOIN documents d ON v.doc=d.id WHERE d.project_id IS (SELECT project_id FROM documents WHERE id=?1) AND d.id<>?1 AND v.id=(SELECT max(id) FROM kb_versions WHERE doc=d.id)").map_err(sql)?;
    let mut sources = Vec::new();
    for row in st
        .query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(sql)?
    {
        let (key, doc, title) = row.map_err(sql)?;
        let src = view(c, &doc)?;
        if src.fault.is_empty() && src.status == "confirmed" {
            sources.push((key, title, src))
        }
    }
    let sites=values(c,"SELECT json_object('id',id,'rev',revision,'topic',topic,'url',url,'content',content,'expires',expires) FROM kb_sites WHERE enabled AND content IS NOT NULL AND expires>=?",[db::today_date_string()])?;
    if sources.is_empty() && sites.is_empty() {
        return Ok(0);
    }
    for (line, text, status) in v.lines {
        if changed >= limit {
            break;
        }
        let quote = text.trim();
        if status != "reference"
            || quote.chars().count() < 8
            || critical(quote)
            || quote.starts_with(['#', '|', '>'])
        {
            continue;
        }
        let mut evidence = None;
        let mut source_line = 0;
        let mut site = None;
        let mut rev = None;
        let mut expires = "";
        let mut note = String::new();
        for (key, title, src) in &sources {
            if let Some((n, _, _)) = src.lines.iter().find(|l| l.1.trim() == quote) {
                source_line = *n;
                evidence = Some(*key);
                note = format!("独立核对《{title}》版本 {key} 第 {n} 行");
                break;
            }
        }
        if evidence.is_none() {
            for s in &sites {
                if quote.contains(s["topic"].as_str().unwrap_or(""))
                    && s["content"]
                        .as_str()
                        .unwrap_or("")
                        .lines()
                        .any(|l| l.trim() == quote)
                {
                    site = s["id"].as_i64();
                    rev = s["rev"].as_i64();
                    expires = s["expires"].as_str().unwrap_or("");
                    note = format!("授权原文逐行匹配 {} · {}", s["url"], quote);
                    break;
                }
            }
        }
        if note.is_empty() {
            continue;
        }
        let policy = format!("exact-v1:{evidence:?}:{site:?}:{rev:?}");
        let tx = c.unchecked_transaction().map_err(sql)?;
        if c.execute(
            "INSERT OR IGNORE INTO kb_checks VALUES(NULL,?,?,?,'confirmed',?)",
            params![v.version, line, policy, db::now_string()],
        )
        .map_err(sql)?
            == 1
        {
            if let Some(parent) = evidence {
                c.execute(
                    "INSERT OR IGNORE INTO kb_links VALUES(?,?,?,?)",
                    params![v.version, line, parent, source_line],
                )
                .map_err(sql)?;
            }
            c.execute("INSERT INTO kb_reviews(version,line,decision,note,expires,actor,evidence,resource,resource_revision,created) VALUES(?,?,'auto',?,?,'本地证据核对',?,?,?,?)",params![v.version,line,note,expires,evidence,site,rev,db::now_string()]).map_err(sql)?;
            changed += 1;
        }
        tx.commit().map_err(sql)?;
    }
    Ok(changed)
}

#[tauri::command]
pub async fn knowledge_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    action: String,
    input: Value,
) -> Res<Value> {
    let root = state
        .config
        .read()
        .map_err(|_| "配置不可用")?
        .workspace_root
        .clone();
    let db = state.db.clone();
    let config = state.config.clone();
    let out = tokio::task::spawn_blocking(move || {
        let cfg = config.read().map_err(|_| "配置不可用")?;
        if cfg.workspace_root != root {
            return Err("工作区已变化".into());
        }
        let c = db.lock().map_err(|_| "数据库不可用")?;
        if action == "list" {
            // Don't hold the shared app connection while scanning the full inventory.
            if let Some(path) = c.path().filter(|p| !p.is_empty()).map(str::to_owned) {
                drop(c);
                let reader =
                    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                        .map_err(sql)?;
                let tx = reader.unchecked_transaction().map_err(sql)?;
                return inventory(&tx, &root);
            }
        }
        run(&c, &root, &action, &input)
    })
    .await
    .map_err(|e| e.to_string())??;
    if out["changed"] == true {
        let _ = app.emit("facts-changed", ());
    }
    Ok(out)
}
pub(crate) fn run(c: &Connection, root: &Path, action: &str, a: &Value) -> Res<Value> {
    let field = |k: &str| a[k].as_str().unwrap_or("").trim();
    let id = field("doc");
    let v = a["version"].as_i64().unwrap_or(0);
    let line = a["line"].as_u64().unwrap_or(0) as usize;
    let note = field("note");
    let expires = field("expires");
    match action {
        "list" => return inventory(c, root),
        "detail" => {
            if let Some(d) = db::get_document_by_id(c, id)? {
                if let Ok(raw) = workspace::read_document(root, &d.rel_path) {
                    describe_source(c, &d.rel_path, &raw)?;
                }
            }
            return detail(c, id);
        }
        "history" => {
            let body:String=c.query_row("SELECT v.body FROM kb_versions v JOIN documents d ON d.id=v.doc WHERE v.doc=? AND v.id=? AND v.project IS d.project_id",params![id,v],|r|r.get(0)).map_err(|_|"版本不存在或已无权查看")?;
            return Ok(json!(body));
        }
        "bind" => {
            let Some(d) = db::get_document_by_id(c, id)? else {
                return Err("文档已移除".into());
            };
            if current(c, id)? != v {
                return Err("版本已变化".into());
            }
            let (folder,path,target,hash):(String,String,Option<String>,String)=c.query_row("SELECT folder_id,source_path,target_rel_path,content_hash FROM watch_folder_records w JOIN kb_versions v ON v.id=? WHERE w.id=? AND (w.source_path=v.origin OR (w.content_hash<>'' AND w.content_hash=v.source_hash) OR w.target_rel_path=?)",params![v,a["record"].as_i64(),d.rel_path],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(|_|"来源有变化，请重新核对")?;
            let f = db::get_watch_folder(c, &folder)?.ok_or("监控目录不存在")?;
            let source = Path::new(&path);
            if !f.enabled
                || !source.is_file()
                || !source
                    .canonicalize()
                    .map_err(|_| "原件不可读")?
                    .starts_with(
                        Path::new(&f.path)
                            .canonicalize()
                            .map_err(|_| "目录不可读")?,
                    )
            {
                return Err("不在已授权的监控目录内".into());
            }
            let manual = target.as_deref() != Some(&d.rel_path);
            let raw = workspace::read_document(root, &d.rel_path)?;
            if !c
                .query_row(
                    "SELECT body=? FROM kb_versions WHERE id=?",
                    params![workspace::parse_markdown(&raw, "").body, v],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql)?
            {
                return Err("请先同步磁盘文件".into());
            }
            let actual = crate::watch_folders::sha256_file(source)?;
            if manual && actual != hash {
                return Err("原件已改变，请先扫描同步".into());
            }
            let tx = c.unchecked_transaction().map_err(sql)?;
            bind_import(c, root, &d.rel_path, &folder, &path)?;
            c.execute(
                "UPDATE kb_sources SET manual=?,fault=? WHERE doc=?",
                params![
                    manual,
                    if actual != hash {
                        "原件已变化，请立即扫描"
                    } else {
                        ""
                    },
                    id
                ],
            )
            .map_err(sql)?;
            tx.commit().map_err(sql)?;
        }
        "site" => {
            let u = website(field("url"))?;
            date(expires)?;
            let topic = field("topic");
            if topic.chars().count() < 2
                || chrono::NaiveDate::parse_from_str(field("published"), "%Y-%m-%d").is_err()
                || field("published") > db::today_date_string().as_str()
            {
                return Err("请核对公开主题和发布日期".into());
            }
            c.execute("INSERT INTO kb_sites(url,topic,expires,published) VALUES(?,?,?,?) ON CONFLICT(url) DO UPDATE SET enabled=1,revision=revision+1,topic=excluded.topic,expires=excluded.expires,published=excluded.published,content=NULL,checked=NULL",params![u.as_str(),topic,expires,field("published")]).map_err(sql)?;
        }
        "revoke" => {
            c.execute(
                "UPDATE kb_sites SET enabled=0,content=NULL,revision=revision+1 WHERE id=?",
                [a["site"].as_i64()],
            )
            .map_err(sql)?;
        }
        "authority" if a["enable"] == false => {
            c.execute("DELETE FROM kb_authority WHERE doc=?", [id])
                .map_err(sql)?;
        }
        _ => {
            assert_fresh(c, root, id, v)?;
            match action {
                "verify" => return Ok(json!({"count":verify(c,id,500)?})),
                "authority" => {
                    if view(c,id)?.status!="confirmed"|| !c.query_row("SELECT coalesce((SELECT decision='confirmed' FROM kb_reviews WHERE version=? AND line=0 ORDER BY id DESC LIMIT 1),0)",[v],|r|r.get::<_,bool>(0)).map_err(sql)?{return Err("请先本人核对完整原文".into())}
                    c.execute(
                        "INSERT OR REPLACE INTO kb_authority VALUES(?,?)",
                        params![id, v],
                    )
                    .map_err(sql)?;
                }
                "review" => {
                    let decision = field("decision");
                    if !matches!(decision, "confirmed" | "pending" | "rejected") || note.is_empty()
                    {
                        return Err("请填写核实依据或退回原因".into());
                    }
                    if !expires.is_empty() {
                        date(expires)?
                    }
                    let record = view(c, id)?;
                    if line == 0 && !record.fault.is_empty() && decision == "confirmed" {
                        return Err("读取不完整，仅允许逐项核实".into());
                    }
                    if line > 0
                        && !record
                            .lines
                            .iter()
                            .any(|l| l.0 == line && !incomplete(&l.1))
                    {
                        return Err("该行不是可核实的原文".into());
                    }
                    let last: i64 = c
                        .query_row(
                            "SELECT coalesce(max(id),0) FROM kb_reviews WHERE version=?",
                            [v],
                            |r| r.get(0),
                        )
                        .map_err(sql)?;
                    if a["last"].as_i64() != Some(last) {
                        return Err("复核记录已变化，请刷新".into());
                    }
                    c.execute("INSERT INTO kb_reviews(version,line,decision,note,expires,actor,created) VALUES(?,?,?,?,?,'桌面用户',?)",params![v,line,decision,note,expires,db::now_string()]).map_err(sql)?;
                }
                "candidate" => approve_candidate(c, id, v, field("candidate"), note)?,
                _ => return Err("操作不可用".into()),
            }
        }
    }
    Ok(json!({"changed":true}))
}
fn approve_candidate(c: &Connection, id: &str, v: i64, candidate: &str, note: &str) -> Res<()> {
    if note.trim().is_empty() {
        return Err("请填写决定依据".into());
    }
    let tx = c.unchecked_transaction().map_err(sql)?;
    let quote:String=c.query_row("SELECT source_quote FROM fact_candidates a JOIN kb_fact_version k ON k.candidate=a.id WHERE a.id=? AND a.source_doc_id=? AND k.version=? AND a.quote_verified AND a.status='pending'",params![candidate,id,v],|r|r.get(0)).map_err(|_|"候选已变化，请重新查证")?;
    let record = view(c, id)?;
    if !record.fault.is_empty() {
        return Err("来源不完整".into());
    }
    let n = record
        .lines
        .iter()
        .find(|l| db::verify_source_quote(&l.1, &quote))
        .ok_or("找不到对应单行引文，请重新提交")?
        .0;
    c.execute("INSERT INTO canonical_facts(id,subject_key,predicate,fact_value,source_doc_id,source_rel_path,source_quote,version,status,approved_by,work_dir,created_at,updated_at,goal_id)
 SELECT ?2,subject_key,predicate,fact_value,source_doc_id,source_rel_path,source_quote,1,'active','desktop',work_dir,?3,?3,goal_id FROM fact_candidates a WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM canonical_facts f WHERE f.subject_key=a.subject_key AND f.goal_id IS a.goal_id AND f.status='active')",params![candidate,uuid::Uuid::new_v4().to_string(),db::now_string()]).map_err(sql)?;
    if c.changes() != 1 {
        return Err("已有对应事实，请重新提交并核对差异".into());
    }
    c.execute(
        "UPDATE fact_candidates SET status='promoted' WHERE id=?",
        [candidate],
    )
    .map_err(sql)?;
    c.execute("INSERT INTO kb_reviews(version,line,decision,note,expires,actor,created) VALUES(?,?,'confirmed',?,'','桌面用户',?)",params![v,n,note,db::now_string()]).map_err(sql)?;
    tx.commit().map_err(sql)
}
