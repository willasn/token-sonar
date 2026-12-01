/* TokenSonar · 大模型测速
 *
 * 选择厂商自动填入接口地址（可自行修改），发起一次流式对话，
 * 统计首 Token 延迟（TTFT）与生成吞吐（token/s）。
 */
import { useEffect, useRef, useState } from "react";
import { Icon } from "@/lib/icons";
import { t, useLocale } from "@/lib/i18n";
import { api } from "@/lib/api";
import { kindInfo } from "@/lib/kinds";
import { useUi } from "@/components/ui";
import type { ProviderKind, SpeedTestResult } from "@/types";

type Protocol = "openai" | "responses" | "anthropic" | "gemini";

const PROTOCOLS: Protocol[] = ["openai", "responses", "anthropic", "gemini"];
const MAX_TOKEN_OPTIONS = [64, 128, 256, 512, 1024];

/** 厂商预设：选中后自动填入协议与完整端点，用户仍可自行修改 */
interface VendorPreset {
  kind: ProviderKind;
  protocol: Protocol;
  url: string;
}

const VENDOR_PRESETS: VendorPreset[] = [
  { kind: "deepseek", protocol: "openai", url: "https://api.deepseek.com/chat/completions" },
  { kind: "glm", protocol: "openai", url: "https://open.bigmodel.cn/api/paas/v4/chat/completions" },
  { kind: "kimi", protocol: "openai", url: "https://api.moonshot.cn/v1/chat/completions" },
  { kind: "siliconflow", protocol: "openai", url: "https://api.siliconflow.cn/v1/chat/completions" },
  { kind: "minimax", protocol: "openai", url: "https://api.minimaxi.com/v1/chat/completions" },
  { kind: "stepfun", protocol: "openai", url: "https://api.stepfun.com/v1/chat/completions" },
  { kind: "bailian", protocol: "openai", url: "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions" },
  { kind: "hunyuan", protocol: "openai", url: "https://api.hunyuan.cloud.tencent.com/v1/chat/completions" },
  { kind: "volcengine", protocol: "openai", url: "https://ark.cn-beijing.volces.com/api/v3/chat/completions" },
  { kind: "mimo", protocol: "openai", url: "https://api.xiaomimimo.com/v1/chat/completions" },
  { kind: "ppio", protocol: "openai", url: "https://api.ppinfra.com/v3/openai/chat/completions" },
  { kind: "openai", protocol: "openai", url: "https://api.openai.com/v1/chat/completions" },
  { kind: "anthropic", protocol: "anthropic", url: "https://api.anthropic.com/v1/messages" },
  { kind: "gemini", protocol: "gemini", url: "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse" },
  { kind: "xai", protocol: "openai", url: "https://api.x.ai/v1/chat/completions" },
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

  const [vendor, setVendor] = useState<string>("");
  const [protocol, setProtocol] = useState<Protocol>("openai");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [model, setModel] = useState("");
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

  // 测速期间每秒刷新计时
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

  const preset = VENDOR_PRESETS.find((v) => v.kind === vendor);
  const sourceLabel = preset ? t(kindInfo(preset.kind).name) : t("speed.source.custom");

  function pickVendor(kind: string) {
    setVendor(kind);
    const next = VENDOR_PRESETS.find((v) => v.kind === kind);
    if (!next) return;
    setProtocol(next.protocol);
    setBaseUrl(next.url);
  }

  async function run() {
    if (running) return;

    const id = model.trim();
    if (!id) {
      toast(t("speed.errNoModel"), "warn");
      return;
    }
    const url = baseUrl.trim();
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

    setRunning(true);
    setResult(null);
    try {
      const r = await api.speedTest({
        providerId: null,
        baseUrl: url,
        apiKey: apiKey.trim(),
        model: id,
        prompt: prompt.trim() || null,
        maxTokens,
        protocol,
      });
      setResult(r);
      setHistory((prev) => [{ at: Date.now(), source: sourceLabel, result: r }, ...prev].slice(0, 10));
      if (!r.streamed) toast(t("speed.notStreamed"), "warn");
      else if (r.estimatedTokens) toast(t("speed.estimated"), "info");
    } catch (e) {
      toast(errMsg(e), "error");
    } finally {
      setRunning(false);
    }
  }

  return (
    <div className="speed-grid">
      <div className="card speed-form">
        <div className="card-head">
          <h3>{t("view.speedtest.title")}</h3>
        </div>

        <div className="card-pad speed-form-body">
          <div className="field">
            <label>{t("speed.vendor")}</label>
            <select className="select" value={vendor} onChange={(e) => pickVendor(e.target.value)}>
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
              value={baseUrl}
              placeholder={t(`speed.baseUrlPlaceholder.${protocol}`)}
              onChange={(e) => {
                setBaseUrl(e.target.value);
                setVendor("");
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

          <div className="field">
            <label>{t("speed.model")}</label>
            <input
              className="input"
              value={model}
              placeholder={t("speed.modelPlaceholder")}
              onChange={(e) => setModel(e.target.value)}
            />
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
