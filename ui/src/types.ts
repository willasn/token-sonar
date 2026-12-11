/* TokenSonar · 与后端 models.rs 对齐的类型定义（serde 统一 camelCase） */

export type ProviderKind =
  | "deepseek"
  | "newapi"
  | "glm"
  | "volcengine"
  | "kimi"
  | "bailian"
  | "hunyuan"
  | "mimo"
  | "opencodego"
  | "minimax"
  | "siliconflow"
  | "stepfun"
  | "pangu"
  | "ppio"
  | "openai"
  | "anthropic"
  | "gemini"
  | "xai";
export type AuthType = "token" | "password";
export type AccessMode = "api" | "login";
export type Currency = string;

export type KeyType = "api" | "aksk" | "system";

export interface ApiKeyInfo {
  id: string;
  name: string;
  keyType?: KeyType | null;
  masked?: string | null;
  secret?: string | null;
  createdAt?: string | null;
  lastUsedAt?: string | null;
  status?: string | null;
  /** api = 平台接口读取；manual = 手动录入 */
  source: "api" | "manual";
}

export interface ProviderConfig {
  id: string;
  name: string;
  kind: ProviderKind;
  planType?: "bss" | "tokenPlanTeam" | "tokenPlanPersonal" | "codingPlan" | "go" | "goPlus" | "goTeams" | null;
  cliProfile?: string | null;
  enabled: boolean;
  baseUrl?: string | null;
  authType?: AuthType | null;
  accessMode?: AccessMode | null;
  token?: string | null;
  credentialName?: string | null;
  accessKeyId?: string | null;
  accessKeySecret?: string | null;
  sessionToken?: string | null;
  username?: string | null;
  password?: string | null;
  platformToken?: string | null;
  apiKeys?: ApiKeyInfo[] | null;
  icon?: string | null;
  accent?: string | null;
  currency: Currency;
  quotaPerUnit: number;
  displayInCurrency: boolean;
  notes?: string | null;
  /** metrics = 用量指标行；quota = 套餐额度行 */
  cardView?: "metrics" | "quota" | null;
  createdAt: string;
  updatedAt: string;
}

export interface PeriodUsage {
  requests: number;
  tokens: number;
  cost: number;
  from: string;
  to: string;
}

export interface DailyUsage {
  date: string;
  requests: number;
  tokens: number;
  cost: number;
}

export interface ModelUsage {
  model: string;
  requests: number;
  tokens: number;
  cost: number;
}

export interface RequestLog {
  id: string;
  time: string;
  model: string;
  tokens: number;
  cost: number;
  durationMs: number;
  status: string;
}

export interface Metric {
  label: string;
  value: string;
  hint?: string | null;
}

export interface QuotaWindow {
  label: string;
  used: number;
  quota: number;
  percent: number;
  resetAt?: string | null;
  resetIn?: string | null;
}

/** 套餐内单个模型的美元额度上限（官方只给限额，不给按模型已用量） */
export interface ModelQuota {
  model: string;
  modelId: string;
  monthlyLimit: number;
  fiveHourLimit: number;
  weeklyLimit: number;
}

export interface UsageSnapshot {
  providerId: string;
  providerName: string;
  kind: string;
  currency: Currency;
  fetchedAt: string;
  ok: boolean;
  error?: string | null;
  account?: string | null;
  balance?: number | null;
  balanceRaw?: number | null;
  granted?: number | null;
  used?: number | null;
  requestsTotal?: number | null;
  tokensTotal?: number | null;
  today?: PeriodUsage | null;
  month?: PeriodUsage | null;
  days: DailyUsage[];
  models: ModelUsage[];
  quotas: QuotaWindow[];
  modelQuotas: ModelQuota[];
  logs: RequestLog[];
  metrics: Metric[];
  apiKeys: ApiKeyInfo[];
  supportsUsageApi: boolean;
}

/** 一次大模型测速的结果 */
export interface SpeedTestResult {
  model: string;
  endpoint: string;
  streamed: boolean;
  /** 首 Token 延迟（毫秒） */
  ttftMs: number;
  totalMs: number;
  generationMs: number;
  outputTokens: number;
  inputTokens?: number | null;
  /** 生成吞吐（token/s） */
  tokensPerSec: number;
  chars: number;
  /** Token 数是否为估算值（接口未返回 usage） */
  estimatedTokens: boolean;
  preview: string;
}

export interface LedgerEntry {
  id: string;
  providerId: string;
  date: string;
  model: string;
  promptTokens: number;
  completionTokens: number;
  requests: number;
  cost: number;
  note?: string | null;
  createdAt: string;
}

export interface AppSettings {
  /** dark / light / system */
  theme: string;
  /** zh / en；空串表示用户还没选过，前端弹首次启动引导页 */
  language: string;
  currency: Currency;
  autoRefresh: boolean;
  refreshIntervalMin: number;
  launchAtLoginHint: boolean;
  lastView: string;
  providersView: "card" | "list";
}

export interface AppInfo {
  name: string;
  version: string;
  dataDir: string;
}

/** 应用内嵌 MCP Server 的运行状态 */
export interface McpStatus {
  enabled: boolean;
  running: boolean;
  /** 实际监听端口（配置端口被占用时会顺延） */
  port: number;
  url: string;
  token: string;
  error?: string | null;
}

export interface SyncConfig {
  repoUrl: string;
  username: string;
  password: string;
  email: string;
  branch: string;
  lastSyncAt: string;
  lastMessage: string;
}

export interface SyncResult {
  ok: boolean;
  message: string;
  commit?: string | null;
  changed: boolean;
  fileCount: number;
  syncedAt: string;
}

export interface RemoteBackup {
  providers: ProviderConfig[];
  settings?: AppSettings | null;
  branch: string;
  commit?: string | null;
}

/** 本地备份导出结果 */
export interface BackupExportResult {
  path: string;
  providers: number;
}

/** 本地备份导入结果 */
export interface BackupImportResult {
  providers: number;
  total: number;
  settings: boolean;
  sync: boolean;
  mcp: boolean;
  language?: string | null;
}
