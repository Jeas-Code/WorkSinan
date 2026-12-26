//! Local custody state machine. Transport must authenticate the peer separately;
//! no HTTP or MCP action can claim ownership by sending an arbitrary node ID.
use super::*;
use rusqlite::OptionalExtension;

pub fn local(c: &Connection, id: &str) -> Result<bool, String> {
    c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM goal_custody WHERE goal_id=?1 AND state<>'local')",
        [id],
        |r| r.get(0),
    )
    .map_err(sql)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: String,
    pub goal: String,
    pub epoch: i64,
    pub approved_version: i64,
}

fn known(c: &Connection, peer: &str) -> Result<(), String> {
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_nodes WHERE id=?1 AND protocol=1 AND enabled=1)",
        [peer],
        |r| r.get::<_, bool>(0),
    )
    .map_err(sql)?
    {
        Ok(())
    } else {
        Err("设备未配对、已撤销或协议版本不一致".into())
    }
}

fn store(c: &Connection, t: &Transfer, peer: &str, phase: &str) -> Result<(), String> {
    if policy::revision(c, &t.goal)? != t.approved_version || t.approved_version == 0 {
        return Err("授权版本不符".into());
    }
    if db::all_goal_tasks(c,&t.goal)?.iter().any(|x|x.status=="running")||
        c.query_row("SELECT EXISTS(SELECT 1 FROM goal_events WHERE goal_id=?1 AND handled=0 AND lease_until IS NOT NULL)",[&t.goal],|r|r.get::<_,bool>(0)).map_err(sql)?{
        return Err("请核对仍在执行的任务和事件".into())
    }
    c.execute(
        "INSERT INTO goal_transfers VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            t.id,
            t.goal,
            t.epoch,
            peer,
            phase,
            t.approved_version,
            db::now_string()
        ],
    )
    .map_err(sql)?;
    c.execute("INSERT INTO goal_custody VALUES(?1,?2,?3,?4,?5) ON CONFLICT(goal_id) DO UPDATE SET epoch=excluded.epoch,node_id=excluded.node_id,state=excluded.state,transfer_id=excluded.transfer_id",params![t.goal,t.epoch,peer,phase,t.id]).map_err(sql)?;
    Ok(())
}

pub fn freeze(c: &Connection, goal: &str, peer: &str) -> Result<Transfer, String> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    known(c, peer)?;
    policy::active(c, goal)?;
    let epoch = c
        .query_row(
            "SELECT epoch FROM goal_custody WHERE goal_id=?1",
            [goal],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(sql)?
        .unwrap_or(0);
    let t = Transfer {
        id: uuid::Uuid::new_v4().to_string(),
        goal: goal.into(),
        epoch: epoch + 1,
        approved_version: policy::revision(c, goal)?,
    };
    store(c, &t, peer, "frozen")?;
    tx.commit().map_err(sql)?;
    Ok(t)
}

/// The receiver already has a validated, non-executable copy of the approved plan.
pub fn receive(c: &Connection, t: &Transfer, peer: &str) -> Result<(), String> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    known(c, peer)?;
    let prior = c
        .query_row(
            "SELECT epoch,state FROM goal_custody WHERE goal_id=?1",
            [&t.goal],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(sql)?;
    if prior.is_some_and(|(epoch, state)| epoch + 1 != t.epoch || state != "away") || t.epoch <= 0 {
        return Err("交接代次已过期或本地已有调度权".into());
    }
    if !c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM goals WHERE id=?1 AND status='paused')",
            [&t.goal],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?
    {
        return Err("接收副本必须处于暂停状态".into());
    }
    store(c, t, peer, "incoming")?;
    tx.commit().map_err(sql)
}

pub fn confirm(c: &Connection, t: &Transfer, peer: &str, receipt: &str) -> Result<(), String> {
    let tx = c.unchecked_transaction().map_err(sql)?;
    known(c, peer)?;
    let (from, to, seq) = match receipt {
        "ready" => ("frozen", "away", 1),
        "released" => ("incoming", "local", 2),
        _ => return Err("交接回执类型错误".into()),
    };
    let state:String=c.query_row("SELECT state FROM goal_custody WHERE transfer_id=?1 AND goal_id=?2 AND node_id=?3 AND epoch=?4",params![t.id,t.goal,peer,t.epoch],|r|r.get(0)).map_err(sql)?;
    if policy::revision(c, &t.goal)? != t.approved_version {
        return Err("授权已变化".into());
    }
    if state == to {
        return Ok(());
    }
    if state != from {
        return Err("回执顺序无效".into());
    }
    c.execute(
        "UPDATE goal_custody SET state=?1 WHERE transfer_id=?2",
        params![to, t.id],
    )
    .map_err(sql)?;
    c.execute(
        "UPDATE goal_transfers SET phase=?1 WHERE id=?2",
        params![to, t.id],
    )
    .map_err(sql)?;
    c.execute(
        "INSERT INTO sync_receipts VALUES(?1,?2,?3)",
        params![t.id, seq, receipt],
    )
    .map_err(sql)?;
    if to == "local" {
        c.execute("UPDATE goals SET status='active' WHERE id=?1", [&t.goal])
            .map_err(sql)?;
    }
    tx.commit().map_err(sql)
}
