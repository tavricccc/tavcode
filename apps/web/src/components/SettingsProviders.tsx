import { confirmAction } from "./confirmAction";
import type { ConfigMode, DriverKind, ProviderInstance } from "@tavcode/shared";
import { deriveBadge, normalizeInstanceName } from "@tavcode/shared";
import { CircleAlert, CircleCheck, CircleDashed, Download, LogIn, Plus, RefreshCw, Trash2, X } from "lucide-react";
import React, { useEffect, useState } from "react";
import { api } from "../lib/api";
import { appActions, useAppStore } from "../store/useAppStore";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

import { RowField, Switch } from "./SettingsControls";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";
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
      appActions.toast("請輸入實例別名", "error");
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
    if (!(await confirmAction("刪除這個服務供應商？", "刪除"))) return;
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
    <div className="space-y-7">
      {/* Header */}
      <div className="flex items-center justify-between gap-2">
        <h3 className="!m-0 text-[16px] font-semibold">服務供應商</h3>
        <div className="flex items-center gap-2">
          <button
            type="button"
            data-slot="button"
            onClick={() => void appActions.refreshInstances()}
            className="md-btn md-btn-icon"
            title="重新整理"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            data-slot="button"
            onClick={startNew}
            className="md-btn md-btn-tonal"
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
                className={`flex items-center gap-2.5 text-left transition-colors ${active ? "provider-item-active" : ""}`}
              >
                <ProviderBadgeIcon driver={inst.driver} badge={inst.badge} size={16} />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="truncate text-[13px] font-medium">{inst.displayName}</span>
                    {!inst.enabled && (
                      <span className="md-status" data-tone="muted">
                        停用
                      </span>
                    )}
                  </div>
                  <div className="truncate text-[11.5px] opacity-75">
                    {inst.planLabel || inst.name} · {inst.configMode === "shared" ? "共用" : "隔離"}
                  </div>
                </div>
              </button>
            );
          })}
          {selectedId === "new" && (
            <div
              className="provider-item-active flex items-center gap-2.5 rounded-[17px] px-3.5 py-2.5 text-[13px] font-medium"
            >
              <Plus className="h-4 w-4" />
              新實例
            </div>
          )}
        </div>

        {/* Detail editor */}
        <div className="space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2.5">
              <DriverIcon driver={draft.driver} size={20} />
              <div>
                <div className="text-[14.5px] font-semibold">
                  {selectedId === "new" ? "新增服務供應商" : draft.displayName || draft.name}
                </div>
                {selectedInst && (
                  <div className="mt-0.5 flex items-center gap-1.5 text-[11.5px]" style={{ color: "var(--text-muted)" }}>
                    <span
                      className="md-status"
                      data-tone={selectedInst.signedIn === true ? "success" : selectedInst.signedIn === false ? "warning" : "muted"}
                    >
                      {selectedInst.signedIn === true ? (
                        <CircleCheck size={12} />
                      ) : selectedInst.signedIn === false ? (
                        <CircleAlert size={12} />
                      ) : (
                        <CircleDashed size={12} />
                      )}
                      {selectedInst.signedIn === true
                        ? "已登入"
                        : selectedInst.signedIn === false
                          ? "尚未登入"
                          : "狀態未確認"}
                    </span>
                    {selectedInst.cliVersion ? <span>v{selectedInst.cliVersion}</span> : null}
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
                  className="md-btn md-btn-sm md-btn-tonal"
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
                className="md-input"
              />
            </label>

            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>顯示名稱</span>
              <input
                type="text"
                value={draft.displayName}
                onChange={(e) => setDraft((d) => ({ ...d, displayName: e.target.value }))}
                placeholder="例如 Shared Claude"
                className="md-input"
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
                className="md-input uppercase"
              />
            </label>

            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>服務類型</span>
              <MdSelect
                ariaLabel="服務類型"
                className="md-select-field w-full"
                disabled={selectedId !== "new"}
                value={draft.driver}
                options={[
                  { value: "claude", label: "Claude (claude-agent-acp)" },
                  { value: "codex", label: "Codex (codex-acp)" },
                  { value: "antigravity", label: "Antigravity (antigravity-acp)" },
                ]}
                onChange={(v) => setDraft((d) => ({ ...d, driver: v as DriverKind }))}
              />
            </label>
          </div>

          <div className="divide-y" style={{ borderColor: "var(--border)" }}>
            <RowField label="設定隔離模式">
              <div className="md-segmented">
                {(["shared", "isolated"] as const).map((cm) => (
                  <button
                    key={cm}
                    type="button"
                    aria-pressed={draft.configMode === cm}
                    onClick={() => setDraft((d) => ({ ...d, configMode: cm }))}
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

          <div className="space-y-3 text-[12px]">
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>設定資料夾</span>
              <input
                type="text"
                value={draft.configDir}
                onChange={(e) => setDraft((d) => ({ ...d, configDir: e.target.value }))}
                placeholder="預設使用 ~/.claude、~/.codex 或專屬隔離目錄"
                className="md-input"
              />
            </label>
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>帳號資料夾</span>
              <input
                type="text"
                value={draft.accountDir}
                onChange={(e) => setDraft((d) => ({ ...d, accountDir: e.target.value }))}
                placeholder="第二帳號獨立目錄"
                className="md-input"
              />
            </label>
            <div className="fields">
              <label className="space-y-1">
                <span style={{ color: "var(--text-muted)" }}>執行指令</span>
                <input
                  type="text"
                  value={draft.command}
                  onChange={(e) => setDraft((d) => ({ ...d, command: e.target.value }))}
                  placeholder="留空使用託管 ACP 執行環境"
                  className="md-input"
                />
              </label>
              <label className="space-y-1">
                <span style={{ color: "var(--text-muted)" }}>啟動參數</span>
                <input
                  type="text"
                  value={draft.launchArgs}
                  onChange={(e) => setDraft((d) => ({ ...d, launchArgs: e.target.value }))}
                  placeholder="以空白分隔"
                  className="md-input"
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
                className="md-input"
              />
            </label>

            {/* 環境變數 */}
            <div className="space-y-2 pt-1">
              <div className="flex items-center justify-between">
                <span style={{ color: "var(--text-muted)" }}>環境變數</span>
                <button
                  type="button"
                  onClick={() => setDraft((d) => ({ ...d, env: [...d.env, { key: "", value: "" }] }))}
                  className="md-btn md-btn-sm md-btn-tonal"
                >
                  <Plus className="h-3 w-3" />
                  新增變數
                </button>
              </div>
              {draft.env.map((pair, idx) => (
                <div key={idx} className="flex items-center gap-2">
                  <input
                    type="text"
                    value={pair.key}
                    onChange={(e) =>
                      setDraft((d) => ({
                        ...d,
                        env: d.env.map((item, i) => (i === idx ? { ...item, key: e.target.value } : item)),
                      }))
                    }
                    placeholder="名稱"
                    className="md-input w-2/5"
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
                    placeholder="數值"
                    className="md-input flex-1"
                  />
                  <button
                    type="button"
                    onClick={() => setDraft((d) => ({ ...d, env: d.env.filter((_, i) => i !== idx) }))}
                    className="md-btn md-btn-sm md-btn-icon"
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
                className="md-btn md-btn-danger"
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
              className="md-btn md-btn-filled"
            >
              {saving && <Md3eLoader size={13} />}
              {saving ? "儲存中…" : selectedId === "new" ? "新增實例" : "儲存變更"}
            </button>
          </div>
        </div>
      </div>

      {/* ACP 執行環境 updater section */}
      <div className="space-y-3 pt-1">
        <h3 className="!m-0 text-[16px] font-semibold">ACP 執行環境</h3>
        {runtimes.length === 0 ? (
          <div className="md-empty">尚未取得 ACP 執行環境資訊</div>
        ) : (
          <div className="md-group">
            {runtimes.map((rt) => {
              const busy = Boolean(runtimeBusy[rt.driver]) || rt.status === "updating";
              const hasUpdate = Boolean(rt.latestVersion) && rt.installedVersion !== rt.latestVersion;
              const statusTone =
                busy
                  ? "accent"
                  : rt.status === "installed"
                    ? "success"
                    : rt.status === "error"
                      ? "error"
                      : "muted";
              const statusLabel = busy
                ? "更新中"
                : ({ missing: "未安裝", installed: "已安裝", updating: "更新中", error: "錯誤" }[rt.status]);

              return (
                <div key={rt.driver} className="space-y-3 p-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex items-center gap-3">
                      <DriverIcon driver={rt.driver} size={20} />
                      <div className="space-y-0.5">
                        <div className="flex flex-wrap items-center gap-2 text-[14px] font-medium">
                          <span>{rt.label}</span>
                          <span className="md-status" data-tone={statusTone}>
                            {busy ? (
                              <Md3eLoader size={12} />
                            ) : rt.status === "installed" ? (
                              <CircleCheck size={12} />
                            ) : rt.status === "error" ? (
                              <CircleAlert size={12} />
                            ) : (
                              <CircleDashed size={12} />
                            )}
                            {statusLabel}
                          </span>
                        </div>
                        <div className="text-[12px]" style={{ color: "var(--text-muted)" }}>
                          {rt.packageName} · 已安裝 {rt.installedVersion ?? "無"} / 最新{" "}
                          {rt.latestVersion ?? "?"}
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        data-slot="button"
                        disabled={busy}
                        title="檢查更新"
                        aria-label="檢查更新"
                        onClick={() => void handleRuntimeAction(rt.driver, "check")}
                        className="md-btn md-btn-sm md-btn-icon"
                      >
                        {busy ? <Md3eLoader size={14} /> : <RefreshCw className="h-3.5 w-3.5" />}
                      </button>
                      {rt.driver !== "antigravity" && (
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => void handleRuntimeAction(rt.driver, "update")}
                          className={`md-btn md-btn-sm ${hasUpdate || !rt.installedVersion ? "md-btn-filled" : "md-btn-tonal"}`}
                        >
                          {busy ? <Md3eLoader size={12} /> : <Download className="h-3.5 w-3.5" />}
                          {rt.installedVersion ? "更新" : "安裝"}
                        </button>
                      )}
                    </div>
                  </div>

                  {rt.error && (
                    <div className="text-[12px]" style={{ color: "var(--error)" }}>
                      {rt.error}
                    </div>
                  )}

                  <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                    <input
                      type="text"
                      value={customPaths[rt.driver] ?? ""}
                      onChange={(e) => setCustomPaths((prev) => ({ ...prev, [rt.driver]: e.target.value }))}
                      placeholder={rt.binaryPath || "自訂執行檔路徑（留空使用預設託管路徑）"}
                      className="md-input flex-1"
                    />
                    <button
                      type="button"
                      data-slot="button"
                      onClick={() => void handleSaveCustomPath(rt.driver)}
                      className="md-btn md-btn-sm md-btn-tonal shrink-0"
                    >
                      套用路徑
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
};
