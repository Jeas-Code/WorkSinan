import { useEffect, useState } from "react";
import { Loader2, Save } from "lucide-react";
import { api } from "../../lib/api";
import { useTauriEvent } from "../../lib/useTauriEvent";
import type { Bootstrap, SchedulerStatus, ToastTone } from "../../lib/types";
import { errText } from "../../lib/utils";
import {
  Field,
  inputClass,
  PrimaryButton,
  SectionCard,
  Toggle,
} from "../../components/ui";

export function SchedulerSection({
  bootstrap,
  refreshBootstrap,
  notify,
}: {
  bootstrap: Bootstrap;
  refreshBootstrap: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [schedulerEnabled, setSchedulerEnabled] = useState(
    bootstrap.scheduler.enabled,
  );
  const [intervalSeconds, setIntervalSeconds] = useState(
    bootstrap.scheduler.intervalSeconds,
  );
  const [maxConcurrency, setMaxConcurrency] = useState(
    bootstrap.scheduler.maxConcurrency,
  );
  const [autoContextLimit, setAutoContextLimit] = useState(
    bootstrap.scheduler.autoContextLimit ?? 3,
  );
  const [defaultTimeoutSeconds, setDefaultTimeoutSeconds] = useState(
    bootstrap.scheduler.defaultTimeoutSeconds ?? 1800,
  );
  const [autoExtractMeetingTodos, setAutoExtractMeetingTodos] = useState(
    bootstrap.scheduler.autoExtractMeetingTodos ?? false,
  );
  const [savingScheduler, setSavingScheduler] = useState(false);
  const [schedulerStatus, setSchedulerStatus] = useState<SchedulerStatus | null>(null);

  useEffect(() => {
    setSchedulerEnabled(bootstrap.scheduler.enabled);
    setIntervalSeconds(bootstrap.scheduler.intervalSeconds);
    setMaxConcurrency(bootstrap.scheduler.maxConcurrency);
    setAutoContextLimit(bootstrap.scheduler.autoContextLimit ?? 3);
    setDefaultTimeoutSeconds(bootstrap.scheduler.defaultTimeoutSeconds ?? 1800);
    setAutoExtractMeetingTodos(
      bootstrap.scheduler.autoExtractMeetingTodos ?? false,
    );
  }, [
    bootstrap.scheduler.enabled,
    bootstrap.scheduler.intervalSeconds,
    bootstrap.scheduler.maxConcurrency,
    bootstrap.scheduler.autoContextLimit,
    bootstrap.scheduler.defaultTimeoutSeconds,
    bootstrap.scheduler.autoExtractMeetingTodos,
  ]);

  useEffect(() => {
    api
      .getSchedulerStatus()
      .then(setSchedulerStatus)
      .catch(() => undefined);
  }, []);

  useTauriEvent<SchedulerStatus>("scheduler-status", setSchedulerStatus);

  const saveScheduler = async () => {
    setSavingScheduler(true);
    try {
      await api.updateScheduler(
        schedulerEnabled,
        Math.max(10, intervalSeconds),
        Math.max(1, maxConcurrency),
        {
          autoContextLimit: Math.max(0, Math.min(10, autoContextLimit)),
          defaultTimeoutSeconds: Math.max(0, defaultTimeoutSeconds),
          autoExtractMeetingTodos,
        },
      );
      await refreshBootstrap();
      notify("主动巡检与自治参数已保存", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSavingScheduler(false);
    }
  };

  return (
    <SectionCard
      title="主动工作引擎"
      description="定时扫描待办与定时触发器，自动召回相关知识、智能路由 CLI 工具并执行超时熔断与验收重试"
    >
      <div className="grid grid-cols-3 gap-4">
        <div className="flex flex-col justify-end pb-2">
          <Toggle
            checked={schedulerEnabled}
            onChange={setSchedulerEnabled}
            label="启用主动巡检"
          />
        </div>
        <Field label="巡检周期（秒）" hint="最小 10">
          <input
            type="number"
            min={10}
            value={intervalSeconds}
            onChange={(event) =>
              setIntervalSeconds(Number(event.target.value) || 60)
            }
            className={inputClass}
          />
        </Field>
        <Field label="最大并发任务数">
          <input
            type="number"
            min={1}
            max={8}
            value={maxConcurrency}
            onChange={(event) =>
              setMaxConcurrency(Number(event.target.value) || 1)
            }
            className={inputClass}
          />
        </Field>
      </div>
      <div className="mt-4 grid grid-cols-3 gap-4 border-t border-slate-100 pt-4">
        <Field label="FTS5 自动召回文档数" hint="0 表示关闭">
          <input
            type="number"
            min={0}
            max={10}
            value={autoContextLimit}
            onChange={(event) =>
              setAutoContextLimit(Math.max(0, Number(event.target.value) || 0))
            }
            className={inputClass}
          />
        </Field>
        <Field label="CLI 默认超时熔断（秒）" hint="0 表示不限">
          <input
            type="number"
            min={0}
            step={60}
            value={defaultTimeoutSeconds}
            onChange={(event) =>
              setDefaultTimeoutSeconds(
                Math.max(0, Number(event.target.value) || 0),
              )
            }
            className={inputClass}
          />
        </Field>
        <div className="flex flex-col justify-end pb-2">
          <Toggle
            checked={autoExtractMeetingTodos}
            onChange={setAutoExtractMeetingTodos}
            label="新会议纪要自动提取待办"
          />
        </div>
      </div>
      <div className="mt-3 rounded-xl border border-slate-200 bg-slate-50/60 px-4 py-3 text-[11px] text-slate-500">
        {schedulerStatus && !schedulerStatus.enabled ? (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
              已暂停
            </span>
            <span>
              {schedulerStatus.lastPatrolAt
                ? `上次巡检：${schedulerStatus.lastPatrolAt}`
                : "尚未执行巡检"}
            </span>
            <span>启用并保存后按周期恢复巡检</span>
          </div>
        ) : schedulerStatus?.lastPatrolAt ? (
          <>
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
              <span>上次巡检：{schedulerStatus.lastPatrolAt}</span>
              <span>待办 {schedulerStatus.scanned}</span>
              <span>派发 {schedulerStatus.dispatched}</span>
              <span>跳过 {schedulerStatus.skipped.length}</span>
              {schedulerStatus.nextRunAt ? (
                <span>下次巡检：{schedulerStatus.nextRunAt}</span>
              ) : null}
            </div>
            {schedulerStatus.skipped.length > 0 ? (
              <ul className="mt-2 space-y-1 border-t border-slate-200/70 pt-2">
                {schedulerStatus.skipped.slice(0, 6).map((skip) => (
                  <li key={skip.taskId} className="truncate">
                    · {skip.title}：{skip.reason}
                  </li>
                ))}
              </ul>
            ) : null}
          </>
        ) : (
          <span>尚未执行巡检，启用后按周期运行并在此显示结果</span>
        )}
      </div>
      <div className="mt-3 flex justify-end">
        <PrimaryButton onClick={() => void saveScheduler()} disabled={savingScheduler}>
          {savingScheduler ? (
            <Loader2 size={13} className="animate-spin" />
          ) : (
            <Save size={13} />
          )}
          保存巡检与自治设置
        </PrimaryButton>
      </div>
    </SectionCard>
  );
}
