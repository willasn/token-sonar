/* TokenSonar · 厂商类型元数据表
 *
 * 前端所有厂商类型分支都必须查这张表（KIND_INFO / MODES_BY_KIND / MODE_INFO），
 * 禁止写 `kind === "deepseek" ? A : B` 的二元判断。
 * 新增渠道类型时：后端 models.rs 加变体 + 本文件加一项 + providers 适配器。
 */
import type { ProviderConfig, ProviderKind, UsageSnapshot } from "../types";

export interface KindField {
  label: string;
  hint?: string;
  placeholder?: string;
}

/** 模型调用协议：决定完整端点如何拼接 */
export type InferenceProtocol = "openai" | "anthropic" | "gemini";

/** 厂商的推理接入信息（与「管理 / 账单接口地址」区分） */
export interface InferenceInfo {
  protocol: InferenceProtocol;
  /** 固定推理基址；缺省时使用账号里填写的站点地址 */
  base?: string;
  /** 基址需要追加的路径，例如 /v1；已包含时不重复追加 */
  suffix?: string;
  /** 补充说明（i18n key） */
  note?: string;
}

export interface KindInfo {
  /** i18n key：类型名 */
  name: string;
  /** i18n key：类型说明 */
  desc: string;
  icon: string;
  /** 厂商官方 logo（ui/public/logos/ 下本地资源）；加载失败时回退字母图标 */
  logo?: string;
  accent: string;
  chip: string;
  /** 列表卡片用的类型标签 i18n key */
  kindLabel: string;
  /** 详情页用的类型标签 i18n key */
  detailLabel: string;
  /** 官方厂商：站点地址即官方接口地址，可留空走默认值 */
  official: boolean;
  /** 厂商归属地区：国内（缺省）/ 国际，添加账号时按此分两个大类 */
  region?: "cn" | "intl";
  /** 暂不支持：卡片置灰、不可选择，仅作占位展示 */
  unsupported?: boolean;
  /** 卡片左上角「控制台」入口地址；空串表示用用户填写的站点地址 */
  console: string;
  url: KindField;
  api: KindField;
  /** 该渠道或套餐实际支持的接入方式；缺省取 MODES_BY_KIND */
  modes?: AccessModeKey[];
  /** 登录模式的凭证字段（仅 DeepSeek 与百炼个人版有） */
  login?: KindField;
  /** 登录模式点击「登录获取」时调用的后端命令（表驱动，避免按类型写分支） */
  loginCommand?: "start_deepseek_login" | "start_bailian_login";
  /** 登录失败提示里的平台名（i18n key） */
  loginTarget?: string;
  /** 支持 OpenAI 兼容对话调用（测速可选该渠道） */
  chat?: boolean;
  /** 模型推理地址；缺省表示没有可统一给出的请求地址 */
  inference?: InferenceInfo;
  /** 缺少推理地址时的说明（i18n key） */
  inferenceHint?: string;
  /** 中转站额度是站点积分，需要货币 / 换算比设置 */
  currencyFields?: boolean;
  /** 该渠道用 Access Key ID + Secret Key 双字段签名鉴权 */
  akSk?: boolean;
  accessKeyIdLabel?: string;
  accessKeySecretLabel?: string;
  /** 仅提供账户余额分项，不提供服务端逐日或模型用量 */
  balanceOnly?: boolean;
  /** 同一类厂商的凭证既可能是按量余额、也可能是套餐额度，按快照实际数据决定详情页视图 */
  dualAccountView?: boolean;
  /** 提供当月已出账账单，不是日用量或累计用量接口 */
  billingUsage?: boolean;
  /** 推理与账单双源，负数表示未读取到该维度 */
  independentUsageSources?: boolean;
  usageScope?: string;
  /** 接入凭证在 Keys 中的分类，缺省为 API Key */
  credentialType?: "api" | "system";
  plans?: { key: NonNullable<ProviderConfig["planType"]>; label: string }[];
  quotaOnly?: boolean;
  /** 额度窗口只有百分比（无已用 / 总量），详情页不展示「已用 x / 上限 y」 */
  percentQuota?: boolean;
  /** 额度窗口单位随模型不同（次数 / Token / 张），不使用 Credits 文案 */
  windowUnit?: boolean;
  cliUsage?: boolean;
  planHint?: string;
}

export const KIND_INFO: Record<ProviderKind, KindInfo> = {
  hunyuan: {
    name: "kind.hunyuan.name",
    desc: "kind.hunyuan.desc",
    icon: "HY",
    logo: "/logos/hunyuan.svg",
    accent: "#0052d9",
    chip: "chip-accent",
    kindLabel: "providers.kindHunyuan",
    detailLabel: "detail.kindHunyuan",
    official: true,
    console: "https://console.cloud.tencent.com/tokenhub",
    url: { label: "form.apiUrl", hint: "form.hunyuanUrlHint", placeholder: "https://tokenhub.tencentcloudapi.com" },
    api: { label: "form.accessKey", hint: "form.hunyuanAkHint", placeholder: "AKIDxxxxxxxxxxxxxxxx" },
    akSk: true,
    accessKeyIdLabel: "form.secretId",
    accessKeySecretLabel: "form.secretKey",
    usageScope: "usage.hunyuanScope",
    inference: { protocol: "openai", base: "https://api.hunyuan.cloud.tencent.com/v1" },
  },
  bailian: {
    name: "kind.bailian.name",
    desc: "kind.bailian.desc",
    icon: "ALI",
    logo: "/logos/bailian.png",
    accent: "#ff6a00",
    chip: "chip-accent",
    kindLabel: "providers.kindBailian",
    detailLabel: "detail.kindBailian",
    official: true,
    console: "https://bailian.console.aliyun.com/",
    url: { label: "form.apiUrl", hint: "form.bailianUrlHint", placeholder: "https://business.aliyuncs.com" },
    api: { label: "form.accessKey", hint: "form.bailianAkHint", placeholder: "LTAIxxxxxxxxxxxxxxxx" },
    akSk: true,
    billingUsage: true,
    inference: {
      protocol: "openai",
      base: "https://dashscope.aliyuncs.com/compatible-mode/v1",
      note: "copy.bailianRegion",
    },
    loginTarget: "form.bailianConsole",
    plans: [
      { key: "bss", label: "plan.bss" },
      { key: "tokenPlanTeam", label: "plan.tokenPlanTeam" },
      { key: "tokenPlanPersonal", label: "plan.tokenPlanPersonal" },
      { key: "codingPlan", label: "plan.codingPlan" },
    ],
  },
  deepseek: {
    name: "kind.deepseek.name",
    desc: "kind.deepseek.desc",
    icon: "DS",
    logo: "/logos/deepseek.png",
    accent: "#4d6bfe",
    chip: "chip-accent",
    kindLabel: "providers.kindDeepseek",
    detailLabel: "detail.kindDeepseek",
    official: true,
    console: "https://platform.deepseek.com/usage",
    url: { label: "form.apiUrl", hint: "form.apiUrlHint", placeholder: "https://api.deepseek.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.apiKeyHint" },
    chat: true,
    login: {
      label: "form.platformToken",
      placeholder: "form.loginPlaceholder",
      hint: "form.platformTokenHint",
    },
    loginCommand: "start_deepseek_login",
    loginTarget: "form.deepseekPlatform",
    inference: { protocol: "openai", suffix: "/v1" },
  },
  newapi: {
    name: "kind.newapi.name",
    desc: "kind.newapi.desc",
    icon: "NA",
    logo: "/logos/newapi.png",
    accent: "#00d3a7",
    chip: "chip-teal",
    kindLabel: "providers.kindNewapi",
    detailLabel: "detail.kindNewapi",
    official: false,
    console: "",
    url: { label: "form.siteUrl", hint: "form.siteUrlHint", placeholder: "https://api.example.com" },
    api: {
      label: "form.accessToken",
      placeholder: "form.accessTokenPlaceholder",
      hint: "form.accessTokenHint",
    },
    currencyFields: true,
    credentialType: "system",
    chat: true,
    inference: { protocol: "openai", suffix: "/v1" },
  },
  glm: {
    name: "kind.glm.name",
    desc: "kind.glm.desc",
    icon: "GLM",
    logo: "/logos/glm.png",
    accent: "#3859ff",
    chip: "chip-accent",
    kindLabel: "providers.kindGlm",
    detailLabel: "detail.kindGlm",
    official: true,
    console: "https://open.bigmodel.cn/console/overview",
    url: { label: "form.apiUrl", hint: "form.glmUrlHint", placeholder: "https://open.bigmodel.cn" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.glmApiKeyHint" },
    chat: true,
    inference: { protocol: "openai", suffix: "/api/paas/v4" },
  },
  kimi: {
    name: "kind.kimi.name",
    desc: "kind.kimi.desc",
    icon: "K",
    logo: "/logos/kimi.png",
    accent: "#151515",
    chip: "chip-accent",
    kindLabel: "providers.kindKimi",
    detailLabel: "detail.kindKimi",
    official: true,
    console: "https://platform.kimi.com/console",
    balanceOnly: true,
    url: { label: "form.apiUrl", hint: "form.kimiUrlHint", placeholder: "https://api.moonshot.cn" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.kimiApiKeyHint" },
    chat: true,
    inference: { protocol: "openai", suffix: "/v1" },
  },
  volcengine: {
    name: "kind.volcengine.name",
    desc: "kind.volcengine.desc",
    icon: "VE",
    logo: "/logos/volcengine.png",
    accent: "#1664ff",
    chip: "chip-accent",
    kindLabel: "providers.kindVolcengine",
    detailLabel: "detail.kindVolcengine",
    official: true,
    console: "https://console.volcengine.com/ark",
    url: {
      label: "form.apiUrl",
      hint: "form.volcengineUrlHint",
      placeholder: "https://ark.cn-beijing.volcengineapi.com",
    },
    api: { label: "form.accessKey", hint: "form.volcengineAkHint" },
    akSk: true,
    independentUsageSources: true,
    usageScope: "usage.paygScope",
    inference: {
      protocol: "openai",
      base: "https://ark.cn-beijing.volces.com/api/v3",
      note: "copy.volcengineRegion",
    },
  },
  mimo: {
    name: "kind.mimo.name",
    desc: "kind.mimo.desc",
    icon: "MI",
    logo: "/logos/mimo.png",
    accent: "#ff6900",
    chip: "chip-accent",
    kindLabel: "providers.kindMimo",
    detailLabel: "detail.kindMimo",
    official: true,
    console: "https://platform.xiaomimimo.com/#/console/balance",
    url: { label: "form.apiUrl", hint: "form.mimoUrlHint", placeholder: "https://api.xiaomimimo.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.mimoApiHint" },
    inference: { protocol: "openai", suffix: "/v1" },
  },
  opencodego: {
    name: "kind.opencodego.name",
    desc: "kind.opencodego.desc",
    icon: "OC",
    accent: "#111111",
    chip: "chip-accent",
    kindLabel: "providers.kindOpencodeGo",
    detailLabel: "detail.kindOpencodeGo",
    official: true,
    region: "intl",
    console: "https://opencode.ai/console/go",
    url: { label: "form.apiUrl", hint: "form.opencodeGoUrlHint", placeholder: "https://opencode.ai" },
    api: { label: "form.apiKey", placeholder: "sk-opencode-...", hint: "form.opencodeGoKeyHint" },
    inference: { protocol: "openai", base: "https://opencode.ai/zen/go/v1" },
    quotaOnly: true,
    percentQuota: true,
    plans: [
      { key: "go", label: "plan.opencodeGo" },
      { key: "goPlus", label: "plan.opencodeGoPlus" },
      { key: "goTeams", label: "plan.opencodeGoTeams" },
    ],
    planHint: "plan.opencodeGoHint",
    usageScope: "usage.opencodeGoScope",
  },
  minimax: {
    name: "kind.minimax.name",    desc: "kind.minimax.desc",
    icon: "MM",
    logo: "/logos/minimax.png",
    accent: "#e8542f",
    chip: "chip-accent",
    kindLabel: "providers.kindMinimax",
    detailLabel: "detail.kindMinimax",
    official: true,
    console: "https://platform.minimaxi.com/subscribe/token-plan",
    url: { label: "form.apiUrl", hint: "form.minimaxUrlHint", placeholder: "https://api.minimaxi.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.minimaxKeyHint" },
    inference: { protocol: "openai", suffix: "/v1" },
    dualAccountView: true,
    windowUnit: true,
    planHint: "plan.minimaxHint",
  },
  siliconflow: {
    name: "kind.siliconflow.name",
    desc: "kind.siliconflow.desc",
    icon: "SF",
    logo: "/logos/siliconflow.png",
    accent: "#6e29f6",
    chip: "chip-accent",
    kindLabel: "providers.kindSiliconflow",
    detailLabel: "detail.kindSiliconflow",
    official: true,
    console: "https://cloud.siliconflow.cn/",
    url: { label: "form.apiUrl", hint: "form.siliconflowUrlHint", placeholder: "https://api.siliconflow.cn" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.siliconflowKeyHint" },
    balanceOnly: true,
    inference: { protocol: "openai", suffix: "/v1" },
  },
  stepfun: {
    name: "kind.stepfun.name",
    desc: "kind.stepfun.desc",
    icon: "ST",
    logo: "/logos/stepfun.svg",
    accent: "#0ea5e9",
    chip: "chip-accent",
    kindLabel: "providers.kindStepfun",
    detailLabel: "detail.kindStepfun",
    official: true,
    console: "https://platform.stepfun.com/account-overview",
    url: { label: "form.apiUrl", hint: "form.stepfunUrlHint", placeholder: "https://api.stepfun.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.stepfunKeyHint" },
    balanceOnly: true,
    usageScope: "usage.stepfunScope",
    inference: { protocol: "openai", suffix: "/v1" },
  },
  pangu: {
    name: "kind.pangu.name",
    desc: "kind.pangu.desc",
    icon: "PG",
    logo: "/logos/pangu.png",
    accent: "#c7000b",
    chip: "chip-accent",
    kindLabel: "providers.kindPangu",
    detailLabel: "detail.kindPangu",
    official: true,
    console: "https://console.huaweicloud.com/pangu/",
    url: { label: "form.apiUrl", hint: "form.panguUrlHint", placeholder: "https://bss.myhuaweicloud.com" },
    api: { label: "form.accessKey", hint: "form.panguAkHint", placeholder: "AKINxxxxxxxxxxxxxxxx" },
    akSk: true,
    balanceOnly: true,
    usageScope: "usage.panguScope",
    inferenceHint: "copy.noBaseUrlPangu",
  },
  ppio: {
    name: "kind.ppio.name",
    desc: "kind.ppio.desc",
    icon: "PP",
    logo: "/logos/ppio.png",
    accent: "#2563eb",
    chip: "chip-accent",
    kindLabel: "providers.kindPpio",
    detailLabel: "detail.kindPpio",
    official: true,
    console: "https://ppio.com/",
    url: { label: "form.apiUrl", hint: "form.ppioUrlHint", placeholder: "https://api.ppio.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.ppioKeyHint" },
    usageScope: "usage.ppioScope",
    inference: { protocol: "openai", base: "https://api.ppinfra.com/v3/openai" },
  },
  openai: {
    name: "kind.openai.name",
    desc: "kind.openai.desc",
    icon: "OA",
    logo: "/logos/openai.png",
    accent: "#10a37f",
    chip: "chip-teal",
    kindLabel: "providers.kindOpenai",
    detailLabel: "detail.kindOpenai",
    official: true,
    region: "intl",
    unsupported: true,
    console: "https://platform.openai.com/usage",
    url: { label: "form.apiUrl", hint: "form.intlUrlHint", placeholder: "https://api.openai.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.intlKeyHint" },
    usageScope: "usage.intlScope",
    inference: { protocol: "openai", base: "https://api.openai.com/v1" },
  },
  anthropic: {
    name: "kind.anthropic.name",
    desc: "kind.anthropic.desc",
    icon: "AN",
    logo: "/logos/anthropic.svg",
    accent: "#d97757",
    chip: "chip-teal",
    kindLabel: "providers.kindAnthropic",
    detailLabel: "detail.kindAnthropic",
    official: true,
    region: "intl",
    unsupported: true,
    console: "https://console.anthropic.com/settings/usage",
    url: { label: "form.apiUrl", hint: "form.intlUrlHint", placeholder: "https://api.anthropic.com" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.intlKeyHint" },
    usageScope: "usage.intlScope",
    inference: { protocol: "anthropic", base: "https://api.anthropic.com" },
  },
  gemini: {
    name: "kind.gemini.name",
    desc: "kind.gemini.desc",
    icon: "GM",
    logo: "/logos/gemini.svg",
    accent: "#4285f4",
    chip: "chip-teal",
    kindLabel: "providers.kindGemini",
    detailLabel: "detail.kindGemini",
    official: true,
    region: "intl",
    unsupported: true,
    console: "https://aistudio.google.com/usage",
    url: {
      label: "form.apiUrl",
      hint: "form.intlUrlHint",
      placeholder: "https://generativelanguage.googleapis.com",
    },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.intlKeyHint" },
    usageScope: "usage.intlScope",
    inference: {
      protocol: "openai",
      base: "https://generativelanguage.googleapis.com/v1beta/openai",
      note: "copy.geminiCompat",
    },
  },
  xai: {
    name: "kind.xai.name",
    desc: "kind.xai.desc",
    icon: "xAI",
    logo: "/logos/xai.svg",
    accent: "#333333",
    chip: "chip-teal",
    kindLabel: "providers.kindXai",
    detailLabel: "detail.kindXai",
    official: true,
    region: "intl",
    unsupported: true,
    console: "https://console.x.ai/",
    url: { label: "form.apiUrl", hint: "form.intlUrlHint", placeholder: "https://api.x.ai" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "form.intlKeyHint" },
    usageScope: "usage.intlScope",
    inference: { protocol: "openai", base: "https://api.x.ai/v1" },
  },
};

const PLAN_INFO: Record<string, Partial<KindInfo>> = {
  tokenPlanTeam: {
    billingUsage: false, quotaOnly: true,
    inference: undefined,
    inferenceHint: "copy.inferencePlanManual",
    planHint: "plan.teamHint",
    url: { label: "form.apiUrl", placeholder: "https://modelstudio.cn-beijing.aliyuncs.com", hint: "plan.teamHint" },
    api: { label: "form.accessKey", placeholder: "LTAIxxxxxxxxxxxxxxxx", hint: "plan.teamHint" },
    console: "https://bailian.console.aliyun.com/cn-beijing?tab=plan#/efm/subscription/overview",
  },
  tokenPlanPersonal: {
    billingUsage: false, quotaOnly: true, percentQuota: true, cliUsage: true, akSk: false,
    modes: ["api", "login"],
    loginCommand: "start_bailian_login",
    loginTarget: "form.bailianConsole",
    inference: undefined,
    inferenceHint: "copy.inferencePlanManual",
    planHint: "plan.personalHint",
    url: { label: "form.apiUrl", placeholder: "https://bailian.console.aliyun.com/cn-beijing?tab=plan#/efm/subscription/overview", hint: "plan.configOnlyHint" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "plan.configOnlyHint" },
    login: {
      label: "form.bailianLoginLabel",
      placeholder: "form.bailianLoginPlaceholder",
      hint: "form.bailianLoginHint",
    },
    console: "https://bailian.console.aliyun.com/cn-beijing?tab=plan#/efm/subscription/overview",
  },
  codingPlan: {
    billingUsage: false, quotaOnly: true, cliUsage: true, akSk: false,
    inference: undefined,
    inferenceHint: "copy.inferencePlanManual",
    planHint: "plan.codingHint",
    url: { label: "form.apiUrl", placeholder: "https://bailian.console.aliyun.com/", hint: "plan.configOnlyHint" },
    api: { label: "form.apiKey", placeholder: "form.apiKeyPlaceholder", hint: "plan.configOnlyHint" },
    console: "https://bailian.console.aliyun.com/",
  },
};

export function kindInfo(kind: string): KindInfo {
  return KIND_INFO[kind as ProviderKind] || KIND_INFO.deepseek;
}

export function providerInfo(provider: { kind: string; planType?: ProviderConfig["planType"] }): KindInfo {
  const info = kindInfo(provider.kind);
  return info.plans && provider.planType ? { ...info, ...PLAN_INFO[provider.planType] } : info;
}

/**
 * 取账号的模型推理基址。
 *
 * 注意：账号里的 baseUrl 对部分厂商是「管理 / 账单接口」，不是推理地址，
 * 因此优先使用 KIND_INFO.inference 的固定基址；只有显式不填 base 的厂商
 * 才复用账号站点地址（如 Kimi / MiniMax 的国内 / 国际站点）。
 */
export function providerInference(
  provider: ProviderConfig
): { base: string; protocol: InferenceProtocol; note?: string } | null {
  const info = providerInfo(provider);
  const inf = info.inference;
  if (!inf) return null;

  let base = String(inf.base || provider.baseUrl || info.url.placeholder || "").trim();
  if (!base) return null;
  if (!/^https?:\/\//i.test(base)) base = "https://" + base;
  base = base.replace(/\/+$/, "");

  if (inf.suffix) {
    const suffix = "/" + inf.suffix.replace(/^\/+|\/+$/g, "");
    if (suffix !== "/" && !base.endsWith(suffix)) base += suffix;
  }

  return { base, protocol: inf.protocol, note: inf.note };
}

/** 根据协议补全完整请求端点（用于展示 / 复制） */
export function inferenceEndpoint(base: string, protocol: InferenceProtocol): string {
  const b = base.replace(/\/+$/, "");
  if (protocol === "anthropic") {
    return b.endsWith("/v1") ? `${b}/messages` : `${b}/v1/messages`;
  }
  return `${b}/chat/completions`;
}

/** 凭证类型：AKSK / API Key / 系统令牌 / 登录授权，列表里单独一列展示 */
export type KeyCredentialType = "api" | "aksk" | "system";
export type CredentialType = KeyCredentialType | "login";

export const CREDENTIAL_INFO: Record<CredentialType, { label: string }> = {
  aksk: { label: "home.credentialAksk" },
  api: { label: "home.credentialApi" },
  system: { label: "home.credentialSystem" },
  login: { label: "home.credentialLogin" },
};

export function credentialType(info: KindInfo): KeyCredentialType {
  if (info.akSk) return "aksk";
  return info.credentialType || "api";
}

/** 列表徽标：按账号实际接入方式展示，登录授权优先于厂商默认凭证类型 */
export function providerCredentialType(p: ProviderConfig, info: KindInfo): CredentialType {
  const mode = p.accessMode || (p.sessionToken || p.platformToken ? "login" : "api");
  return mode === "login" ? "login" : credentialType(info);
}

export const KIND_ORDER: ProviderKind[] = ["deepseek", "newapi", "glm", "volcengine", "kimi", "bailian", "hunyuan", "mimo", "minimax", "siliconflow", "stepfun", "pangu", "ppio", "opencodego", "openai", "anthropic", "gemini", "xai"];

/** 一级渠道类型的两个大类：国内 / 国际（按 KIND_INFO.region 自动归组） */
export const KIND_GROUPS: { region: "cn" | "intl"; label: string; kinds: ProviderKind[] }[] = [
  { region: "cn", label: "form.regionCn", kinds: KIND_ORDER.filter((k) => KIND_INFO[k].region !== "intl") },
  { region: "intl", label: "form.regionIntl", kinds: KIND_ORDER.filter((k) => KIND_INFO[k].region === "intl") },
];

export function usageValue(snap: UsageSnapshot | null, value: number | null | undefined): number | null {
  return snap && kindInfo(snap.kind).independentUsageSources && (value == null || value < 0) ? null : value ?? null;
}

export function billingTokens(snap: UsageSnapshot | null): number | null {
  const value = snap?.metrics.find((m) => /^(当月计费\s*Token|Monthly billed tokens)$/i.test(m.label.trim()))?.value.trim();
  if (!value) return null;
  const parsed = Number(value.replace(/,/g, ""));
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

/** 一级分类「接入方式」，互斥 */
export const MODES = [
  { key: "api", icon: "key" },
  { key: "login", icon: "logout" },
] as const;

export type AccessModeKey = "api" | "login";

/** 每个渠道实际支持的接入方式 */
export const MODES_BY_KIND: Record<ProviderKind, AccessModeKey[]> = {
  deepseek: ["api", "login"],
  newapi: ["api"],
  glm: ["api"],
  volcengine: ["api"],
  kimi: ["api"],
  bailian: ["api"],
  hunyuan: ["api"],
  mimo: ["api"],
  opencodego: ["api"],
  minimax: ["api"],
  siliconflow: ["api"],
  stepfun: ["api"],
  pangu: ["api"],
  ppio: ["api"],
  openai: ["api"],
  anthropic: ["api"],
  gemini: ["api"],
  xai: ["api"],
};

interface ModeInfo {
  label: string;
  desc: string;
  gets: string;
}

/** 文案统一走 i18n key，取值时再按当前语言翻译 */
export const MODE_INFO: Record<string, Partial<Record<AccessModeKey, ModeInfo>>> = {
  hunyuan: {
    api: { label: "mode.hunyuan.api.label", desc: "mode.hunyuan.api.desc", gets: "mode.hunyuan.api.gets" },
  },
  bailian: {
    api: { label: "mode.bailian.api.label", desc: "mode.bailian.api.desc", gets: "mode.bailian.api.gets" },
    login: { label: "mode.bailian.login.label", desc: "mode.bailian.login.desc", gets: "mode.bailian.login.gets" },
  },
  deepseek: {
    api: { label: "mode.api.label", desc: "mode.api.desc", gets: "mode.api.gets" },
    login: { label: "mode.login.label", desc: "mode.login.desc", gets: "mode.login.gets" },
  },
  newapi: {
    api: { label: "mode.newapi.api.label", desc: "mode.newapi.api.desc", gets: "mode.newapi.api.gets" },
  },
  glm: {
    api: { label: "mode.api.label", desc: "mode.glm.api.desc", gets: "mode.glm.api.gets" },
  },
  kimi: {
    api: { label: "mode.api.label", desc: "mode.kimi.api.desc", gets: "mode.kimi.api.gets" },
  },
  volcengine: {
    api: {
      label: "mode.volcengine.api.label",
      desc: "mode.volcengine.api.desc",
      gets: "mode.volcengine.api.gets",
    },
  },
  mimo: {
    api: { label: "mode.api.label", desc: "mode.mimo.api.desc", gets: "mode.mimo.api.gets" },
  },
  opencodego: {
    api: {
      label: "mode.api.label",
      desc: "mode.opencodego.api.desc",
      gets: "mode.opencodego.api.gets",
    },
  },
  minimax: {
    api: { label: "mode.api.label", desc: "mode.minimax.api.desc", gets: "mode.minimax.api.gets" },
  },
  siliconflow: {
    api: { label: "mode.api.label", desc: "mode.siliconflow.api.desc", gets: "mode.siliconflow.api.gets" },
  },
  stepfun: {
    api: { label: "mode.api.label", desc: "mode.stepfun.api.desc", gets: "mode.stepfun.api.gets" },
  },
  pangu: {
    api: { label: "mode.pangu.api.label", desc: "mode.pangu.api.desc", gets: "mode.pangu.api.gets" },
  },
  ppio: {
    api: { label: "mode.api.label", desc: "mode.ppio.api.desc", gets: "mode.ppio.api.gets" },
  },
  openai: {
    api: { label: "mode.api.label", desc: "mode.intl.api.desc", gets: "mode.intl.api.gets" },
  },
  anthropic: {
    api: { label: "mode.api.label", desc: "mode.intl.api.desc", gets: "mode.intl.api.gets" },
  },
  gemini: {
    api: { label: "mode.api.label", desc: "mode.intl.api.desc", gets: "mode.intl.api.gets" },
  },
  xai: {
    api: { label: "mode.api.label", desc: "mode.intl.api.desc", gets: "mode.intl.api.gets" },
  },
};

export const FILTERS = [
  { key: "all", label: "filter.all" },
  { key: "deepseek", label: "filter.deepseek" },
  { key: "newapi", label: "filter.newapi" },
  { key: "glm", label: "filter.glm" },
  { key: "volcengine", label: "filter.volcengine" },
  { key: "kimi", label: "filter.kimi" },
  { key: "bailian", label: "filter.bailian" },
  { key: "hunyuan", label: "filter.hunyuan" },
  { key: "mimo", label: "filter.mimo" },
  { key: "opencodego", label: "filter.opencodego" },
  { key: "minimax", label: "filter.minimax" },
  { key: "siliconflow", label: "filter.siliconflow" },
  { key: "stepfun", label: "filter.stepfun" },
  { key: "pangu", label: "filter.pangu" },
  { key: "ppio", label: "filter.ppio" },
  { key: "openai", label: "filter.openai" },
  { key: "anthropic", label: "filter.anthropic" },
  { key: "gemini", label: "filter.gemini" },
  { key: "xai", label: "filter.xai" },
  { key: "error", label: "filter.error" },
  { key: "off", label: "filter.off" },
];

/** 可按键筛选的渠道类型（其余 key 是状态筛选） */
export const KIND_FILTERS = KIND_ORDER;
