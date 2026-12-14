/* TokenSonar · 可复制的账号凭证
 *
 * 把「主凭证 + 手动录入的 Key」整理成统一列表，供复制连接信息弹窗使用；
 * 展示规则与详情页 Keys 表保持一致。主凭证缺失时保留一条占位，便于提示用户去编辑。
 */
import { credentialType, providerInfo } from "./kinds";
import { t } from "./i18n";
import type { ProviderConfig } from "../types";

export type CopyCredentialType = "api" | "aksk" | "system" | "login";

export interface CopyCredential {
  id: string;
  /** 展示名称（凭证名 / 手动 Key 名） */
  label: string;
  type: CopyCredentialType;
  /** 可直接写入剪贴板的完整值；空表示当前没有可用凭证 */
  value: string | null;
  /** 补充说明（i18n key） */
  noteKey?: string;
}

/** 主凭证 + 手动录入 Key；按完整值去重，避免同一 Key 出现两次 */
export function copyCredentials(p: ProviderConfig): CopyCredential[] {
  const info = providerInfo(p);
  const out: CopyCredential[] = [];
  const seen = new Set<string>();
  const defaultName = p.credentialName?.trim() || t("detail.defaultName");
  const mode = p.accessMode || (p.sessionToken || p.platformToken ? "login" : "api");

  if (mode === "login") {
    out.push({
      id: "session_" + p.id,
      label: defaultName,
      type: "login",
      value: null,
      noteKey: "copy.loginKeyHint",
    });
  } else if (info.akSk) {
    const accessKeyId = (p.accessKeyId || "").trim();
    const secret = (p.accessKeySecret || "").trim();
    const value = accessKeyId && secret ? `${accessKeyId} / ${secret}` : accessKeyId || secret || null;
    out.push({
      id: "credential_" + p.id,
      label: defaultName,
      type: "aksk",
      value,
      noteKey: value ? "copy.akskHint" : "copy.noKeyHint",
    });
    if (value) seen.add(value);
  } else {
    const value = (p.token || "").trim() || null;
    out.push({
      id: "credential_" + p.id,
      label: defaultName,
      type: credentialType(info),
      value,
      noteKey: value ? undefined : "copy.noKeyHint",
    });
    if (value) seen.add(value);
  }

  // 登录 / AK/SK 账号也可能保留着之前填写的 API Key，一并作为可选项列出
  const savedToken = (p.token || "").trim();
  if (savedToken && !seen.has(savedToken)) {
    seen.add(savedToken);
    out.push({
      id: "token_" + p.id,
      label: t("copy.savedApiKey"),
      type: "api",
      value: savedToken,
      noteKey: "copy.savedApiKeyHint",
    });
  }

  (p.apiKeys || []).forEach((k, i) => {
    const value = (k.secret || "").trim();
    if (!value || seen.has(value)) return;
    seen.add(value);
    out.push({
      id: k.id || `manual_${i}`,
      label: k.name?.trim() || t("detail.defaultName"),
      type: k.keyType || "api",
      value,
    });
  });

  return out;
}

/** 脱敏展示：与详情页 Keys 表保持同样的 3 + **** + 4 规则 */
export function maskCredential(value: string | null): string {
  if (!value) return "";
  return value
    .split(" / ")
    .map((part) => {
      const s = part.trim();
      if (!s) return "";
      if (s.length <= 4) return "****";
      if (s.length <= 8) return s.slice(0, 2) + "****" + s.slice(-2);
      return s.slice(0, 3) + "****" + s.slice(-4);
    })
    .filter(Boolean)
    .join(" / ");
}
