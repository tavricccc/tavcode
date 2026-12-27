import React, { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Plus, Search, Shield, Star } from "lucide-react";
import type {
  ProviderInstance,
  ProviderModelInfo,
  RuntimeMode,
  ThinkingLevel,
} from "@tavcode/shared";
import { appActions, useAppStore } from "../store/useAppStore";
import { runtimeModeLabel, thinkingLabel } from "../lib/format";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

interface ModelPickerProps {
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

const THINKING_LEVELS: ThinkingLevel[] = ["low", "medium", "high", "xhigh"];
const RUNTIME_MODES: RuntimeMode[] = [
  "full-access",
  "auto",
  "auto-accept-edits",
  "approval-required",
];

function fallbackModelsForDriver(inst: ProviderInstance): ProviderModelInfo[] {
  if (inst.models && inst.models.length > 0) return inst.models;
  if (inst.defaultModel) {
    return [{ id: inst.defaultModel, label: inst.defaultModel, thinkingLevels: THINKING_LEVELS }];
  }
  if (inst.driver === "claude") {
    return [
      { id: "claude-opus-4-6", label: "Claude Opus 4.6", thinkingLevels: THINKING_LEVELS },
      { id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", thinkingLevels: THINKING_LEVELS },
    ];
  }
  if (inst.driver === "codex") {
    return [{ id: "codex-default", label: "Codex Default", thinkingLevels: THINKING_LEVELS }];
  }
  return [
    { id: "gemini-neon", label: "Gemini Neon", thinkingLevels: THINKING_LEVELS },
    { id: "gemini-helium", label: "Gemini Helium", thinkingLevels: THINKING_LEVELS },
  ];
}

export const ModelPicker: React.FC<ModelPickerProps> = ({
  providerInstanceId,
  model,
  thinkingLevel,
  runtimeMode,
  onChange,
  compact = false,
}) => {
  const { instances, favoriteModels } = useAppStore();
  const enabledInstances = useMemo(() => instances.filter((i) => i.enabled), [instances]);

  const [open, setOpen] = useState(false);
  const [railTab, setRailTab] = useState<string>("favorites");
  const [query, setQuery] = useState("");
  const [runtimeMenuOpen, setRuntimeMenuOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  const activeInstance =
    enabledInstances.find((i) => i.id === providerInstanceId) ?? enabledInstances[0] ?? null;

  const activeModels = activeInstance ? fallbackModelsForDriver(activeInstance) : [];
  const activeModelInfo = activeModels.find((m) => m.id === model) ?? activeModels[0] ?? null;

  useEffect(() => {
    if (!open) return;
    const onDocDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
        setRuntimeMenuOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
        setRuntimeMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  // Build rows for the middle column
  const visibleRows = useMemo(() => {
    const rows: Array<{
      key: string;
      instance: ProviderInstance;
      model: ProviderModelInfo;
      isFavorite: boolean;
    }> = [];

    if (railTab === "favorites") {
      for (const inst of enabledInstances) {
        for (const m of fallbackModelsForDriver(inst)) {
          const key = `${inst.id}::${m.id}`;
          const isFav = favoriteModels.includes(key) || Boolean(m.favorite);
          if (isFav) {
            rows.push({ key, instance: inst, model: m, isFavorite: true });
          }
        }
      }
      // If user hasn't starred anything yet, show first few models across instances like T3 quick list
      if (rows.length === 0) {
        for (const inst of enabledInstances) {
          for (const m of fallbackModelsForDriver(inst).slice(0, 2)) {
            rows.push({ key: `${inst.id}::${m.id}`, instance: inst, model: m, isFavorite: false });
          }
        }
      }
    } else {
      const inst = enabledInstances.find((i) => i.id === railTab);
      if (inst) {
        for (const m of fallbackModelsForDriver(inst)) {
          const key = `${inst.id}::${m.id}`;
          rows.push({
            key,
            instance: inst,
            model: m,
            isFavorite: favoriteModels.includes(key) || Boolean(m.favorite),
          });
        }
      }
    }

    const q = query.trim().toLowerCase();
    if (!q) return rows;
    return rows.filter((r) =>
      `${r.model.label} ${r.model.id} ${r.instance.displayName} ${r.instance.name}`.toLowerCase().includes(q)
    );
  }, [railTab, enabledInstances, favoriteModels, query]);

  const selectedThinkingLevels = activeModelInfo?.thinkingLevels?.length
    ? activeModelInfo.thinkingLevels
    : THINKING_LEVELS;

  useEffect(() => {
    if (!open) return;
    const onShortcut = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey) {
        const n = Number(e.key);
        if (n >= 1 && n <= 5) {
          const row = visibleRows[n - 1];
          if (row) {
            e.preventDefault();
            onChange({
              providerInstanceId: row.instance.id,
              model: row.model.id,
              thinkingLevel: row.model.defaultThinkingLevel ?? thinkingLevel,
            });
            setOpen(false);
          }
        }
      }
    };
    window.addEventListener("keydown", onShortcut);
    return () => window.removeEventListener("keydown", onShortcut);
  }, [open, visibleRows, onChange, thinkingLevel]);

  const shortModelLabel = activeModelInfo?.label || model || activeInstance?.displayName || "選擇模型";

  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        data-slot="button"
        onClick={() => {
          if (!open) {
            setRailTab(activeInstance?.id ? "favorites" : enabledInstances[0]?.id ?? "favorites");
            setQuery("");
          }
          setOpen((v) => !v);
        }}
        className="flex h-7 items-center gap-1.5 rounded-full px-2 text-[12px] font-medium transition-colors hover:bg-black/5 dark:hover:bg-white/10"
        style={{ color: "var(--text)" }}
        title="切換模型、實例、思考強度與權限模式"
      >
        {activeInstance && (
          <ProviderBadgeIcon
            driver={activeInstance.driver}
            badge={activeInstance.badge}
            size={14}
          />
        )}
        <span className={compact ? "max-w-[110px] truncate" : "max-w-[170px] truncate"}>
          {shortModelLabel}
        </span>
        <span className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
          {thinkingLabel(thinkingLevel)}
        </span>
      </button>

      {open && (
        <div
          data-slot="popover-popup"
          className="fixed bottom-16 left-2 right-2 z-50 flex flex-col overflow-hidden rounded-2xl border shadow-2xl sm:absolute sm:bottom-9 sm:left-auto sm:right-0 sm:w-[490px]"
          style={{
            background: "var(--surface-overlay)",
            borderColor: "var(--border)",
            color: "var(--text)",
          }}
        >
          {/* Main 3-column body matching screenshot 6 */}
          <div className="flex min-h-[260px] max-h-[340px]">
            {/* Left vertical icon rail */}
            <div
              className="flex w-11 shrink-0 flex-col items-center gap-1 border-r py-2"
              style={{ borderColor: "var(--border)" }}
            >
              <button
                type="button"
                onClick={() => setRailTab("favorites")}
                className="relative flex h-8 w-8 items-center justify-center rounded-lg transition-colors hover:bg-black/5 dark:hover:bg-white/10"
                style={{
                  background: railTab === "favorites" ? "var(--accent-surface)" : "transparent",
                  color: railTab === "favorites" ? "var(--accent-surface-foreground)" : "var(--text)",
                }}
                title="常用模型"
              >
                <Star className="h-4 w-4" fill={railTab === "favorites" ? "currentColor" : "none"} />
                {railTab === "favorites" && (
                  <span
                    className="absolute -right-[5px] top-1.5 bottom-1.5 w-[2px] rounded-full"
                    style={{ background: "var(--accent)" }}
                  />
                )}
              </button>

              <div className="my-0.5 h-px w-6" style={{ background: "var(--border)" }} />

              <div className="flex min-h-0 flex-1 flex-col items-center gap-1 overflow-y-auto">
                {enabledInstances.map((inst) => {
                  const selected = railTab === inst.id;
                  return (
                    <button
                      key={inst.id}
                      type="button"
                      onClick={() => setRailTab(inst.id)}
                      className="relative flex h-8 w-8 items-center justify-center rounded-lg transition-colors hover:bg-black/5 dark:hover:bg-white/10"
                      style={{
                        background: selected ? "var(--accent-surface)" : "transparent",
                      }}
                      title={`${inst.displayName} (${inst.name})`}
                    >
                      <ProviderBadgeIcon driver={inst.driver} badge={inst.badge} size={15} />
                      {selected && (
                        <span
                          className="absolute -right-[5px] top-1.5 bottom-1.5 w-[2px] rounded-full"
                          style={{ background: "var(--accent)" }}
                        />
                      )}
                    </button>
                  );
                })}
              </div>

              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  appActions.openSettings("providers");
                }}
                className="mt-1 flex h-8 w-8 items-center justify-center rounded-lg hover:bg-black/5 dark:hover:bg-white/10"
                style={{ color: "var(--text-muted)" }}
                title="新增或管理 Provider 實例"
              >
                <Plus className="h-4 w-4" />
              </button>
            </div>

            {/* Middle model list */}
            <div className="flex min-w-0 flex-1 flex-col border-r" style={{ borderColor: "var(--border)" }}>
              <div
                className="flex h-10 shrink-0 items-center gap-2 border-b px-3"
                style={{ borderColor: "var(--border)" }}
              >
                <Search className="h-3.5 w-3.5 shrink-0 opacity-50" />
                <input
                  type="text"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="搜尋模型…"
                  className="w-full min-w-0 bg-transparent text-[12.5px] outline-none"
                  style={{ color: "var(--text)" }}
                  autoFocus
                />
              </div>

              <div className="min-h-0 flex-1 overflow-y-auto p-1.5">
                {visibleRows.length === 0 ? (
                  <div className="px-2 py-8 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
                    {enabledInstances.length === 0 ? "尚未設定 Provider 實例" : "沒有符合的模型"}
                  </div>
                ) : (
                  visibleRows.map((row, idx) => {
                    const isSelected =
                      row.instance.id === providerInstanceId && row.model.id === model;
                    return (
                      <div
                        key={row.key}
                        role="option"
                        aria-selected={isSelected}
                        onClick={() => {
                          onChange({
                            providerInstanceId: row.instance.id,
                            model: row.model.id,
                            thinkingLevel: row.model.defaultThinkingLevel ?? thinkingLevel,
                          });
                        }}
                        className="group flex cursor-pointer items-center justify-between gap-2 rounded-xl px-2.5 py-2 text-[12.5px] transition-colors"
                        style={{
                          background: isSelected ? "var(--accent-surface)" : "transparent",
                          color: isSelected ? "var(--accent-surface-foreground)" : "var(--text)",
                        }}
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <ProviderBadgeIcon
                            driver={row.instance.driver}
                            badge={row.instance.badge}
                            size={15}
                          />
                          <span className="truncate font-medium">{row.model.label}</span>
                          {isSelected && <Check className="h-3.5 w-3.5 shrink-0" />}
                        </div>

                        <div className="flex shrink-0 items-center gap-1.5">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              appActions.toggleFavoriteModel(row.key);
                            }}
                            className={`rounded p-0.5 transition-opacity ${
                              row.isFavorite ? "opacity-100" : "opacity-0 group-hover:opacity-60 hover:!opacity-100"
                            }`}
                            style={{ color: row.isFavorite ? "#d97706" : "var(--text-muted)" }}
                            title={row.isFavorite ? "取消常用" : "加入常用"}
                          >
                            <Star className="h-3.5 w-3.5" fill={row.isFavorite ? "currentColor" : "none"} />
                          </button>
                          {idx < 5 && (
                            <kbd
                              className="hidden rounded border px-1 py-0.5 font-mono text-[10px] sm:inline-block"
                              style={{
                                borderColor: "var(--border)",
                                color: "var(--text-muted)",
                              }}
                            >
                              Ctrl+{idx + 1}
                            </kbd>
                          )}
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </div>

            {/* Right Thinking Level column */}
            <div className="flex w-32 shrink-0 flex-col sm:w-36">
              <div
                className="flex h-10 shrink-0 items-center justify-between border-b px-3 text-[11.5px]"
                style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
              >
                <span className="font-medium">Thinking</span>
                <span className="max-w-[54px] truncate text-[10.5px]">
                  {shortModelLabel.split(/\s+/).pop()}
                </span>
              </div>
              <div className="flex flex-1 flex-col gap-0.5 p-1.5">
                {selectedThinkingLevels.map((lvl) => {
                  const selected = lvl === thinkingLevel;
                  return (
                    <button
                      key={lvl}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onClick={() => onChange({ thinkingLevel: lvl })}
                      className="flex items-center justify-between rounded-xl px-2.5 py-2 text-left text-[12.5px] transition-colors hover:bg-black/5 dark:hover:bg-white/5"
                      style={{
                        fontWeight: selected ? 600 : 450,
                        color: "var(--text)",
                      }}
                    >
                      <span>{thinkingLabel(lvl)}</span>
                      {selected && <Check className="h-3.5 w-3.5" />}
                    </button>
                  );
                })}
              </div>
            </div>
          </div>

          {/* Bottom runtime mode bar */}
          <div
            className="relative flex h-10 shrink-0 items-center justify-between border-t px-3"
            style={{ borderColor: "var(--border)" }}
          >
            <span className="flex items-center gap-1.5 text-[11.5px]" style={{ color: "var(--text-muted)" }}>
              {activeInstance && <DriverIcon driver={activeInstance.driver} size={13} />}
              {activeInstance ? `${activeInstance.displayName} · ${activeInstance.configMode}` : ""}
            </span>

            <div className="relative">
              <button
                type="button"
                onClick={() => setRuntimeMenuOpen((v) => !v)}
                className="flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[12px] font-medium hover:bg-black/5 dark:hover:bg-white/10"
                style={{ color: "var(--text)" }}
              >
                <Shield className="h-3.5 w-3.5 opacity-70" />
                {runtimeModeLabel(runtimeMode)}
                <ChevronDown className="h-3 w-3 opacity-60" />
              </button>

              {runtimeMenuOpen && (
                <div
                  data-slot="menu-popup"
                  className="absolute bottom-8 right-0 z-50 w-44 rounded-xl border p-1 shadow-xl"
                  style={{
                    background: "var(--surface-overlay)",
                    borderColor: "var(--border)",
                  }}
                >
                  {RUNTIME_MODES.map((m) => (
                    <button
                      key={m}
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        onChange({ runtimeMode: m });
                        setRuntimeMenuOpen(false);
                      }}
                      className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-[12px] hover:bg-black/5 dark:hover:bg-white/5"
                    >
                      <span>{runtimeModeLabel(m)}</span>
                      {runtimeMode === m && <Check className="h-3.5 w-3.5" />}
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
