/* TokenSonar · 大模型测速
 *
 * 两种模型来源：
 *   1. 已录入账号：直接复用账号保存的接口地址与凭证，并从该账号读取可选模型；
 *   2. 自定义接口：手动填写协议、地址与 API Key。
 * 发起一次流式对话，统计首 Token 延迟（TTFT）与生成吞吐（token/s）。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "@/lib/icons";
import { t, useLocale } from "@/lib/i18n";
import { api } from "@/lib/api";
import { kindInfo } from "@/lib/kinds";
import { useUi } from "@/components/ui";
import { useStore } from "@/state/store";
import type { ProviderKind, SpeedTestResult } from "@/types";

type Protocol = "openai" | "responses" | "anthropic" | "gemini";
type Mode = "account" | "custom";

const PROTOCOLS: Protocol[] = ["openai", "responses", "anthropic", "gemini"];
const MAX_TOKEN_OPTIONS = [64, 128, 256, 512, 1024];
/** 模型下拉框里代表「改为手填」的哨兵值 */
const CUSTOM_MODEL = "__custom__";

/** 厂商预设：选中后自动填入协议与接口基址，用户仍可自行修改 */
interface VendorPreset {
  kind: ProviderKind;
  protocol: Protocol;
  url: string;
}

const VENDOR_PRESETS: VendorPreset[] = [
  { kind: "deepseek", protocol: "openai", url: "https://api.deepseek.com" },
  { kind: "glm", protocol: "openai", url: "https://open.bigmodel.cn/api/paas/v4" },
  { kind: "kimi", protocol: "openai", url: "https://api.moonshot.cn" },
  { kind: "siliconflow", protocol: "openai", url: "https://api.siliconflow.cn" },
  { kind: "minimax", protocol: "openai", url: "https://api.minimaxi.com" },
  { kind: "stepfun", protocol: "openai", url: "https://api.stepfun.com" },
  { kind: "bailian", protocol: "openai", url: "https://dashscope.aliyuncs.com/compatible-mode/v1" },
  { kind: "hunyuan", protocol: "openai", url: "https://api.hunyuan.cloud.tencent.com/v1" },
  { kind: "volcengine", protocol: "openai", url: "https://ark.cn-beijing.volces.com/api/v3" },
  { kind: "mimo", protocol: "openai", url: "https://api.xiaomimimo.com/v1" },
  { kind: "ppio", protocol: "openai", url: "https://api.ppinfra.com/v3/openai" },
  { kind: "openai", protocol: "openai", url: "https://api.openai.com" },
  { kind: "anthropic", protocol: "anthropic", url: "https://api.anthropic.com" },
  { kind: "gemini", protocol: "gemini", url: "https://generativelanguage.googleapis.com" },
  { kind: "xai", protocol: "openai", url: "https://api.x.ai/v1" },
];

interface HistoryItem {
  at: number;
  source: string;
  result: SpeedTestResult;
}

function errMsg(e: unknown): string {
  if (e instanceof Error) return e.message;
  return typeof e === "string" ? e : JSON.stringify(e);
}

/** 毫秒 → 易读文本 */
function fmtMs(ms: number): string {
  if (ms >= 1000) return (ms / 1000).toFixed(2);
  return String(Math.round(ms));
}

function fmtMsUnit(ms: number): string {
  return ms >= 1000 ? "s" : "ms";
}

export function SpeedTest() {
  const locale = useLocale();
  const { toast } = useUi();
  const { state } = useStore();

  // 只有声明支持对话调用、且保存了 API Key 的账号才能直接复用测速
  const chatAccounts = useMemo(
    () => state.providers.filter((p) => kindInfo(p.kind).chat),
    [state.providers]
  );
  const accounts = useMemo(
    () => chatAccounts.filter((p) => (p.token || "").trim()),
    [chatAccounts]
  );

  const [mode, setMode] = useState<Mode>("account");
  const [accountId, setAccountId] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [modelsBusy, setModelsBusy] = useState(false);
  const modelsTicket = useRef(0);

  const [presetKind, setPresetKind] = useState("");
  const [protocol, setProtocol] = useState<Protocol>("openai");
  const [endpoint, setEndpoint] = useState("");
  const [apiKey, setApiKey] = useState("");

  const [model, setModel] = useState("");
  const [customModel, setCustomModel] = useState(false);
  const [prompt, setPrompt] = useState(() => t("speed.defaultPrompt"));
  const defaultPromptRef = useRef(prompt);
  const [maxTokens, setMaxTokens] = useState(256);
  const [running, setRunning] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const [result, setResult] = useState<SpeedTestResult | null>(null);
  const [history, setHistory] = useState<HistoryItem[]>([]);
  const timerRef = useRef<number | null>(null);

  // 默认提示词随语言切换；用户手动改过则不再覆盖
  useEffect(() => {
    const next = t("speed.defaultPrompt");
    const prev = defaultPromptRef.current;
    defaultPromptRef.current = next;
    setPrompt((cur) => (cur.trim() === prev.trim() ? next : cur));
  }, [locale]);

  // 测速期间每 100ms 刷新计时
  useEffect(() => {
    if (!running) {
      if (timerRef.current !== null) {
        window.clearInterval(timerRef.current);
        timerRef.current = null;
      }
      return;
    }
    const startedAt = Date.now();
    setElapsed(0);
    timerRef.current = window.setInterval(() => setElapsed(Date.now() - startedAt), 100);
    return () => {
      if (timerRef.current !== null) window.clearInterval(timerRef.current);
      timerRef.current = null;
    };
  }, [running]);

  // 账号列表变化时保持选中项有效
  useEffect(() => {
    if (accounts.length === 0) {
      if (accountId) setAccountId("");
      return;
    }
    if (!accounts.some((a) => a.id === accountId)) setAccountId(accounts[0].id);
  }, [accounts, accountId]);

  const loadModels = useCallback(async (id: string) => {
    const ticket = ++modelsTicket.current;
    if (!id) {
      setModels([]);
      return;
    }
    setModelsBusy(true);
    try {
      const list = await api.listProviderModels(id);
      if (ticket !== modelsTicket.current) return;
      const next = list || [];
      setModels(next);
      // 首次进入自动带上第一个模型，省一次点击；用户已填写则不覆盖
      setModel((cur) => (cur.trim() ? cur : next[0] || ""));
    } catch {
      if (ticket === modelsTicket.current) setModels([]);
    } finally {
      if (ticket === modelsTicket.current) setModelsBusy(false);
    }
  }, []);

  // 账号模式下切换账号时清空模型并读取该账号的模型列表
  useEffect(() => {
    if (mode !== "account") return;
    setModel("");
    setCustomModel(false);
    void loadModels(accountId);
  }, [mode, accountId, loadModels]);

  const account = accounts.find((a) => a.id === accountId) || null;
  const preset = VENDOR_PRESETS.find((v) => v.kind === presetKind);
  const sourceLabel =
    mode === "account"
      ? account?.name || t("speed.mode.account")
      : preset
        ? t(kindInfo(preset.kind).name)
        : t("speed.source.custom");

  function switchMode(next: Mode) {
    if (next === mode) return;
    setMode(next);
    setResult(null);
  }

  function pickPreset(kind: string) {
    setPresetKind(kind);
    const next = VENDOR_PRESETS.find((v) => v.kind === kind);
    if (!next) return;
    setProtocol(next.protocol);
    setEndpoint(next.url);
  }

  async function run() {
    if (running) return;

    const id = model.trim();
    if (!id) {
      toast(t("speed.errNoModel"), "warn");
      return;
    }

    let opts: Parameters<typeof api.speedTest>[0];
    if (mode === "account") {
      if (!account) {
        toast(t("speed.errNoAccount"), "warn");
        return;
      }
      opts = {
        providerId: account.id,
        baseUrl: null,
        apiKey: null,
        model: id,
        prompt: prompt.trim() || null,
        maxTokens,
        protocol: "openai",
      };
    } else {
      const url = endpoint.trim();
      if (!url) {
        toast(t("speed.errNoBase"), "warn");
        return;
      }
      if (!/^https?:\/\//i.test(url)) {
        toast(t("speed.errBaseFormat"), "warn");
        return;
      }
      if (!apiKey.trim()) {
        toast(t("speed.errNoKey"), "warn");
        return;
      }
      opts = {
        providerId: null,
        baseUrl: url,
        apiKey: apiKey.trim(),
        model: id,
        prompt: prompt.trim() || null,
        maxTokens,
        protocol,
      };
    }

    setRunning(true);
    setResult(null);
    try {
      const r = await api.speedTest(opts);
      setResult(r);
      setHistory((prev) => [{ at: Date.now(), source: sourceLabel, result: r }, ...prev].slice(0, 10));
    } catch (e) {
      toast(errMsg(e), "error");
    } finally {
      setRunning(false);
    }
  }

  const pickFromList = mode === "account" && !customModel && models.length > 0;
  const modelHint = modelsBusy
    ? t("speed.modelLoading")
    : models.length
      ? t("speed.modelHint", { n: models.length })
      : t("speed.modelHintEmpty");

  return (
    <div className="speed-grid">
      <div className="card speed-form">
        <div className="card-head">
          <h3>{t("view.speedtest.title")}</h3>
        </div>

        <div className="card-pad speed-form-body">
          <div className="field">
            <label>{t("speed.mode")}</label>
            <div className="segmented speed-mode">
              <button className={mode === "account" ? "is-active" : ""} onClick={() => switchMode("account")}>
                {t("speed.mode.account")}
              </button>
              <button className={mode === "custom" ? "is-active" : ""} onClick={() => switchMode("custom")}>
                {t("speed.mode.custom")}
              </button>
            </div>
          </div>

          {mode === "account" ? (
            accounts.length === 0 ? (
              <div className="speed-note speed-account-empty">
                <span>{t(chatAccounts.length ? "speed.accountNoKey" : "speed.accountEmpty")}</span>
                <button className="btn" onClick={() => switchMode("custom")}>
                  {t("speed.accountEmptyAction")}
                </button>
              </div>
            ) : (
              <div className="field">
                <label>{t("speed.account")}</label>
                <select
                  className="select"
                  value={accountId}
                  onChange={(e) => setAccountId(e.target.value)}
                >
                  {accounts.map((a) => {
                    const kindName = t(kindInfo(a.kind).name);
                    return (
                      <option key={a.id} value={a.id}>
                        {a.name && a.name !== kindName ? `${a.name} · ${kindName}` : kindName}
                      </option>
                    );
                  })}
                </select>
                <span className="hint">{t("speed.accountHint")}</span>
              </div>
            )
          ) : (
            <>
              <div className="field">
                <label>{t("speed.vendor")}</label>
                <select className="select" value={presetKind} onChange={(e) => pickPreset(e.target.value)}>
                  <option value="">{t("speed.vendor.custom")}</option>
                  {VENDOR_PRESETS.map((v) => (
                    <option key={v.kind} value={v.kind}>
                      {t(kindInfo(v.kind).name)}
                    </option>
                  ))}
                </select>
                <span className="hint">{t("speed.vendorHint")}</span>
              </div>

              <div className="field">
                <label>{t("speed.protocol")}</label>
                <select
                  className="select"
                  value={protocol}
                  onChange={(e) => setProtocol(e.target.value as Protocol)}
                >
                  {PROTOCOLS.map((p) => (
                    <option key={p} value={p}>
                      {t(`speed.protocol.${p}`)}
                    </option>
                  ))}
                </select>
                <span className="hint">{t("speed.protocolHint")}</span>
              </div>

              <div className="field">
                <label>{t("speed.baseUrl")}</label>
                <input
                  className="input"
                  value={endpoint}
                  placeholder={t(`speed.baseUrlPlaceholder.${protocol}`)}
                  onChange={(e) => {
                    setEndpoint(e.target.value);
                    setPresetKind("");
                  }}
                />
                <span className="hint">{t("speed.baseUrlHint")}</span>
              </div>

              <div className="field">
                <label>{t("speed.apiKey")}</label>
                <input
                  className="input"
                  type="password"
                  value={apiKey}
                  placeholder={t("speed.apiKeyPlaceholder")}
                  onChange={(e) => setApiKey(e.target.value)}
                  autoComplete="off"
                />
              </div>
            </>
          )}

          <div className="field">
            <label>{t("speed.model")}</label>
            <div className="field-row">
              {pickFromList ? (
                <select
                  className="select"
                  value={model}
                  onChange={(e) => {
                    if (e.target.value === CUSTOM_MODEL) {
                      setCustomModel(true);
                      return;
                    }
                    setModel(e.target.value);
                  }}
                >
                  {!models.includes(model) && model && <option value={model}>{model}</option>}
                  {models.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                  <option value={CUSTOM_MODEL}>{t("speed.modelCustom")}</option>
                </select>
              ) : (
                <input
                  className="input"
                  value={model}
                  placeholder={t("speed.modelPlaceholder")}
                  onChange={(e) => setModel(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void run();
                  }}
                />
              )}
              {mode === "account" && (
                <button
                  className="btn btn-icon"
                  title={t("speed.refreshModels")}
                  aria-label={t("speed.refreshModels")}
                  disabled={!accountId || modelsBusy}
                  onClick={() => void loadModels(accountId)}
                >
                  {modelsBusy ? <span className="spinner" /> : <Icon name="refresh" />}
                </button>
              )}
            </div>
            {customModel && mode === "account" && models.length > 0 && (
              <button
                className="speed-link"
                onClick={() => {
                  setCustomModel(false);
                  if (!models.includes(model)) setModel(models[0] || "");
                }}
              >
                {t("speed.modelPick")}
              </button>
            )}
            <span className="hint">{mode === "account" ? modelHint : t("speed.modelHintCustom")}</span>
          </div>

          <div className="field">
            <label>{t("speed.prompt")}</label>
            <textarea
              className="textarea"
              rows={3}
              value={prompt}
              placeholder={t("speed.promptPlaceholder")}
              onChange={(e) => setPrompt(e.target.value)}
            />
          </div>

          <div className="field">
            <label>{t("speed.maxTokens")}</label>
            <div className="segmented">
              {MAX_TOKEN_OPTIONS.map((n) => (
                <button
                  key={n}
                  className={maxTokens === n ? "is-active" : ""}
                  onClick={() => setMaxTokens(n)}
                >
                  {n}
                </button>
              ))}
            </div>
            <span className="hint">{t("speed.maxTokensHint")}</span>
          </div>

          <button className="btn btn-primary speed-run" onClick={() => void run()} disabled={running}>
            <Icon name={running ? "activity" : "zap"} />
            {running ? t("speed.running", { s: (elapsed / 1000).toFixed(1) }) : t("speed.run")}
          </button>
        </div>
      </div>

      <div className="speed-side">
        {result ? (
          <div className="card speed-result">
            <div className="card-head">
              <h3>{result.model}</h3>
              <div className="right">
                <span className="speed-badge">{sourceLabel}</span>
                {result.estimatedTokens && (
                  <span className="speed-badge is-warn">{t("speed.estimated")}</span>
                )}
              </div>
            </div>
            <div className="card-pad">
              <div className="speed-endpoint" title={result.endpoint}>
                {result.endpoint}
              </div>

              <div className="speed-metrics">
                <div className="speed-metric is-primary">
                  <span className="label">{t("speed.metric.ttft")}</span>
                  <strong>
                    {fmtMs(result.ttftMs)}
                    <em>{fmtMsUnit(result.ttftMs)}</em>
                  </strong>
                </div>
                <div className="speed-metric is-primary">
                  <span className="label">{t("speed.metric.throughput")}</span>
                  <strong>
                    {result.tokensPerSec.toFixed(1)}
                    <em>{t("speed.unit.tokPerSec")}</em>
                  </strong>
                </div>
                <div className="speed-metric">
                  <span className="label">{t("speed.metric.total")}</span>
                  <strong>
                    {fmtMs(result.totalMs)}
                    <em>{fmtMsUnit(result.totalMs)}</em>
                  </strong>
                </div>
                <div className="speed-metric">
                  <span className="label">{t("speed.metric.generation")}</span>
                  <strong>
                    {fmtMs(result.generationMs)}
                    <em>{fmtMsUnit(result.generationMs)}</em>
                  </strong>
                </div>
                <div className="speed-metric">
                  <span className="label">{t("speed.metric.output")}</span>
                  <strong>
                    {result.outputTokens}
                    <em>{result.estimatedTokens ? "≈" : ""}</em>
                  </strong>
                </div>
                <div className="speed-metric">
                  <span className="label">{t("speed.metric.input")}</span>
                  <strong>{result.inputTokens ?? "—"}</strong>
                </div>
              </div>

              {!result.streamed && <p className="speed-note">{t("speed.notStreamed")}</p>}

              {result.preview && (
                <>
                  <div className="speed-subtitle">{t("speed.preview")}</div>
                  <pre className="speed-preview">{result.preview}</pre>
                </>
              )}
            </div>
          </div>
        ) : (
          <div className="card speed-empty">
            <div className="speed-empty-inner">
              <Icon name="zap" />
              <h3>{t("speed.empty.title")}</h3>
              <p>{t("speed.empty.body")}</p>
            </div>
          </div>
        )}

        {history.length > 0 && (
          <div className="card speed-history">
            <div className="card-head">
              <h3>{t("speed.history")}</h3>
            </div>
            <div className="table-wrap">
              <table className="data">
                <thead>
                  <tr>
                    <th>{t("speed.col.time")}</th>
                    <th>{t("speed.col.model")}</th>
                    <th>{t("speed.col.source")}</th>
                    <th className="num">{t("speed.col.ttft")}</th>
                    <th className="num">{t("speed.col.speed")}</th>
                  </tr>
                </thead>
                <tbody>
                  {history.map((h, i) => (
                    <tr key={`${h.at}-${i}`}>
                      <td>
                        {new Date(h.at).toLocaleTimeString(undefined, {
                          hour: "2-digit",
                          minute: "2-digit",
                          second: "2-digit",
                        })}
                      </td>
                      <td>{h.result.model}</td>
                      <td>{h.source}</td>
                      <td className="num">
                        {fmtMs(h.result.ttftMs)}
                        {fmtMsUnit(h.result.ttftMs)}
                      </td>
                      <td className="num">{h.result.tokensPerSec.toFixed(1)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
