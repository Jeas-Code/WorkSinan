import { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cloud,
  Database,
  Loader2,
  PlugZap,
  Save,
} from "lucide-react";
import { api } from "../../lib/api";
import type {
  CloudLlmConfig,
  EmbeddingIndexStatus,
  ToastTone,
} from "../../lib/types";
import { errText } from "../../lib/utils";
import {
  inputClass,
  PrimaryButton,
  SecondaryButton,
  SectionCard,
} from "../../components/ui";

export function CloudLlmSection({
  notify,
}: {
  notify: (message: string, tone?: ToastTone) => void;
}) {
  const [config, setConfig] = useState<CloudLlmConfig | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [embeddingModel, setEmbeddingModel] = useState("");
  const [fastModel, setFastModel] = useState("");
  const [reasoningModel, setReasoningModel] = useState("");
  const [visionModel, setVisionModel] = useState("");
  const [showTiers, setShowTiers] = useState(false);
  const [embedStatus, setEmbedStatus] = useState<EmbeddingIndexStatus | null>(null);

  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [syncing, setSyncing] = useState(false);

  const load = useCallback(async () => {
    try {
      const [cfg, status] = await Promise.all([
        api.getCloudLlmConfig(),
        api.getEmbeddingStatus(),
      ]);
      setConfig(cfg);
      setBaseUrl(cfg.baseUrl);
      setModel(cfg.model);
      setEmbeddingModel(cfg.embeddingModel);
      setFastModel(cfg.fastModel ?? "");
      setReasoningModel(cfg.reasoningModel ?? "");
      setVisionModel(cfg.visionModel ?? "");
      if (cfg.fastModel || cfg.reasoningModel || cfg.visionModel) {
        setShowTiers(true);
      }
      setEmbedStatus(status);
    } catch {
      // 读取失败不阻断设置页
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const buildPayload = () => ({
    baseUrl: baseUrl.trim(),
    model: model.trim(),
    apiKey: apiKey.trim() || null,
    embeddingModel: embeddingModel.trim() || null,
    fastModel: fastModel.trim(),
    reasoningModel: reasoningModel.trim(),
    visionModel: visionModel.trim(),
  });

  const handleSave = async () => {
    setSaving(true);
    try {
      const saved = await api.saveCloudLlmConfig(buildPayload());
      setConfig(saved);
      setApiKey("");
      notify("云端大模型配置已保存（密钥仅存本机工作区）", "success");
      setEmbedStatus(await api.getEmbeddingStatus());
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    try {
      // 若表单有未保存输入先保存再测
      if (
        baseUrl.trim() !== (config?.baseUrl ?? "") ||
        model.trim() !== (config?.model ?? "") ||
        apiKey.trim() !== "" ||
        fastModel.trim() !== (config?.fastModel ?? "") ||
        reasoningModel.trim() !== (config?.reasoningModel ?? "") ||
        visionModel.trim() !== (config?.visionModel ?? "")
      ) {
        const saved = await api.saveCloudLlmConfig(buildPayload());
        setConfig(saved);
        setApiKey("");
      }
      const res = await api.testCloudLlmConnection();
      notify(`连接成功（${res.model} · ${res.latencyMs}ms）：${res.reply}`, "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setTesting(false);
    }
  };

  const handleSyncEmbeddings = async () => {
    setSyncing(true);
    try {
      if (embeddingModel.trim() !== (config?.embeddingModel ?? "")) {
        await api.saveCloudLlmConfig(buildPayload());
      }
      const res = await api.syncDocEmbeddings();
      notify(
        `语义索引完成：新增 ${res.newlyIndexed} 篇，跳过未变更 ${res.skippedUnchanged} 篇（共 ${res.totalIndexed}/${res.totalDocs}）`,
        "success",
      );
      setEmbedStatus(await api.getEmbeddingStatus());
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setSyncing(false);
    }
  };

  return (
    <SectionCard
      title="云端大模型与语义检索（司南参谋认知引擎）"
      description="配置兼容 OpenAI 协议的云端模型（如阿里云百炼 DashScope / DeepSeek / OpenAI），用于秒级工作复盘、主动优化建议与混合语义检索"
      actions={
        config?.configured ? (
          <span className="inline-flex items-center gap-1 rounded-md bg-emerald-50 px-2 py-1 text-[10.5px] font-medium text-emerald-700">
            <CheckCircle2 size={12} /> 已就绪
          </span>
        ) : (
          <span className="inline-flex items-center gap-1 rounded-md bg-slate-100 px-2 py-1 text-[10.5px] text-slate-500">
            <Cloud size={12} /> 未配置
          </span>
        )
      }
    >
      <div className="space-y-3">
        <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
          <label className="text-xs font-medium text-slate-600">服务地址</label>
          <input
            value={baseUrl}
            onChange={(e) => setBaseUrl(e.target.value)}
            placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"
            className={inputClass}
          />
        </div>
        <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
          <label className="text-xs font-medium text-slate-600">模型名称</label>
          <input
            value={model}
            onChange={(e) => setModel(e.target.value)}
            placeholder="deepseek-v4.1-flash-1017"
            className={inputClass}
          />
        </div>
        <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
          <label className="text-xs font-medium text-slate-600">访问密钥</label>
          <input
            type="password"
            value={apiKey}
            onChange={(e) => setApiKey(e.target.value)}
            placeholder={config?.hasApiKey ? "已配置；留空保留" : "请输入 API Key（sk-...）"}
            autoComplete="off"
            className={inputClass}
          />
        </div>
        <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
          <label className="text-xs font-medium text-slate-600">
            向量模型 <span className="font-normal text-slate-400">（可选）</span>
          </label>
          <input
            value={embeddingModel}
            onChange={(e) => setEmbeddingModel(e.target.value)}
            placeholder="例如 text-embedding-v3（留空则仅使用本地 FTS5 检索）"
            className={inputClass}
          />
        </div>

        <div className="rounded-lg border border-slate-200/70 bg-slate-50/50 px-3 py-2">
          <button
            type="button"
            onClick={() => setShowTiers((v) => !v)}
            className="flex w-full items-center justify-between text-left text-xs font-medium text-slate-600 hover:text-slate-900"
          >
            <span>模型分层路由（可选，留空自动回退主模型）</span>
            {showTiers ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </button>
          {showTiers ? (
            <div className="mt-2.5 space-y-2.5">
              <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
                <label className="text-xs text-slate-600">轻量模型</label>
                <input
                  value={fastModel}
                  onChange={(e) => setFastModel(e.target.value)}
                  placeholder="例如 qwen-turbo（会议纪要提炼、SOP 蒸馏、轻量任务）"
                  className={inputClass}
                />
              </div>
              <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
                <label className="text-xs text-slate-600">推理模型</label>
                <input
                  value={reasoningModel}
                  onChange={(e) => setReasoningModel(e.target.value)}
                  placeholder="例如 deepseek-r1（深度复盘、架构评审、里程碑终审）"
                  className={inputClass}
                />
              </div>
              <div className="grid items-center gap-2 sm:grid-cols-[110px_1fr]">
                <label className="text-xs text-slate-600">视觉模型</label>
                <input
                  value={visionModel}
                  onChange={(e) => setVisionModel(e.target.value)}
                  placeholder="例如 qwen-vl-max（图片附件理解、图片 OCR）"
                  className={inputClass}
                />
              </div>
            </div>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
          <p className="text-[11px] text-slate-400">
            密钥保存在本地 <code className="text-slate-500">config/cloud_llm.json</code>，绝不上传第三方。
            {embedStatus && embedStatus.totalDocs > 0
              ? ` 当前向量索引：${embedStatus.indexedDocs} / ${embedStatus.totalDocs} 篇文档。`
              : ""}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            {embeddingModel.trim() ? (
              <SecondaryButton
                onClick={() => void handleSyncEmbeddings()}
                disabled={syncing}
              >
                {syncing ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Database size={13} />
                )}
                增量构建语义索引
              </SecondaryButton>
            ) : null}
            <SecondaryButton onClick={() => void handleTest()} disabled={testing}>
              {testing ? <Loader2 size={13} className="animate-spin" /> : <PlugZap size={13} />}
              测试连接
            </SecondaryButton>
            <PrimaryButton onClick={() => void handleSave()} disabled={saving}>
              {saving ? <Loader2 size={13} className="animate-spin" /> : <Save size={13} />}
              保存配置
            </PrimaryButton>
          </div>
        </div>
      </div>
    </SectionCard>
  );
}
