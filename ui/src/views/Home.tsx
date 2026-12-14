/* TokenSonar · 总览小窗：单列账号列表，右侧只显示余额或使用量 */
import { useRef, useState, type DragEvent, type MouseEvent } from "react";
import { BrandMark, Icon } from "../lib/icons";
import { useT } from "../lib/i18n";
import { fmt } from "../lib/format";
import { openExternal } from "../lib/api";
import { CREDENTIAL_INFO, providerCredentialType, providerInfo } from "../lib/kinds";
import { useStore } from "../state/store";
import { useShell } from "../App";
import { useUi } from "../components/ui";
import { CopyConnection } from "../components/CopyConnection";
import type { ProviderConfig, UsageSnapshot } from "../types";

interface RowMetric {
  label: string;
  value: string;
  tone?: "dim" | "warn" | "danger";
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function consoleUrl(p: ProviderConfig): string {
  return providerInfo(p).console || String(p.baseUrl || "").trim();
}

/** 额度窗口短标签：5 小时 / 周 / 月；识别不了就保留原始标签 */
function quotaShortLabel(label: string, t: (k: string) => string): string {
  const s = label.toLowerCase();
  if (s.includes("hour") || s.includes("小时")) return t("home.quota5h");
  if (s.includes("week") || s.includes("周")) return t("home.quotaWeek");
  if (s.includes("month") || s.includes("月")) return t("home.quotaMonth");
  return label;
}

function quotaTone(pct: number): "warn" | "danger" | undefined {
  return pct >= 90 ? "danger" : pct >= 70 ? "warn" : undefined;
}

function rowMetrics(p: ProviderConfig, snap: UsageSnapshot | null, t: (k: string) => string): RowMetric[] {
  const info = providerInfo(p);
  const quotas = snap?.quotas || [];
  const cur = (snap && snap.currency) || p.currency || "CNY";
  const quotaMode = !!info.quotaOnly || (!!info.dualAccountView && quotas.length > 0);

  // 套餐账号看套餐使用量，其余账号一律看余额（不再按今日费用 / Token 折算）
  if (quotaMode) {
    if (!quotas.length) return [{ label: t("home.planUsage"), value: "—" }];
    // 有多窗口额度（如 OpenCode Go 的 5 小时 / 周 / 月）时全部展示
    if (quotas.length > 1) {
      return quotas.map((q) => {
        const pct = Math.max(0, Math.min(100, Number(q.percent) || 0));
        return { label: quotaShortLabel(q.label, t), value: pct.toFixed(1) + "%", tone: quotaTone(pct) };
      });
    }
    const pct = Math.max(0, Math.min(100, Number(quotas[0].percent) || 0));
    return [
      {
        label: t("home.planUsage"),
        value: pct.toFixed(1) + "%",
        tone: quotaTone(pct),
      },
    ];
  }

  return [
    {
      label: t("home.balance"),
      value: snap && snap.balance != null ? fmt.money(snap.balance, cur) : "—",
    },
  ];
}

function dotStyle(accent: string) {
  return {
    backgroundColor: accent,
    backgroundImage: `radial-gradient(circle at 32% 28%, color-mix(in srgb, ${accent} 60%, #fff) 0%, ${accent} 48%, color-mix(in srgb, ${accent} 78%, #000) 100%)`,
  };
}

/** 厂商名：取「产品 / 公司」里的公司部分；没有公司部分时不重复追加 */
function vendorName(kindName: string): string {
  const parts = kindName
    .split("/")
    .map((s) => s.trim())
    .filter(Boolean);
  return parts.length > 1 ? parts[parts.length - 1] : "";
}

/** 行标题：自定义名字 / 厂商；名字里已含厂商时不再重复 */
function displayName(p: ProviderConfig, kindName: string): string {
  const name = p.name.trim();
  const vendor = vendorName(kindName);
  const norm = (s: string) => s.toLowerCase().replace(/[\s/·._-]+/g, "");
  if (!vendor || norm(name).includes(norm(vendor))) return name;
  return name + " / " + vendor;
}

export function Home() {
  const { state, aggregate, refreshAll, refreshOne, reorderProviders, toggleEnabled, removeProvider, navigate } =
    useStore();
  const { openProviderForm } = useShell();
  const { toast, confirm, openModal } = useUi();
  const t = useT();

  const [menu, setMenu] = useState<{ id: string; top: number; left: number } | null>(null);
  const [tools, setTools] = useState<{ top: number; left: number } | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  const [dragIds, setDragIds] = useState<string[] | null>(null);
  // 拖拽结束瞬间紧跟的 click 会误进详情，300ms 内忽略
  const suppressRef = useRef(0);

  const MENU_W = 150;
  const MENU_H = 205;

  const toggleMenu = (e: MouseEvent<HTMLElement>, id: string) => {
    e.stopPropagation();
    setTools(null);
    if (menu && menu.id === id) {
      setMenu(null);
      return;
    }
    const r = e.currentTarget.getBoundingClientRect();
    const left = Math.max(8, Math.min(r.right - MENU_W, window.innerWidth - MENU_W - 8));
    const up = r.bottom + MENU_H > window.innerHeight;
    const top = up ? Math.max(8, r.top - MENU_H - 4) : r.bottom + 4;
    setMenu({ id, top, left });
  };

  const toggleTools = (e: MouseEvent<HTMLElement>) => {
    e.stopPropagation();
    setMenu(null);
    if (tools) {
      setTools(null);
      return;
    }
    const r = e.currentTarget.getBoundingClientRect();
    const left = Math.max(8, Math.min(r.right - MENU_W, window.innerWidth - MENU_W - 8));
    const top = Math.min(r.bottom + 4, window.innerHeight - 112 - 8);
    setTools({ top, left });
  };

  const rows = state.providers.map((p) => ({ provider: p, snap: state.snapshots[p.id] || null }));

  const balanceText = fmt.money(aggregate.balance, aggregate.currency);

  const doCopy = (p: ProviderConfig) => {
    setMenu(null);
    openModal({
      title: t("copy.titleWith", { name: p.name }),
      body: <CopyConnection provider={p} />,
      compact: true,
    });
  };

  const doRefresh = async (p: ProviderConfig) => {
    setMenu(null);
    setBusyId(p.id);
    try {
      await refreshOne(p.id);
      toast(t("common.refreshed"), "ok");
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusyId(null);
    }
  };

  const doToggle = async (p: ProviderConfig) => {
    setMenu(null);
    try {
      await toggleEnabled(p);
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const doDelete = async (p: ProviderConfig) => {
    setMenu(null);
    const ok = await confirm({
      title: t("form.deleteTitle"),
      message: t("form.deleteMsg", { name: p.name }),
      okLabel: t("form.deleteConfirm"),
      danger: true,
    });
    if (!ok) return;
    try {
      await removeProvider(p.id);
      toast(t("common.deleted"), "ok");
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const openRow = (p: ProviderConfig) => {
    if (Date.now() < suppressRef.current) {
      suppressRef.current = 0;
      return;
    }
    setMenu(null);
    navigate("detail", p.id);
  };

  /* 拖拽排序：与设置页 Providers 相同的 HTML5 drag 实现 */
  const handleDragStart = (e: DragEvent<HTMLElement>, id: string) => {
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", id);
    setMenu(null);
    setTools(null);
    setDragId(id);
    setDragIds(rows.map((r) => r.provider.id));
  };

  const handleDragOver = (e: DragEvent<HTMLElement>, targetId: string) => {
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (!dragId || !dragIds || dragId === targetId) return;
    const from = dragIds.indexOf(dragId);
    const to = dragIds.indexOf(targetId);
    if (from < 0 || to < 0 || from === to) return;
    const next = dragIds.slice();
    next.splice(from, 1);
    next.splice(to, 0, dragId);
    setDragIds(next);
  };

  const handleDrop = (e: DragEvent<HTMLElement>) => {
    e.preventDefault();
    const ids = dragIds;
    setDragId(null);
    setDragIds(null);
    if (!ids) return;
    suppressRef.current = Date.now() + 300;
    void reorderProviders(ids).catch((err) => toast(errText(err), "error"));
  };

  const handleDragEnd = () => {
    setDragId(null);
    setDragIds(null);
  };

  const orderedRows = dragIds
    ? rows.slice().sort((a, b) => dragIds.indexOf(a.provider.id) - dragIds.indexOf(b.provider.id))
    : rows;

  return (
    <div className="home">
      <header className="home-head">
        <div className="home-brand">
          <span className="home-mark">
            <BrandMark />
          </span>
          <span className="home-brand-text">
            <b>TokenSonar</b>
            <small>{t("shell.brandSub")}</small>
          </span>
        </div>
        <div className="home-summary">
          <span className="home-summary-k">{t("home.totalBalance")}</span>
          <b>{balanceText}</b>
        </div>
        <div className="home-head-right">
          <button
            className="home-iconbtn"
            title={t("shell.refreshAll")}
            disabled={state.loading}
            onClick={() => {
              setTools(null);
              void refreshAll();
            }}
          >
            {state.loading ? <span className="spinner" /> : <Icon name="refresh" />}
          </button>
          <button className="home-iconbtn" title={t("home.tools")} onClick={toggleTools}>
            <Icon name="more" />
          </button>
          <button
            className="home-iconbtn"
            title={t("view.settings.title")}
            onClick={() => {
              setTools(null);
              navigate("appearance");
            }}
          >
            <Icon name="settings" />
          </button>
        </div>
      </header>

      {tools ? (
        <>
          <button className="home-menu-scrim" aria-label={t("common.close")} onClick={() => setTools(null)} />
          <div className="home-menu" role="menu" style={{ top: tools.top, left: tools.left }}>
            <button
              role="menuitem"
              onClick={() => {
                setTools(null);
                navigate("pricing");
              }}
            >
              <Icon name="coins" />
              {t("view.pricing.title")}
            </button>
            <button
              role="menuitem"
              onClick={() => {
                setTools(null);
                navigate("speedtest");
              }}
            >
              <Icon name="zap" />
              {t("view.speedtest.title")}
            </button>
          </div>
        </>
      ) : null}

      {rows.length === 0 ? (
        <div className="home-empty">
          <div className="empty-illu">
            <Icon name="inbox" />
          </div>
          <h3>{t("dash.emptyTitle")}</h3>
          <p>{t("home.emptyBody")}</p>
          <button className="btn btn-primary" onClick={() => openProviderForm(null)}>
            <Icon name="plus" />
            {t("home.add")}
          </button>
        </div>
      ) : (
        <div className={"home-list" + (dragIds ? " is-reordering" : "")} onScroll={() => setMenu(null)}>
          {orderedRows.map(({ provider: p, snap }) => {
            const info = providerInfo(p);
            const cred = providerCredentialType(p, info);
            const metrics = rowMetrics(p, snap, (k) => t(k));
            const off = p.enabled === false;
            const err = !off && snap && snap.error;
            const url = consoleUrl(p);
            const open = !!(menu && menu.id === p.id);
            const accent = p.accent || info.accent || "#4d6bfe";
            const kindName = t(info.name);
            const name = displayName(p, kindName);
            const status = off
              ? { label: t("providers.status.off"), cls: "is-off" }
              : busyId === p.id
                ? { label: t("home.refreshing"), cls: "is-busy" }
                : err
                  ? { label: t("providers.status.error"), cls: "is-err" }
                  : !snap
                    ? { label: t("providers.status.stale"), cls: "is-stale" }
                    : { label: t("providers.status.ok"), cls: "is-ok" };
            const updated = snap && snap.fetchedAt ? fmt.ago(snap.fetchedAt) : "";
            const tip = err
              ? String(snap?.error || "")
              : [kindName, status.label, updated ? t("common.updatedAt", { t: updated }) : ""]
                  .filter(Boolean)
                  .join(" · ");
            return (
              <div className="home-row-wrap" key={p.id}>
                <div
                  className={
                    "home-row" +
                    (off ? " is-off" : "") +
                    (err ? " is-error" : "") +
                    (open ? " is-open" : "") +
                    (dragId === p.id ? " is-dragging" : "")
                  }
                  role="button"
                  tabIndex={0}
                  title={tip}
                  draggable
                  onDragStart={(e) => handleDragStart(e, p.id)}
                  onDragOver={(e) => handleDragOver(e, p.id)}
                  onDrop={handleDrop}
                  onDragEnd={handleDragEnd}
                  onClick={() => openRow(p)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      openRow(p);
                    }
                  }}
                >
                  <span className="home-dot" style={dotStyle(accent)} />
                  <span className="home-title">
                    <span className="home-name">{name}</span>
                    <span className="home-cred" title={t("detail.keyType")}>
                      {t(CREDENTIAL_INFO[cred].label)}
                    </span>
                  </span>
                  <span className={"home-state " + status.cls}>
                    <i />
                    {status.label}
                  </span>
                  {updated ? <span className="home-time">{updated}</span> : null}
                  <span className={"home-metric" + (metrics.length > 1 ? " is-multi" : "")}>
                    {metrics.map((m, i) => (
                      <span className="home-quota" key={i}>
                        <span className="home-k">{m.label}</span>
                        <span className={"home-v" + (m.tone ? " is-" + m.tone : "")}>{m.value}</span>
                      </span>
                    ))}
                  </span>
                  <span className="home-actions">
                    <button
                      className="home-mini"
                      title={t("common.refresh")}
                      aria-label={t("common.refresh")}
                      disabled={busyId === p.id}
                      onClick={(e) => {
                        e.stopPropagation();
                        void doRefresh(p);
                      }}
                    >
                      {busyId === p.id ? <span className="spinner" /> : <Icon name="refresh" />}
                    </button>
                    <button
                      className="home-more"
                      aria-label={t("home.more")}
                      title={t("home.more")}
                      onClick={(e) => toggleMenu(e, p.id)}
                    >
                      <Icon name="more" />
                    </button>
                  </span>
                </div>

                {open ? (
                  <>
                    <button className="home-menu-scrim" aria-label={t("common.close")} onClick={() => setMenu(null)} />
                    <div className="home-menu" role="menu" style={{ top: menu ? menu.top : 0, left: menu ? menu.left : 0 }}>
                      <button
                        role="menuitem"
                        onClick={(e) => {
                          e.stopPropagation();
                          void doToggle(p);
                        }}
                      >
                        <Icon name="power" />
                        {off ? t("providers.act.enable") : t("providers.act.disable")}
                      </button>
                      <button
                        role="menuitem"
                        onClick={(e) => {
                          e.stopPropagation();
                          doCopy(p);
                        }}
                      >
                        <Icon name="copy" />
                        {t("providers.act.copy")}
                      </button>
                      <button
                        role="menuitem"
                        onClick={(e) => {
                          e.stopPropagation();
                          setMenu(null);
                          openProviderForm(p);
                        }}
                      >
                        <Icon name="edit" />
                        {t("common.edit")}
                      </button>
                      {url ? (
                        <button
                          role="menuitem"
                          onClick={(e) => {
                            e.stopPropagation();
                            setMenu(null);
                            void openExternal(url).catch((err) => toast(errText(err), "error"));
                          }}
                        >
                          <Icon name="external" />
                          {t("providers.console")}
                        </button>
                      ) : null}
                      <hr />
                      <button
                        role="menuitem"
                        className="is-danger"
                        onClick={(e) => {
                          e.stopPropagation();
                          void doDelete(p);
                        }}
                      >
                        <Icon name="trash" />
                        {t("common.delete")}
                      </button>
                    </div>
                  </>
                ) : null}
              </div>
            );
          })}
        </div>
      )}

      {rows.length > 0 ? (
        <footer className="home-foot">
          <span>{t("home.accounts", { n: rows.length })}</span>
          <button className="home-add" onClick={() => openProviderForm(null)}>
            <Icon name="plus" />
            {t("home.add")}
          </button>
        </footer>
      ) : null}
    </div>
  );
}
