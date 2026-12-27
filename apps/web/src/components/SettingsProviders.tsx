import type { ConfigMode, DriverKind, ProviderInstance } from "@tavcode/shared";
import { deriveBadge, normalizeInstanceName } from "@tavcode/shared";
import { Download, LogIn, Plus, RefreshCw, Trash2, X } from "lucide-react";
import React, { useEffect, useState } from "react";
import { api } from "../lib/api";
import { appActions, useAppStore } from "../store/useAppStore";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

import { RowField, Switch } from "./SettingsControls";
interface InstanceDraft {
  id?: string;
  name: string;
  displayName: string;
  badge: string;
  driver: DriverKind;
  enabled: boolean;
  showInUsage: boolean;
  configMode: ConfigMode;
  configDir: string;
  accountDir: string;
  command: string;
  launchArgs: string;
  env: Array<{ key: string; value: string }>;
  defaultModel: string;
}

function instanceToDraft(inst: ProviderInstance): InstanceDraft {
  return {
    id: inst.id,
    name: inst.name,
    displayName: inst.displayName,
    badge: inst.badge,
    driver: inst.driver,
    enabled: inst.enabled,
    showInUsage: inst.showInUsage,
    configMode: inst.configMode,
    configDir: inst.configDir ?? "",
    accountDir: inst.accountDir ?? "",
    command: inst.command ?? "",
    launchArgs: (inst.launchArgs ?? []).join(" "),
    env: Object.entries(inst.env ?? {}).map(([key, value]) => ({ key, value })),
    defaultModel: inst.defaultModel ?? "",
  };
}

export const ProvidersSection: React.FC = () => {
  const { instances, runtimes } = useAppStore();
  const [selectedId, setSelectedId] = useState<string | "new">(instances[0]?.id ?? "new");
  const [draft, setDraft] = useState<InstanceDraft>(() =>
    instances[0]
      ? instanceToDraft(instances[0])
      : {
          name: "",
          displayName: "",
          badge: "",
          driver: "claude",
          enabled: true,
          showInUsage: true,
          configMode: "shared",
          configDir: "",
          accountDir: "",
          command: "",
          launchArgs: "",
          env: [],
          defaultModel: "",
        },
  );
  const [saving, setSaving] = useState(false);
  const [runtimeBusy, setRuntimeBusy] = useState<Record<string, boolean>>({});
  const [customPaths, setCustomPaths] = useState<Record<string, string>>({});

  useEffect(() => {
    const map: Record<string, string> = {};
    for (const r of runtimes) map[r.driver] = r.customBinaryPath ?? "";
    setCustomPaths(map);
  }, [runtimes]);

  useEffect(() => {
    if (selectedId === "new") return;
    const found = instances.find((i) => i.id === selectedId);
    if (found) setDraft(instanceToDraft(found));
  }, [selectedId]);

  const startNew = () => {
    setSelectedId("new");
    setDraft({
      name: "",
      displayName: "",
      badge: "",
      driver: "claude",
      enabled: true,
      showInUsage: true,
      configMode: "isolated",
      configDir: "",
      accountDir: "",
      command: "",
      launchArgs: "",
      env: [],
      defaultModel: "",
    });
  };

  const handleSave = async () => {
    const name = normalizeInstanceName(draft.name);
    if (!name) {
      appActions.toast("請輸入實例別名 (name)", "error");
      return;
    }
    const envObj: Record<string, string> = {};
    for (const pair of draft.env) {
      if (pair.key.trim()) envObj[pair.key.trim()] = pair.value;
    }
    const args = draft.launchArgs.trim() ? draft.launchArgs.trim().split(/\s+/) : [];

    setSaving(true);
    try {
      if (selectedId === "new") {
        const created = await api.createInstance({
          name,
          displayName: draft.displayName.trim() || name,
          badge: (draft.badge.trim() || deriveBadge(name)).toUpperCase().slice(0, 3),
          driver: draft.driver,
          configMode: draft.configMode,
          configDir: draft.configDir.trim() || undefined,
          accountDir: draft.accountDir.trim() || undefined,
          command: draft.command.trim() || undefined,
          launchArgs: args.length ? args : undefined,
          env: Object.keys(envObj).length ? envObj : undefined,
          defaultModel: draft.defaultModel.trim() || undefined,
          showInUsage: draft.showInUsage,
        });
        await appActions.refreshInstances();
        setSelectedId(created.id);
        appActions.toast(`已新增 ${created.displayName}`, "success");
      } else {
        await api.updateInstance(selectedId, {
          name,
          displayName: draft.displayName.trim() || name,
          badge: (draft.badge.trim() || deriveBadge(name)).toUpperCase().slice(0, 3),
          enabled: draft.enabled,
          showInUsage: draft.showInUsage,
          configMode: draft.configMode,
          configDir: draft.configDir.trim(),
          accountDir: draft.accountDir.trim(),
          command: draft.command.trim(),
          launchArgs: args,
          env: envObj,
          defaultModel: draft.defaultModel.trim(),
        });
        await appActions.refreshInstances();
        appActions.toast("已更新服務供應商", "success");
      }
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "儲存失敗", "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (id: string) => {
    if (!confirm("刪除這個服務供應商？")) return;
    try {
      await api.deleteInstance(id);
      await appActions.refreshInstances();
      startNew();
      appActions.toast("已刪除實例", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "刪除失敗", "error");
    }
  };

  const handleLogin = async (id: string) => {
    try {
      const res = await api.loginInstance(id);
      if (!res.ok) throw new Error(res.message || "無法啟動登入視窗");
      appActions.toast("已啟動登入視窗", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "啟動登入失敗", "error");
    }
  };

  const handleRuntimeAction = async (driver: DriverKind, action: "check" | "update") => {
    setRuntimeBusy((prev) => ({ ...prev, [driver]: true }));
    try {
      const result = action === "check" ? await api.checkRuntime(driver) : await api.updateRuntime(driver);
      if (result.error) throw new Error(result.error);
      await appActions.refreshRuntimes();
      appActions.toast(action === "check" ? `已檢查 ${driver}` : `已更新 ${driver}`, "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "操作失敗", "error");
    } finally {
      setRuntimeBusy((prev) => ({ ...prev, [driver]: false }));
    }
  };

  const handleSaveCustomPath = async (driver: DriverKind) => {
    try {
      await api.patchRuntime(driver, {
        customBinaryPath: customPaths[driver]?.trim() || null,
      });
      await appActions.refreshRuntimes();
      appActions.toast("已儲存自訂執行檔路徑", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "儲存路徑失敗", "error");
    }
  };

  const selectedInst = selectedId !== "new" ? instances.find((i) => i.id === selectedId) : null;

  return (
    <div className="space-y-6">
      {/* Header matching screenshot 9 */}
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-[14px] font-semibold">服務供應商</h3>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            data-slot="button"
            onClick={() => void appActions.refreshInstances()}
            className="flex h-8 w-8 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
            title="重新整理"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            data-slot="button"
            onClick={startNew}
            className="inline-flex h-8 items-center gap-1 rounded-full border px-3 text-[12px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)" }}
          >
            <Plus className="h-3.5 w-3.5" />
            新增供應商
          </button>
        </div>
      </div>

      {/* Master-detail split */}
      <div className="provider-grid">
        <div className="flex flex-col gap-1">
          {instances.map((inst) => {
            const active = selectedId === inst.id;
            return (
              <button
                key={inst.id}
                type="button"
                onClick={() => setSelectedId(inst.id)}
                className="flex items-center gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors"
                style={{
                  background: active ? "var(--secondary)" : "transparent",
                }}
              >
                <ProviderBadgeIcon driver={inst.driver} badge={inst.badge} size={16} />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-1">
                    <span className="truncate text-[12.5px] font-medium">{inst.displayName}</span>
                    {!inst.enabled && (
                      <span className="text-[10px]" style={{ color: "var(--text-muted)" }}>
                        停用
                      </span>
                    )}
                  </div>
                  <div className="truncate text-[10.5px]" style={{ color: "var(--text-muted)" }}>
                    {inst.planLabel || inst.name} · {inst.configMode === "shared" ? "共用" : "隔離"}
                  </div>
                </div>
              </button>
            );
          })}
          {selectedId === "new" && (
            <div
              className="flex items-center gap-2.5 rounded-xl px-2.5 py-2 text-[12.5px] font-medium"
              style={{ background: "var(--accent-surface)", color: "var(--accent-surface-foreground)" }}
            >
              <Plus className="h-4 w-4" />
              新實例
            </div>
          )}
        </div>

        {/* Detail editor */}
        <div
          className="space-y-4 rounded-2xl border p-4"
          style={{ background: "var(--surface)", borderColor: "var(--border)" }}
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2.5">
              <DriverIcon driver={draft.driver} size={20} />
              <div>
                <div className="text-[14px] font-semibold">
                  {selectedId === "new" ? "新增 服務供應商" : draft.displayName || draft.name}
                </div>
                {selectedInst && (
                  <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                    {selectedInst.signedIn ? "已登入" : "尚未確認登入狀態"}
                    {selectedInst.cliVersion ? ` · v${selectedInst.cliVersion}` : ""}
                  </div>
                )}
              </div>
            </div>

            <div className="flex items-center gap-2">
              {selectedId !== "new" && (
                <button
                  type="button"
                  data-slot="button"
                  onClick={() => void handleLogin(selectedId)}
                  className="inline-flex h-7 items-center gap-1 rounded-full border px-2.5 text-[11.5px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
                  style={{ borderColor: "var(--border)" }}
                >
                  <LogIn className="h-3.5 w-3.5" />
                  登入
                </button>
              )}
              <Switch checked={draft.enabled} onChange={(v) => setDraft((d) => ({ ...d, enabled: v }))} />
            </div>
          </div>

          <div className="fields">
            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>別名</span>
              <input
                type="text"
                value={draft.name}
                onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
                placeholder="例如 shared, nice, codex-work"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[12px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>

            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>顯示名稱</span>
              <input
                type="text"
                value={draft.displayName}
                onChange={(e) => setDraft((d) => ({ ...d, displayName: e.target.value }))}
                placeholder="例如 Shared Claude"
                className="h-8 w-full rounded-xl border px-3 text-[12px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>

            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>徽章</span>
              <input
                type="text"
                maxLength={3}
                value={draft.badge}
                onChange={(e) => setDraft((d) => ({ ...d, badge: e.target.value.toUpperCase() }))}
                placeholder="SH / NI"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[12px] uppercase outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>

            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>服務類型</span>
              <select
                value={draft.driver}
                disabled={selectedId !== "new"}
                onChange={(e) => setDraft((d) => ({ ...d, driver: e.target.value as DriverKind }))}
                className="h-8 w-full rounded-xl border px-3 text-[12px] outline-none disabled:opacity-60"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              >
                <option value="claude">Claude (claude-code-acp)</option>
                <option value="codex">Codex (codex-acp)</option>
                <option value="antigravity">Antigravity (antigravity-acp)</option>
              </select>
            </label>
          </div>

          <div className="divide-y border-y" style={{ borderColor: "var(--border)" }}>
            <RowField label="設定隔離模式">
              <div
                className="inline-flex rounded-full border p-0.5 text-[11.5px]"
                style={{ background: "var(--muted)", borderColor: "var(--border)" }}
              >
                {(["shared", "isolated"] as const).map((cm) => (
                  <button
                    key={cm}
                    type="button"
                    onClick={() => setDraft((d) => ({ ...d, configMode: cm }))}
                    className="rounded-full px-3 py-1 font-medium"
                    style={{
                      background: draft.configMode === cm ? "var(--surface-raised)" : "transparent",
                      color: draft.configMode === cm ? "var(--text)" : "var(--text-muted)",
                    }}
                  >
                    {cm === "shared" ? "共用" : "隔離"}
                  </button>
                ))}
              </div>
            </RowField>

            <RowField label="在用量中顯示">
              <Switch
                checked={draft.showInUsage}
                onChange={(v) => setDraft((d) => ({ ...d, showInUsage: v }))}
              />
            </RowField>
          </div>

          <div className="space-y-2.5 text-[12px]">
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>設定資料夾</span>
              <input
                type="text"
                value={draft.configDir}
                onChange={(e) => setDraft((d) => ({ ...d, configDir: e.target.value }))}
                placeholder="預設使用 ~/.claude、~/.codex 或專屬隔離目錄"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>帳號資料夾</span>
              <input
                type="text"
                value={draft.accountDir}
                onChange={(e) => setDraft((d) => ({ ...d, accountDir: e.target.value }))}
                placeholder="第二帳號獨立目錄"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>
            <div className="fields">
              <label className="space-y-1">
                <span style={{ color: "var(--text-muted)" }}>執行指令</span>
                <input
                  type="text"
                  value={draft.command}
                  onChange={(e) => setDraft((d) => ({ ...d, command: e.target.value }))}
                  placeholder="留空使用託管 ACP runtime"
                  className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                  style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
                />
              </label>
              <label className="space-y-1">
                <span style={{ color: "var(--text-muted)" }}>啟動參數</span>
                <input
                  type="text"
                  value={draft.launchArgs}
                  onChange={(e) => setDraft((d) => ({ ...d, launchArgs: e.target.value }))}
                  placeholder="以空白分隔"
                  className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                  style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
                />
              </label>
            </div>
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>預設模型</span>
              <input
                type="text"
                value={draft.defaultModel}
                onChange={(e) => setDraft((d) => ({ ...d, defaultModel: e.target.value }))}
                placeholder="由服務供應商決定"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>

            {/* 環境變數 */}
            <div className="space-y-1.5 pt-1">
              <div className="flex items-center justify-between">
                <span style={{ color: "var(--text-muted)" }}>環境變數</span>
                <button
                  type="button"
                  onClick={() => setDraft((d) => ({ ...d, env: [...d.env, { key: "", value: "" }] }))}
                  className="text-[11.5px] hover:underline"
                  style={{ color: "var(--accent)" }}
                >
                  ＋ 新增變數
                </button>
              </div>
              {draft.env.map((pair, idx) => (
                <div key={idx} className="flex items-center gap-1.5">
                  <input
                    type="text"
                    value={pair.key}
                    onChange={(e) =>
                      setDraft((d) => ({
                        ...d,
                        env: d.env.map((item, i) => (i === idx ? { ...item, key: e.target.value } : item)),
                      }))
                    }
                    placeholder="KEY"
                    className="h-7 w-2/5 rounded-lg border px-2 font-mono text-[11.5px] outline-none"
                    style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
                  />
                  <input
                    type="text"
                    value={pair.value}
                    onChange={(e) =>
                      setDraft((d) => ({
                        ...d,
                        env: d.env.map((item, i) => (i === idx ? { ...item, value: e.target.value } : item)),
                      }))
                    }
                    placeholder="value"
                    className="h-7 flex-1 rounded-lg border px-2 font-mono text-[11.5px] outline-none"
                    style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
                  />
                  <button
                    type="button"
                    onClick={() => setDraft((d) => ({ ...d, env: d.env.filter((_, i) => i !== idx) }))}
                    className="rounded p-1 opacity-60 hover:opacity-100"
                    aria-label="移除環境變數"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>

          <div className="flex items-center justify-between pt-2">
            {selectedId !== "new" ? (
              <button
                type="button"
                data-slot="button"
                onClick={() => void handleDelete(selectedId)}
                className="inline-flex h-8 items-center gap-1 rounded-full px-3 text-[12px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
                style={{ color: "var(--error)" }}
              >
                <Trash2 className="h-3.5 w-3.5" />
                刪除實例
              </button>
            ) : (
              <div />
            )}

            <button
              type="button"
              data-slot="button"
              disabled={saving}
              onClick={() => void handleSave()}
              className="h-8 rounded-full px-4 text-[12.5px] font-medium text-white disabled:opacity-50"
              style={{ background: "var(--accent)" }}
            >
              {saving ? "儲存中…" : selectedId === "new" ? "新增實例" : "儲存變更"}
            </button>
          </div>
        </div>
      </div>

      {/* ACP 執行環境 updater section */}
      <div className="space-y-2.5 pt-2">
        <h3 className="text-[14px] font-semibold">ACP 執行環境</h3>
        <div className="space-y-2">
          {runtimes.length === 0 ? (
            <div
              className="rounded-2xl border px-4 py-6 text-center text-[12.5px]"
              style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
            >
              尚未取得 ACP Runtime 資訊
            </div>
          ) : (
            runtimes.map((rt) => {
              const busy = Boolean(runtimeBusy[rt.driver]) || rt.status === "updating";
              const hasUpdate = Boolean(rt.latestVersion) && rt.installedVersion !== rt.latestVersion;
              return (
                <div
                  key={rt.driver}
                  className="space-y-2.5 rounded-2xl border p-4"
                  style={{ background: "var(--surface)", borderColor: "var(--border)" }}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5">
                      <DriverIcon driver={rt.driver} size={18} />
                      <div>
                        <div className="flex items-center gap-2 text-[13px] font-medium">
                          <span>{rt.label}</span>
                          <span
                            className="rounded-full px-2 py-0.5 text-[10.5px] font-medium"
                            style={{
                              background:
                                rt.status === "installed"
                                  ? "rgba(22, 163, 74, 0.14)"
                                  : rt.status === "error"
                                    ? "rgba(220, 38, 38, 0.14)"
                                    : "var(--muted)",
                              color:
                                rt.status === "installed"
                                  ? "var(--success)"
                                  : rt.status === "error"
                                    ? "var(--error)"
                                    : "var(--text-muted)",
                            }}
                          >
                            {
                              { missing: "未安裝", installed: "已安裝", updating: "更新中", error: "錯誤" }[
                                rt.status
                              ]
                            }
                          </span>
                        </div>
                        <div className="font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
                          {rt.packageName} · 已安裝 {rt.installedVersion ?? "無"} / 最新{" "}
                          {rt.latestVersion ?? "?"}
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        data-slot="button"
                        disabled={busy}
                        onClick={() => void handleRuntimeAction(rt.driver, "check")}
                        className="inline-flex h-7 items-center gap-1 rounded-full border px-2.5 text-[11.5px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
                        style={{ borderColor: "var(--border)" }}
                      >
                        <RefreshCw className={`h-3 w-3 ${busy ? "animate-spin" : ""}`} />
                        檢查
                      </button>
                      {rt.driver !== "antigravity" && (
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => void handleRuntimeAction(rt.driver, "update")}
                          className="inline-flex h-7 items-center gap-1 rounded-full px-2.5 text-[11.5px] font-medium disabled:opacity-50"
                          style={{
                            background: hasUpdate ? "var(--accent)" : "var(--secondary)",
                            color: hasUpdate ? "var(--accent-foreground)" : "var(--text)",
                          }}
                        >
                          <Download className="h-3 w-3" />
                          {rt.installedVersion ? "更新" : "安裝"}
                        </button>
                      )}
                    </div>
                  </div>

                  {rt.error && (
                    <div className="text-[11.5px]" style={{ color: "var(--error)" }}>
                      {rt.error}
                    </div>
                  )}

                  <div className="flex flex-col gap-1.5 sm:flex-row sm:items-center">
                    <input
                      type="text"
                      value={customPaths[rt.driver] ?? ""}
                      onChange={(e) => setCustomPaths((prev) => ({ ...prev, [rt.driver]: e.target.value }))}
                      placeholder={rt.binaryPath || "自訂執行檔路徑（留空使用預設託管路徑）"}
                      className="h-7 flex-1 rounded-lg border px-2.5 font-mono text-[11px] outline-none focus:border-[var(--focus)]"
                      style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
                    />
                    <button
                      type="button"
                      data-slot="button"
                      onClick={() => void handleSaveCustomPath(rt.driver)}
                      className="h-7 shrink-0 rounded-full border px-3 text-[11.5px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
                      style={{ borderColor: "var(--border)" }}
                    >
                      套用路徑
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
