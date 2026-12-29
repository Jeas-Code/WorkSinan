use chrono::{Duration, Local};
use rusqlite::{params, Connection};

use crate::config::ToolDef;

use super::{now_string, QuotaCheck, QuotaLog, QuotaSummary};

// -------------------------------------------------------------------- quota

#[allow(clippy::too_many_arguments)]
pub fn add_quota_log(
    conn: &Connection,
    tool_key: &str,
    task_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
    estimated_cost_usd: f64,
    request_count: i64,
    usage_source: &str,
) -> Result<(), String> {
    add_run_quota_log(
        conn,
        None,
        tool_key,
        task_id,
        input_tokens,
        output_tokens,
        estimated_cost_usd,
        request_count,
        usage_source,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn add_run_quota_log(
    conn: &Connection,
    run_id: Option<i64>,
    tool_key: &str,
    task_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
    estimated_cost_usd: f64,
    request_count: i64,
    usage_source: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, usage_source, recorded_at, run_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            tool_key,
            task_id,
            input_tokens,
            output_tokens,
            estimated_cost_usd,
            request_count,
            usage_source,
            now_string(),
            run_id
        ],
    )
    .map_err(|e| format!("写入额度流水失败: {e}"))?;
    Ok(())
}

pub fn quota_summary(conn: &Connection, tool_key: &str) -> Result<QuotaSummary, String> {
    let now = Local::now();
    let five_hours_ago = (now - Duration::hours(5))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let today = now.format("%Y-%m-%d").to_string();
    let month = now.format("%Y-%m").to_string();

    let calls_5h: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at >= ?2",
            params![tool_key, five_hours_ago],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let calls_today: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{today}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let calls_month: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{month}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let (input_tokens_month, output_tokens_month, cost_month): (i64, i64, f64) = conn
        .query_row(
            "SELECT COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0), COALESCE(SUM(estimated_cost_usd),0.0)
             FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{month}%")],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?;
    let unknown_logs_month: i64 = conn
        .query_row(
            // 升级前的历史流水没有 usage_source（空串），同样属于「未取到用量」
            "SELECT COUNT(*) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2
               AND COALESCE(usage_source,'') IN ('unavailable','')",
            params![tool_key, format!("{month}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let last_log_at: Option<String> = conn
        .query_row(
            "SELECT MAX(recorded_at) FROM quota_logs WHERE tool_key=?1",
            params![tool_key],
            |r| r.get(0),
        )
        .unwrap_or(None);

    Ok(QuotaSummary {
        calls_5h,
        calls_today,
        calls_month,
        input_tokens_month,
        output_tokens_month,
        cost_month,
        unknown_logs_month,
        last_log_at,
    })
}

/// 该任务是否已经写过额度流水（桌面任务派发时写过一条，
/// MCP 提交完成时不能再重复写，否则调用次数翻倍）。
pub fn has_quota_log_for_task(conn: &Connection, task_id: &str) -> Result<bool, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM quota_logs WHERE task_id=?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count > 0)
}

pub fn list_quota_logs(conn: &Connection, limit: i64) -> Result<Vec<QuotaLog>, String> {
    let mut stmt = conn
        .prepare(
            // 历史版本在桌面任务完成时还会补写一条 tool_key='mcp' 的流水，
            // 与派发时的真实工具流水重复。这里隐藏同一任务下多余的 mcp 记录，
            // 纯 MCP 任务（没有其他工具流水）仍然保留。
            "SELECT id, tool_key, task_id, COALESCE(input_tokens,0), COALESCE(output_tokens,0),
                    COALESCE(estimated_cost_usd,0.0), COALESCE(request_count,0), COALESCE(usage_source,''), COALESCE(recorded_at,'')
             FROM quota_logs q
             WHERE NOT (
                 q.tool_key='mcp' AND q.task_id IS NOT NULL AND EXISTS (
                     SELECT 1 FROM quota_logs other
                     WHERE other.task_id=q.task_id AND other.tool_key<>'mcp'
                 )
             )
             ORDER BY id DESC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |row| {
            Ok(QuotaLog {
                id: row.get(0)?,
                tool_key: row.get(1)?,
                task_id: row.get(2)?,
                input_tokens: row.get(3)?,
                output_tokens: row.get(4)?,
                estimated_cost_usd: row.get(5)?,
                request_count: row.get(6)?,
                usage_source: row.get(7)?,
                recorded_at: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn reset_quota(conn: &Connection, tool_key: Option<&str>) -> Result<(), String> {
    match tool_key {
        Some(k) => conn.execute("DELETE FROM quota_logs WHERE tool_key=?1", params![k]),
        None => conn.execute("DELETE FROM quota_logs", []),
    }
    .map_err(|e| format!("重置额度统计失败: {e}"))?;
    Ok(())
}

pub fn evaluate_quota(
    conn: &Connection,
    tool_key: &str,
    tool: &ToolDef,
) -> Result<QuotaCheck, String> {
    let Some(rule) = &tool.quota else {
        return Ok(QuotaCheck {
            level: "ok".to_string(),
            ratio: 0.0,
            message: "未配置额度限制".to_string(),
        });
    };
    let summary = quota_summary(conn, tool_key)?;
    let (used, limit, label, is_money) = match rule.quota_type.as_str() {
        "window_limit" => (
            summary.calls_5h as f64,
            rule.max_requests_per_5h.unwrap_or(0) as f64,
            "近 5 小时调用",
            false,
        ),
        "daily_limit" => (
            summary.calls_today as f64,
            rule.max_requests_per_day.unwrap_or(0) as f64,
            "今日调用",
            false,
        ),
        "token_billing" => (
            summary.cost_month,
            rule.monthly_budget_usd.unwrap_or(0.0),
            "本月费用",
            true,
        ),
        _ => (0.0, 0.0, "未知限制", false),
    };
    if limit <= 0.0 {
        return Ok(QuotaCheck {
            level: "ok".to_string(),
            ratio: 0.0,
            message: "未设置上限".to_string(),
        });
    }
    let ratio = used / limit;
    let level = if ratio >= 1.0 {
        "exceeded"
    } else if ratio >= rule.warn_threshold {
        "warn"
    } else {
        "ok"
    };
    // 请求数是整数，费用保留两位；统一用中文冒号，避免出现 "0.00 / 50.00" 的误导
    let message = if is_money {
        format!("{label}：${used:.2} / ${limit:.2}")
    } else {
        format!(
            "{label}：{} / {}",
            used.round() as i64,
            limit.round() as i64
        )
    };
    Ok(QuotaCheck {
        level: level.to_string(),
        ratio,
        message,
    })
}
