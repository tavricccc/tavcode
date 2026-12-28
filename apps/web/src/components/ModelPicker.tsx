import type { RuntimeMode, ThinkingLevel } from "@tavcode/shared";
import { ChevronDown, Check, Settings, RefreshCw, Search, Shield, Star } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { runtimeModeLabel, thinkingLabel } from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";
import { ProviderBadgeIcon } from "./ProviderIcons";

interface ModelPickerProps {
  environmentId?: string;
  providerInstanceId: string;
  model: string;
  thinkingLevel: ThinkingLevel;
  runtimeMode: RuntimeMode;
  onChange: (patch: {
    providerInstanceId?: string;
    model?: string;
    thinkingLevel?: ThinkingLevel;
    runtimeMode?: RuntimeMode;
  }) => void;
  compact?: boolean;
}

const RUNTIME_MODES: RuntimeMode[] = ["full-access", "auto", "auto-accept-edits", "approval-required"];

import { api } from "../lib/api";
import { useIsMobile } from "../lib/useIsMobile";
import { usePresence } from "../lib/usePresence";
import { BottomSheet } from "./BottomSheet";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";
export function ModelPicker({
  environmentId,
  providerInstanceId,
  model,
  thinkingLevel,
  runtimeMode,
  onChange,
}: ModelPickerProps) {
  const isMobile = useIsMobile();
  const { instances: localInstances, instancesByEnv, localEnvironment, peers, favoriteModels, newThreadCwd } = useAppStore();
  const isLocalEnv = !environmentId || environmentId === localEnvironment?.id;
  const instances = isLocalEnv ? localInstances : (instancesByEnv[environmentId] ?? []);
  const targetPeer = isLocalEnv ? null : peers.find((p) => p.id === environmentId) ?? null;
  const targetBaseUrl = isLocalEnv
    ? undefined
    : targetPeer?.status === "online" && targetPeer.activeUrl
      ? targetPeer.activeUrl.replace(/\/$/, "")
      : "offline://device";
  const requestNo = useRef(0);
  const [open, setOpen] = useState(false),
    [rail, setRail] = useState(""),
    [query, search] = useState(""),
    [busy, setBusy] = useState(""),
    [error, setError] = useState("");
  const desktopPopup = usePresence(open && !isMobile, 180);
  const ref = useRef<HTMLDivElement>(null);
  const current = instances.find((i) => i.id === providerInstanceId);
  const selected = current?.models?.find((m) => m.id === model);
  const providers = instances.filter((i) => i.enabled);
  const rows = providers
    .flatMap((i) => (i.models ?? []).map((m) => ({ i, m, key: i.id + ":" + m.id })))
    .filter(
      ({ i, key, m }) =>
        (rail ? i.id === rail : favoriteModels.includes(key)) &&
        (m.label + " " + m.id).toLowerCase().includes(query.toLowerCase()),
    );
  const choose = ({ i, m }: (typeof rows)[number]) => {
    onChange({
      providerInstanceId: i.id,
      model: m.id,
      thinkingLevel: m.thinkingLevels?.includes(thinkingLevel)
        ? thinkingLevel
        : (m.defaultThinkingLevel ?? m.thinkingLevels?.[0] ?? thinkingLevel),
    });
    if (!m.thinkingLevels?.length) setOpen(false);
  };
  const hasEnvFavorites = providers.some((i) => (i.models ?? []).some((m) => favoriteModels.includes(i.id + ":" + m.id)));
  useEffect(() => {
    requestNo.current++;
    setBusy("");
    setRail("");
    setError("");
  }, [environmentId]);
  const load = async (id: string) => {
    const request = ++requestNo.current;
    setBusy(id);
    setError("");
    try {
      await api.discoverModels(id, newThreadCwd, targetBaseUrl);
      await appActions.refreshInstances(environmentId);
    } catch (e) {
      if (request === requestNo.current) setError(String(e));
    } finally {
      if (request === requestNo.current) setBusy("");
    }
  };
  const switchRail = (id: string) => {
    if (busy && id === rail) return;
    requestNo.current++;
    setBusy("");
    setRail(id);
    search("");
    setError("");
    if (id && !providers.find((i) => i.id === id)?.models?.length) void load(id);
  };
  useEffect(() => {
    if (!open || isMobile) return;
    function click(e: PointerEvent) {
      const target = e.target as Element | null;
      if (target?.closest?.(".md-select-menu")) return;
      if (!ref.current?.contains(target)) setOpen(false);
    }
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        setOpen(false);
      }
      if (e.ctrlKey && /^[1-9]$/.test(e.key) && rows[Number(e.key) - 1]) {
        e.preventDefault();
        choose(rows[Number(e.key) - 1]);
      }
    }
    document.addEventListener("pointerdown", click);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", click);
      document.removeEventListener("keydown", key);
    };
  });
  const manageProviders = () => {
    setOpen(false);
    appActions.openSettings("providers", environmentId);
  };
  if (!providers.length && !current && targetBaseUrl !== "offline://device") {
    return (
      <div className="picker">
        <button type="button" className="trigger" title="設定供應商" aria-label="設定供應商" onClick={manageProviders}>
          {isMobile ? <Settings /> : "設定供應商"}
        </button>
      </div>
    );
  }
  const activeAccount = providers.find((i) => i.id === rail);
  const accounts = (
    <>
      <button type="button" title="收藏" aria-label="收藏" aria-pressed={!rail} onClick={() => switchRail("")}>
        <Star fill="currentColor" /><span>收藏</span>
      </button>
      {providers.map((i) => (
        <button key={i.id} type="button" title={i.displayName} aria-label={i.displayName}
          aria-pressed={rail === i.id} onClick={() => switchRail(i.id)}>
          <ProviderBadgeIcon driver={i.driver} badge={i.badge} size={18} />
          <span className="truncate">{i.displayName}</span>
        </button>
      ))}
      <button type="button" title="管理服務供應商" aria-label="管理服務供應商" onClick={manageProviders}>
        <Settings /><span>管理</span>
      </button>
    </>
  );
  return (
    <div ref={ref} className="picker">
      <button
        type="button"
        title="選擇模型"
        aria-label={current ? `選擇模型，目前為 ${current.displayName} ${selected?.label || ""}` : "選擇模型"}
        aria-expanded={open}
        className="trigger"
        onClick={() => {
          if (!open) switchRail(hasEnvFavorites ? "" : (providers.find(i => i.id === providerInstanceId)?.id ?? providers[0]?.id ?? ""));
          setOpen(!open);
        }}
      >
        {current ? <ProviderBadgeIcon driver={current.driver} badge={current.badge} /> : isMobile && <Settings />}
        <span className="truncate">
          {selected?.label || (model && model !== "default" ? model : current?.displayName || "選擇模型")}{" "}
          {selected?.thinkingLevels?.length ? thinkingLabel(thinkingLevel) : ""}
        </span>
        {isMobile && <ChevronDown size={13} />}
      </button>
      {isMobile ? (
        <BottomSheet
          open={open}
          className="model-sheet"
          title={activeAccount?.displayName || (providers.length ? "收藏" : "選擇模型")}
          tall
          zIndex={115}
          onClose={() => setOpen(false)}
          headerRight={rail && (
            <button type="button" className="bs-icon-btn" aria-label="重新整理模型" disabled={!!busy} onClick={() => void load(rail)}>
              {busy ? <Md3eLoader size={15} /> : <RefreshCw />}
            </button>
          )}
          footer={
            <label className="bs-search">
              <Search />
              <input
                type="search"
                placeholder="搜尋模型"
                value={query}
                onChange={(e) => search(e.target.value)}
              />
            </label>
          }
        >
          <div className="bs-models">
            <nav className="bs-provider-tabs" aria-label="服務供應商">{accounts}</nav>
            <div className="bs-options" key={rail}>
              {rows.map((r) => {
                const isCurrent = r.i.id === providerInstanceId && model === r.m.id;
                return (
                  <div key={r.key} className="bs-model-row" data-current={isCurrent}>
                    <button
                      type="button"
                      className="bs-option flex-1"
                      aria-pressed={isCurrent}
                      onClick={() => {
                        choose(r);
                        setOpen(false);
                      }}
                    >
                      {!rail && <ProviderBadgeIcon driver={r.i.driver} badge={r.i.badge} />}
                      <span className="truncate">{r.m.label}</span>
                      {isCurrent && <Check className="ml-auto shrink-0" />}
                    </button>
                    <button
                      type="button"
                      className="bs-star-btn"
                      aria-pressed={favoriteModels.includes(r.key)}
                      aria-label={`收藏 ${r.m.label}`}
                      title={favoriteModels.includes(r.key) ? "取消收藏" : "收藏模型"}
                      onClick={() => appActions.toggleFavoriteModel(r.key)}
                    >
                      <Star fill={favoriteModels.includes(r.key) ? "currentColor" : "none"} />
                    </button>
                  </div>
                );
              })}
              {!rows.length && (
                <div className="empty">
                  {busy ? (
                    <Md3eLoader size={18} contained label="讀取模型中…" />
                  ) : (
                    error || (!providers.length ? "請先到「管理」新增或啟用供應商" : query ? "查無模型" : rail ? "尚未取得模型" : "尚未收藏模型")
                  )}
                </div>
              )}
            </div>
            <div className="bs-model-settings">
              {!!selected?.thinkingLevels?.length && (
                <div>
                  思考程度
                  <MdSelect ariaLabel="思考程度" value={thinkingLevel}
                    options={selected.thinkingLevels.map(value => ({ value, label: thinkingLabel(value) }))}
                    onChange={value => onChange({ thinkingLevel: value as ThinkingLevel })} />
                </div>
              )}
              <div>
                存取權限
                <MdSelect ariaLabel="存取權限" value={runtimeMode}
                  options={RUNTIME_MODES.map(value => ({ value, label: runtimeModeLabel(value) }))}
                  onChange={value => onChange({ runtimeMode: value as RuntimeMode })} />
              </div>
            </div>
          </div>
        </BottomSheet>
      ) : (
        desktopPopup.mounted && (
          <div
            data-slot="popover-popup"
            data-state={desktopPopup.exiting ? "exiting" : "open"}
            className="models popup"
          >
            <nav aria-label="服務供應商">{accounts}</nav>
            <section>
              <label>
                <Search />
                <input
                  autoFocus={
                    typeof window !== "undefined" &&
                    window.matchMedia("(hover: hover) and (pointer: fine)").matches
                  }
                  type="search"
                  placeholder="搜尋模型"
                  value={query}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      if (!e.nativeEvent.isComposing && rows.length) choose(rows[0]);
                    }
                  }}
                  onChange={(e) => search(e.target.value)}
                />
              </label>
              {rows.map((r, n) => (
                <div
                  key={r.key}
                  className="model-row"
                  data-current={r.i.id === providerInstanceId && model === r.m.id}
                >
                  <button type="button" onClick={() => choose(r)}>
                    {!rail && <ProviderBadgeIcon driver={r.i.driver} badge={r.i.badge} />}
                    <span className="truncate">{r.m.label}</span>
                    {model === r.m.id && r.i.id === providerInstanceId && <Check />}
                  </button>
                  <button
                    type="button"
                    aria-pressed={favoriteModels.includes(r.key)}
                    aria-label={`收藏 ${r.m.label}`}
                    title={favoriteModels.includes(r.key) ? "取消收藏" : "收藏模型"}
                    onClick={() => appActions.toggleFavoriteModel(r.key)}
                  >
                    <Star fill={favoriteModels.includes(r.key) ? "currentColor" : "none"} />
                  </button>
                  {n < 9 && <kbd>Ctrl+{n + 1}</kbd>}
                </div>
              ))}
              {!rows.length && (
                <div className="empty">
                  {busy ? (
                    <Md3eLoader size={18} contained label="讀取模型中…" />
                  ) : (
                    error || (!providers.length ? "請先到「管理」新增或啟用供應商" : query ? "查無模型" : rail ? "尚未取得模型" : "尚未收藏模型")
                  )}
                </div>
              )}
            </section>
            <section className="levels">
              <header>
                思考程度
                <span className="truncate ml-auto">{selected?.label}</span>
              </header>
              {selected?.thinkingLevels?.map((level) => (
                <button
                  type="button"
                  key={level}
                  aria-pressed={thinkingLevel === level}
                  onClick={() => {
                    onChange({ thinkingLevel: level });
                    setOpen(false);
                  }}
                >
                  {thinkingLabel(level)}
                  {thinkingLevel === level && <Check />}
                </button>
              ))}
              {!selected?.thinkingLevels?.length && <p className="empty">由模型決定</p>}
            </section>
            <footer>
              {rail && (
                <button
                  type="button"
                  title="重新整理模型"
                  aria-label="重新整理模型"
                  disabled={!!busy}
                  onClick={() => void load(rail)}
                >
                  {busy ? <Md3eLoader size={14} /> : <RefreshCw />}
                </button>
              )}
              {!!selected?.thinkingLevels?.length && (
                <MdSelect
                  className="level-select"
                  ariaLabel="思考程度"
                  placement="top"
                  align="right"
                  value={thinkingLevel}
                  options={selected.thinkingLevels.map((level) => ({
                    value: level,
                    label: thinkingLabel(level),
                  }))}
                  onChange={(v) => onChange({ thinkingLevel: v as ThinkingLevel })}
                />
              )}
              <Shield />
              <MdSelect
                ariaLabel="存取權限"
                placement="top"
                align="right"
                value={runtimeMode}
                options={RUNTIME_MODES.map((m) => ({
                  value: m,
                  label: runtimeModeLabel(m),
                }))}
                onChange={(v) => onChange({ runtimeMode: v as RuntimeMode })}
              />
            </footer>
          </div>
        )
      )}
    </div>
  );
}
