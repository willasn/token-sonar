/* TokenSonar · 复制连接信息
 *
 * 把一个账号的 API Key / 请求地址 / 可选模型 ID 整理成可复制的内容。
 * 只认可用于模型调用的 API Key（登录会话、AK/SK、系统令牌都不算），
 * 只负责展示与复制，不修改账号配置。
 */
import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { providerInference, providerInfo } from "../lib/kinds";
import { copyCredentials, maskCredential } from "../lib/credentials";
import { t } from "../lib/i18n";
import { Icon } from "../lib/icons";
import { useUi } from "./ui";
import type { ApiKeyInfo, ProviderConfig } from "../types";

/** 优先用异步剪贴板；失败或不可用时退化为隐藏 textarea + execCommand */
async function writeClipboard(text: string): Promise<void> {
  let firstError: unknown = null;
  if (navigator.clipboard && navigator.clipboard.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch (e) {
      firstError = e;
    }
  }
  const el = document.createElement("textarea");
  el.value = text;
  el.setAttribute("readonly", "");
  el.style.position = "fixed";
  el.style.opacity = "0";
  document.body.appendChild(el);
  el.focus();
  el.select();
  const ok = document.execCommand("copy");
  document.body.removeChild(el);
  if (!ok) throw firstError || new Error("clipboard unavailable");
}

export function CopyConnection({ provider }: { provider: ProviderConfig }) {
  const { toast } = useUi();
  const info = providerInfo(provider);
  // New API 等渠道可通过平台接口读到站点令牌（完整 Key 只在本次弹窗内使用）
  const [siteKeys, setSiteKeys] = useState<ApiKeyInfo[]>([]);
  // 连接信息只关心模型 API Key，其它凭证类型一律不展示；站点令牌优先
  const keys = useMemo(() => {
    const out: { id: string; label: string; value: string }[] = [];
    const seen = new Set<string>();
    for (const k of siteKeys) {
      const value = (k.secret || "").trim();
      if (!value || seen.has(value)) continue;
      seen.add(value);
      out.push({ id: k.id, label: k.name?.trim() || t("detail.defaultName"), value });
    }
    for (const c of copyCredentials(provider)) {
      if (c.type !== "api" || !c.value || seen.has(c.value)) continue;
      seen.add(c.value);
      out.push({ id: c.id, label: c.label, value: c.value });
    }
    return out;
  }, [provider, siteKeys]);
  const primary = keys[0] || null;
  const conn = useMemo(() => providerInference(provider), [provider]);

  const [models, setModels] = useState<string[]>([]);
  const [modelsBusy, setModelsBusy] = useState(true);
  const [model, setModel] = useState("");

  useEffect(() => {
    let alive = true;
    api
      .listProviderTokens(provider.id)
      .then((list) => {
        if (alive) setSiteKeys(list || []);
      })
      .catch(() => {
        if (alive) setSiteKeys([]);
      });
    return () => {
      alive = false;
    };
  }, [provider.id]);

  useEffect(() => {
    let alive = true;
    setModelsBusy(true);
    api
      .listProviderModels(provider.id)
      .then((list) => {
        if (!alive) return;
        const next = list || [];
        setModels(next);
        setModel((cur) => cur.trim() || next[0] || "");
      })
      .catch(() => {
        if (alive) setModels([]);
      })
      .finally(() => {
        if (alive) setModelsBusy(false);
      });
    return () => {
      alive = false;
    };
  }, [provider.id]);

  async function copyText(text: string, okMessage = t("common.copyOk")): Promise<void> {
    const value = String(text || "").trim();
    if (!value) {
      toast(t("common.nothingToCopy"), "error");
      return;
    }
    try {
      await writeClipboard(value);
      toast(okMessage, "ok");
    } catch {
      toast(t("common.copyFail"), "error");
    }
  }

  function copyAll(): void {
    const lines: string[] = [];
    if (primary?.value) lines.push(`${t("copy.key")}: ${primary.value}`);
    if (conn) lines.push(`${t("copy.baseUrl")}: ${conn.base}`);
    if (model.trim()) lines.push(`${t("copy.model")}: ${model.trim()}`);
    if (!lines.length) {
      toast(t("common.nothingToCopy"), "error");
      return;
    }
    void copyText(lines.join("\n"), t("copy.copiedAll"));
  }

  return (
    <div className="copy-conn">
      <div className="copy-row">
        <span className="copy-label">{t("copy.credential")}</span>
        <div className="copy-main">
          {keys.length ? (
            keys.map((k) => (
              <div className="copy-line" key={k.id}>
                {keys.length > 1 ? <span className="copy-key-name">{k.label}</span> : null}
                <span className="copy-text">{maskCredential(k.value)}</span>
                <button
                  className="copy-btn"
                  title={t("common.copy")}
                  onClick={() => void copyText(k.value || "")}
                >
                  <Icon name="copy" />
                </button>
              </div>
            ))
          ) : (
            <>
              <div className="copy-line">
                <span className="copy-text is-empty">{t("copy.noKey")}</span>
              </div>
              <span className="copy-sub">{t("copy.noKeyHint")}</span>
            </>
          )}
        </div>
      </div>

      <div className="copy-row">
        <span className="copy-label">{t("copy.baseUrl")}</span>
        <div className="copy-main">
          <div className="copy-line">
            {conn ? (
              <>
                <span className="copy-text">{conn.base}</span>
                <button
                  className="copy-btn"
                  title={t("common.copy")}
                  onClick={() => void copyText(conn.base)}
                >
                  <Icon name="copy" />
                </button>
              </>
            ) : (
              <span className="copy-text is-empty">{t("copy.noBaseUrl")}</span>
            )}
          </div>
          {conn ? (
            <span className="copy-sub">
              {t("copy.protocol." + conn.protocol)}
              {conn.note ? " · " + t(conn.note) : ""}
            </span>
          ) : info.inferenceHint && info.inferenceHint !== "copy.noBaseUrl" ? (
            <span className="copy-sub">{t(info.inferenceHint)}</span>
          ) : null}
        </div>
      </div>

      <div className="copy-row">
        <span className="copy-label">{t("copy.model")}</span>
        <div className="copy-main">
          {modelsBusy ? (
            <div className="copy-line">
              <span className="copy-text is-empty">{t("copy.modelLoading")}</span>
            </div>
          ) : model ? (
            <div className="copy-line">
              <select
                className="copy-select"
                value={model}
                title={t("copy.model")}
                onChange={(e) => setModel(e.target.value)}
              >
                {models.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
              <button
                className="copy-btn"
                title={t("common.copy")}
                onClick={() => void copyText(model)}
              >
                <Icon name="copy" />
              </button>
            </div>
          ) : (
            <div className="copy-line">
              <span className="copy-text is-empty">{t("copy.noModel")}</span>
            </div>
          )}
        </div>
      </div>

      <div className="copy-actions">
        <span className="copy-note">{t("copy.maskHint")}</span>
        <button className="btn btn-primary" onClick={copyAll}>
          <Icon name="copy" />
          {t("copy.copyAll")}
        </button>
      </div>
    </div>
  );
}
