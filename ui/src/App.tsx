/* TokenSonar · 应用外壳：总览小窗 + 设置窗口（沿用首页头部的两栏设置页）
 *
 * 总览（dashboard）使用 540×400 小窗，只保留紧凑账号列表；
 * 设置窗口使用 700×400，高度与左侧菜单栏齐平，顶部是标题 / 副标题，
 * 下方左侧只保留设置分组，工具页从总览的「⋯」进入。
 */
import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { Icon } from "./lib/icons";
import { t, subscribe as subscribeLocale } from "./lib/i18n";
import { useStore, type ViewName } from "./state/store";
import { useUi } from "./components/ui";
import { checkForUpdate } from "./lib/updater";
import { showUpdateModal } from "./components/UpdateModal";
import { applyWindowPreset } from "./lib/window";
import { Home } from "./views/Home";
import { Pricing } from "./views/Pricing";
import { SpeedTest } from "./views/SpeedTest";
import { Detail } from "./views/Detail";
import { Settings } from "./views/Settings";
import { Onboarding } from "./components/Onboarding";
import { ProviderFormModal } from "./components/ProviderForm";
import type { ProviderConfig } from "./types";

const VIEW_META: Record<ViewName, { title: string; sub: string; icon: string }> = {
  dashboard: { title: "view.dashboard.title", sub: "view.dashboard.sub", icon: "dashboard" },
  providers: { title: "view.providers.title", sub: "view.providers.sub", icon: "grid" },
  pricing: { title: "view.pricing.title", sub: "view.pricing.sub", icon: "coins" },
  speedtest: { title: "view.speedtest.title", sub: "view.speedtest.sub", icon: "zap" },
  detail: { title: "view.detail.title", sub: "view.detail.sub", icon: "grid" },
  settings: { title: "view.settings.title", sub: "view.settings.sub", icon: "settings" },
  appearance: { title: "view.appearance.title", sub: "view.appearance.sub", icon: "sun" },
  sync: { title: "view.sync.title", sub: "view.sync.sub", icon: "swap" },
  backup: { title: "view.backup.title", sub: "view.backup.sub", icon: "download" },
  mcp: { title: "view.mcp.title", sub: "view.mcp.sub", icon: "server" },
};

/** 设置窗口左侧导航：只放设置项，按用途分组 */
const NAV_GROUPS: { key: string; label: string; items: ViewName[] }[] = [
  { key: "general", label: "settingsNav.general", items: ["appearance"] },
  { key: "data", label: "settingsNav.data", items: ["sync", "backup"] },
  { key: "integration", label: "settingsNav.integration", items: ["mcp"] },
];

const SETTINGS_VIEWS: ViewName[] = ["settings", "appearance", "sync", "backup", "mcp"];

interface ShellContextValue {
  /** 打开「添加 / 编辑账号」弹窗 */
  openProviderForm: (provider?: ProviderConfig | null) => void;
}

const ShellContext = createContext<ShellContextValue | null>(null);

export function useShell(): ShellContextValue {
  const ctx = useContext(ShellContext);
  if (!ctx) throw new Error("useShell 必须在 App 内使用");
  return ctx;
}

function applyTheme(theme: string) {
  document.documentElement.setAttribute("data-theme", theme === "light" ? "light" : "dark");
}

export default function App() {
  const store = useStore();
  const { state, navigate, setSearch } = store;
  const ui = useUi();
  const { toast } = ui;

  const [tick, setTick] = useState(0);
  const [formOpen, setFormOpen] = useState(false);
  const [formProvider, setFormProvider] = useState<ProviderConfig | null>(null);
  const [onboardingNeeded, setOnboardingNeeded] = useState(false);
  const refreshTimer = useRef<number | null>(null);
  const updateChecked = useRef(false);

  // 语言切换后整体重绘
  useEffect(() => subscribeLocale(() => setTick((n) => n + 1)), []);

  const openProviderForm = useCallback((provider?: ProviderConfig | null) => {
    setFormProvider(provider || null);
    setFormOpen(true);
  }, []);

  // 启动：拉数据 + 决定是否弹语言引导
  useEffect(() => {
    let cancelled = false;
    store
      .init()
      .then(() => {
        if (cancelled) return;
      })
      .catch((e) => {
        toast(t("shell.initFailed", { msg: e instanceof Error ? e.message : String(e) }), "error");
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 主题跟随设置
  useEffect(() => {
    applyTheme(state.settings?.theme || "dark");
  }, [state.settings?.theme]);

  // 首次拿到设置后判断是否需要语言引导（启动时不自动刷新，只展示已缓存快照）
  useEffect(() => {
    if (!state.ready) return;
    const settings = state.settings || null;
    if (!settings || !settings.language) setOnboardingNeeded(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.ready]);

  // 启动后静默检查一次更新（仅打包版生效；有更新才弹窗，失败静默忽略）
  useEffect(() => {
    if (!state.ready || updateChecked.current) return;
    updateChecked.current = true;
    const timer = window.setTimeout(async () => {
      try {
        const update = await checkForUpdate();
        if (update) showUpdateModal(ui, update);
      } catch {
        /* 自动检查失败不打扰用户，可在设置页手动重试 */
      }
    }, 4000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.ready]);

  // 自动刷新
  useEffect(() => {
    if (refreshTimer.current) {
      window.clearInterval(refreshTimer.current);
      refreshTimer.current = null;
    }
    const st = state.settings || null;
    if (!st || !st.autoRefresh) return;
    const min = Number(st.refreshIntervalMin) || 15;
    refreshTimer.current = window.setInterval(
      () => {
        store.refreshAll(true);
      },
      Math.max(1, min) * 60 * 1000
    );
    return () => {
      if (refreshTimer.current) window.clearInterval(refreshTimer.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.settings?.autoRefresh, state.settings?.refreshIntervalMin]);

  // 总览用小窗；设置页用中窗；工具页、编辑弹窗与首次引导用大窗
  useEffect(() => {
    const preset =
      state.view === "dashboard" && !formOpen && !onboardingNeeded
        ? "small"
        : SETTINGS_VIEWS.includes(state.view) && !formOpen && !onboardingNeeded
          ? "settings"
          : "large";
    void applyWindowPreset(preset);
  }, [state.view, formOpen, onboardingNeeded]);

  const view: ViewName = state.view;
  const meta = VIEW_META[view] || VIEW_META.dashboard;
  const detailProvider = state.detailId ? state.providers.find((p) => p.id === state.detailId) : null;
  const title = view === "detail" ? detailProvider?.name || t("view.detail.title") : t(meta.title);

  const toggleTheme = () => {
    const next = document.documentElement.getAttribute("data-theme") === "light" ? "dark" : "light";
    applyTheme(next);
    if (state.settings) store.saveSettings({ ...state.settings, theme: next }).catch(() => {});
  };

  const isSettings = SETTINGS_VIEWS.includes(view);
  void tick; // 语言切换后强制重绘
  const appVersion = (state.appInfo && state.appInfo.version) || "0.1.0";
  const themeIcon = document.documentElement.getAttribute("data-theme") === "light" ? "sun" : "moon";

  const viewSections = (
    <>
      <section className={"view" + (view === "detail" ? " is-active" : "")} id="view-detail">
        {view === "detail" && <Detail />}
      </section>
      <section className={"view" + (view === "pricing" ? " is-active" : "")} id="view-pricing">
        {view === "pricing" && <Pricing />}
      </section>
      <section className={"view" + (view === "speedtest" ? " is-active" : "")} id="view-speedtest">
        {view === "speedtest" && <SpeedTest />}
      </section>
      <section className={"view" + (view === "settings" ? " is-active" : "")} id="view-settings">
        {view === "settings" && <Settings section="appearance" />}
      </section>
      <section className={"view" + (view === "appearance" ? " is-active" : "")} id="view-appearance">
        {view === "appearance" && <Settings section="appearance" />}
      </section>
      <section className={"view" + (view === "sync" ? " is-active" : "")} id="view-sync">
        {view === "sync" && <Settings section="sync" />}
      </section>
      <section className={"view" + (view === "backup" ? " is-active" : "")} id="view-backup">
        {view === "backup" && <Settings section="backup" />}
      </section>
      <section className={"view" + (view === "mcp" ? " is-active" : "")} id="view-mcp">
        {view === "mcp" && <Settings section="mcp" />}
      </section>
    </>
  );

  return (
    <ShellContext.Provider value={{ openProviderForm }}>
      {view === "dashboard" ? (
        <div className="app app-home">
          <Home />
        </div>
      ) : isSettings ? (
        <div className="app app-settings">
          <div className="settings-shell">
            <aside className="sidebar">
              <nav className="nav">
                <button
                  className="nav-item sidebar-back"
                  title={t("common.back")}
                  onClick={() => navigate("dashboard")}
                >
                  <Icon name="arrowLeft" />
                  <span>{t("settings.backHome")}</span>
                </button>
                {NAV_GROUPS.map((group) => (
                  <div className="nav-group" key={group.key}>
                    <div className="nav-group-title">{t(group.label)}</div>
                    {group.items.map((key) => {
                      const active = view === key;
                      return (
                        <button
                          key={key}
                          className={"nav-item" + (active ? " is-active" : "")}
                          onClick={() => navigate(key)}
                        >
                          <Icon name={VIEW_META[key].icon} />
                          <span>{t(VIEW_META[key].title)}</span>
                        </button>
                      );
                    })}
                  </div>
                ))}
              </nav>

              <div className="sidebar-foot">
                <div className="app-meta">
                  <span id="metaVersion">v{appVersion}</span>
                </div>
              </div>
            </aside>

            <main className="main">
              <div className="settings-page-head">
                <h1 id="viewTitle">{title}</h1>
                <span id="viewSubtitle">{t(meta.sub)}</span>
              </div>
              <div className="content" id="content">
                {viewSections}
              </div>
            </main>
          </div>
        </div>
      ) : (
        <div className="app">
          <main className="main">
            <header className="topbar">
              <div className="topbar-left">
                <button
                  className="btn btn-icon btn-ghost"
                  title={t("common.back")}
                  onClick={() => navigate("dashboard")}
                >
                  <Icon name="arrowLeft" />
                </button>
                <div className="topbar-titles">
                  <h1 id="viewTitle">{title}</h1>
                  <span className="subtitle" id="viewSubtitle">
                    {t(meta.sub)}
                  </span>
                </div>
              </div>

              <div className="topbar-right">
                {view === "pricing" && (
                  <div className="search">
                    <span id="searchIcon">
                      <Icon name="search" />
                    </span>
                    <input
                      id="searchInput"
                      spellCheck={false}
                      value={state.search}
                      placeholder={t("shell.searchPricing")}
                      onChange={(e) => setSearch(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Escape") setSearch("");
                      }}
                    />
                  </div>
                )}
                <button
                  className="btn btn-icon btn-ghost"
                  id="btnTheme"
                  title={t("shell.toggleTheme")}
                  onClick={toggleTheme}
                >
                  <Icon name={themeIcon} />
                </button>
              </div>
            </header>

            <div className="content" id="content">
              {viewSections}
            </div>
          </main>
        </div>
      )}

      <ProviderFormModal
        open={formOpen}
        provider={formProvider}
        onClose={() => setFormOpen(false)}
      />

      {onboardingNeeded && (
        <Onboarding
          onDone={(lang) => {
            setOnboardingNeeded(false);
            if (state.settings) store.saveSettings({ ...state.settings, language: lang }).catch(() => {});
          }}
        />
      )}
    </ShellContext.Provider>
  );
}
