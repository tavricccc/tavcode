import React, { useEffect, useMemo, useRef, useState } from "react";
import qrcode from "qrcode-generator";
import {
  Activity,
  Check,
  Copy,
  Download,
  Globe,
  LogIn,
  Palette,
  Plus,
  RefreshCw,
  Search,
  Server,
  Settings,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import type {
  ConfigMode,
  DriverKind,
  PairingBundle,
  ProviderInstance,
} from "@tavcode/shared";
import { deriveBadge, normalizeInstanceName } from "@tavcode/shared";
import { api } from "../lib/api";
import { formatUptime, copyText } from "../lib/format";
import { parseImportedTheme } from "../lib/theme";
import {
  appActions,
  getDriverLabel,
  useAppStore,
  type SettingsSection,
} from "../store/useAppStore";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

const Switch: React.FC<{
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}> = ({ checked, onChange, disabled }) => (
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    data-slot="switch"
    data-checked={checked ? "true" : "false"}
    disabled={disabled}
    onClick={() => onChange(!checked)}
  >
    <span />
  </button>
);

const QrCodeSvg: React.FC<{ value: string; size?: number }> = ({ value, size = 148 }) => {
  const svgMarkup = useMemo(() => {
    try {
      const qr = qrcode(0, "M");
      qr.addData(value);
      qr.make();
      const count = qr.getModuleCount();
      const cell = size / count;
      const rects: string[] = [];
      for (let r = 0; r < count; r++) {
        for (let c = 0; c < count; c++) {
          if (qr.isDark(r, c)) {
            rects.push(
              `<rect x="${(c * cell).toFixed(2)}" y="${(r * cell).toFixed(2)}" width="${(cell + 0.1).toFixed(2)}" height="${(cell + 0.1).toFixed(2)}" fill="#0F172A"/>`
            );
          }
        }
      }
      return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" width="${size}" height="${size}" style="display:block;border-radius:10px;background:#fff;padding:8px;">${rects.join("")}</svg>`;
    } catch {
      return "";
    }
  }, [value, size]);

  if (!svgMarkup) return null;
  return <div dangerouslySetInnerHTML={{ __html: svgMarkup }} />;
};

const RowField: React.FC<{
  label: string;
  description?: string;
  children: React.ReactNode;
}> = ({ label, description, children }) => (
  <div className="flex flex-col gap-2 py-3 sm:flex-row sm:items-center sm:justify-between">
    <div className="min-w-0 pr-4">
      <div className="text-[13px] font-medium" style={{ color: "var(--text)" }}>
        {label}
      </div>
      {description && (
        <div className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
          {description}
        </div>
      )}
    </div>
    <div className="shrink-0">{children}</div>
  </div>
);

const GeneralSection: React.FC = () => {
  const { settings } = useAppStore();
  const [envName, setEnvName] = useState(settings.environmentName);

  useEffect(() => {
    setEnvName(settings.environmentName);
  }, [settings.environmentName]);

  return (
    <div className="space-y-6">
      <div
        className="divide-y rounded-2xl border px-4"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <RowField label="機器名稱" description="顯示在對話列與跨裝置清單中">
          <div className="flex items-center gap-2">
            <input
              type="text"
              value={envName}
              onChange={(e) => setEnvName(e.target.value)}
              className="h-8 w-44 rounded-full border px-3 text-[12.5px] outline-none focus:border-[var(--focus)]"
              style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
            />
            {envName.trim() && envName !== settings.environmentName && (
              <button
                type="button"
                data-slot="button"
                onClick={() => void appActions.updateSettings({ environmentName: envName.trim() })}
                className="h-8 rounded-full px-3 text-[12px] font-medium text-white"
                style={{ background: "var(--accent)" }}
              >
                儲存
              </button>
            )}
          </div>
        </RowField>

        <RowField label="預設編輯器">
          <select
            value={settings.defaultEditor}
            onChange={(e) => void appActions.updateSettings({ defaultEditor: e.target.value })}
            className="h-8 rounded-full border px-3 text-[12.5px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          >
            <option value="vscode-insiders">VS Code Insiders</option>
            <option value="vscode">VS Code</option>
            <option value="cursor">Cursor</option>
            <option value="windsurf">Windsurf</option>
            <option value="zed">Zed</option>
          </select>
        </RowField>
      </div>

      <div
        className="divide-y rounded-2xl border px-4"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <RowField label="系統通知">
          <Switch
            checked={settings.notificationsEnabled}
            onChange={(v) => void appActions.updateSettings({ notificationsEnabled: v })}
          />
        </RowField>
        <RowField label="僅在需要你處理時通知" description="待核准或發生錯誤時通知，一般完成保持安靜">
          <Switch
            checked={settings.onlyNotifyWhenNeedsYou}
            onChange={(v) => void appActions.updateSettings({ onlyNotifyWhenNeedsYou: v })}
          />
        </RowField>
        <RowField label="開機自動啟動 Daemon" description="背景常駐執行，無終端視窗閃爍">
          <Switch
            checked={settings.autoStartDaemon}
            onChange={(v) => void appActions.updateSettings({ autoStartDaemon: v })}
          />
        </RowField>
        <RowField label="關閉視窗時縮到系統列" description="保持背景 Agent 不中斷">
          <Switch
            checked={settings.closeToTray}
            onChange={(v) => void appActions.updateSettings({ closeToTray: v })}
          />
        </RowField>
      </div>
    </div>
  );
};

const AppearanceSection: React.FC = () => {
  const { settings, themes, activeThemeId } = useAppStore();
  const fileRef = useRef<HTMLInputElement>(null);

  const handleImport = async (file: File) => {
    try {
      const text = await file.text();
      const parsed = parseImportedTheme(file.name, text);
      await appActions.importTheme({ id: parsed.id, theme: parsed.theme });
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "匯入主題失敗", "error");
    }
  };

  return (
    <div className="space-y-6">
      <div
        className="rounded-2xl border px-4"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <RowField label="外觀模式">
          <div
            className="inline-flex rounded-full border p-0.5 text-[12px]"
            style={{ background: "var(--muted)", borderColor: "var(--border)" }}
          >
            {(["system", "light", "dark"] as const).map((m) => (
              <button
                key={m}
                type="button"
                onClick={() => appActions.setAppearance(m)}
                className="rounded-full px-3 py-1 font-medium transition-colors"
                style={{
                  background: settings.appearance === m ? "var(--surface-raised)" : "transparent",
                  color: settings.appearance === m ? "var(--text)" : "var(--text-muted)",
                }}
              >
                {m === "system" ? "系統" : m === "light" ? "淺色" : "深色"}
              </button>
            ))}
          </div>
        </RowField>
      </div>

      <div className="space-y-2.5">
        <div className="flex items-center justify-between">
          <span className="text-[13px] font-medium">Theme JSON v1 主題</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              data-slot="button"
              onClick={() => void appActions.refreshThemes()}
              className="flex h-8 w-8 items-center justify-center rounded-full border hover:bg-black/5 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
              title="重新載入主題"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
            <input
              ref={fileRef}
              type="file"
              accept=".json,.css"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void handleImport(file);
                e.target.value = "";
              }}
            />
            <button
              type="button"
              data-slot="button"
              onClick={() => fileRef.current?.click()}
              className="inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
            >
              <Upload className="h-3.5 w-3.5" />
              匯入 .json / .css
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {themes.map((item) => {
            const active = item.id === activeThemeId;
            const lightAccent = item.theme.colors.accent || item.theme.accent || "#2563EB";
            const lightCanvas = item.theme.colors.canvas || item.theme.canvas || "#FFFFFF";
            const darkCanvas = item.theme.variants?.dark?.canvas || "#0E0E11";
            return (
              <div
                key={item.id}
                onClick={() => appActions.selectTheme(item.id)}
                className="flex cursor-pointer items-center justify-between gap-3 rounded-2xl border p-3 transition-colors hover:opacity-95"
                style={{
                  background: active ? "var(--accent-surface)" : "var(--surface)",
                  borderColor: active ? "var(--accent)" : "var(--border)",
                }}
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  <div className="flex h-7 w-7 shrink-0 overflow-hidden rounded-lg border" style={{ borderColor: "var(--border)" }}>
                    <span className="h-full w-1/2" style={{ background: lightCanvas }} />
                    <span className="h-full w-1/2" style={{ background: darkCanvas }} />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate text-[13px] font-medium">{item.theme.name}</div>
                    <div className="flex items-center gap-1.5 text-[11px]" style={{ color: "var(--text-muted)" }}>
                      <span className="inline-block h-2 w-2 rounded-full" style={{ background: lightAccent }} />
                      <span className="truncate font-mono">{item.id}</span>
                    </div>
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-1">
                  {active && <Check className="h-4 w-4" style={{ color: "var(--accent)" }} />}
                  {!item.builtin && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        appActions.removeTheme(item.id);
                      }}
                      className="rounded-full p-1 opacity-50 hover:opacity-100"
                      title="移除本機主題"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
};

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

const ProvidersSection: React.FC = () => {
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
        }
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
  }, [selectedId, instances]);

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
          configDir: draft.configDir.trim() || undefined,
          accountDir: draft.accountDir.trim() || undefined,
          command: draft.command.trim() || undefined,
          launchArgs: args,
          env: envObj,
          defaultModel: draft.defaultModel.trim() || undefined,
        });
        await appActions.refreshInstances();
        appActions.toast("已更新 Provider 實例", "success");
      }
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "儲存失敗", "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (id: string) => {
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
      appActions.toast(res.message || "已啟動登入視窗", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "啟動登入失敗", "error");
    }
  };

  const handleRuntimeAction = async (driver: DriverKind, action: "check" | "update") => {
    setRuntimeBusy((prev) => ({ ...prev, [driver]: true }));
    try {
      if (action === "check") await api.checkRuntime(driver);
      else await api.updateRuntime(driver);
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
        <h3 className="text-[14px] font-semibold">Providers</h3>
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
            Add provider
          </button>
        </div>
      </div>

      {/* Master-detail split */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-[210px_1fr]">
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
                    {inst.planLabel || inst.name} · {inst.configMode}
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
                  {selectedId === "new" ? "新增 Provider 實例" : draft.displayName || draft.name}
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
                  Sign in
                </button>
              )}
              <Switch
                checked={draft.enabled}
                onChange={(v) => setDraft((d) => ({ ...d, enabled: v }))}
              />
            </div>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="space-y-1 text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>Agent 別名 (name)</span>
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
              <span style={{ color: "var(--text-muted)" }}>短徽章 (Badge)</span>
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
              <span style={{ color: "var(--text-muted)" }}>Driver</span>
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
                    {cm === "shared" ? "shared" : "isolated"}
                  </button>
                ))}
              </div>
            </RowField>

            <RowField label="Show in Usage">
              <Switch
                checked={draft.showInUsage}
                onChange={(v) => setDraft((d) => ({ ...d, showInUsage: v }))}
              />
            </RowField>
          </div>

          <div className="space-y-2.5 text-[12px]">
            <label className="block space-y-1">
              <span style={{ color: "var(--text-muted)" }}>Config folder（選填）</span>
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
              <span style={{ color: "var(--text-muted)" }}>Account folder（選填）</span>
              <input
                type="text"
                value={draft.accountDir}
                onChange={(e) => setDraft((d) => ({ ...d, accountDir: e.target.value }))}
                placeholder="第二帳號獨立目錄"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <label className="space-y-1">
                <span style={{ color: "var(--text-muted)" }}>Command 覆寫</span>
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
                <span style={{ color: "var(--text-muted)" }}>Launch arguments</span>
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
                placeholder="例如 claude-sonnet-4-6"
                className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
                style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
              />
            </label>

            {/* Environment variables */}
            <div className="space-y-1.5 pt-1">
              <div className="flex items-center justify-between">
                <span style={{ color: "var(--text-muted)" }}>Environment variables</span>
                <button
                  type="button"
                  onClick={() =>
                    setDraft((d) => ({ ...d, env: [...d.env, { key: "", value: "" }] }))
                  }
                  className="text-[11.5px] hover:underline"
                  style={{ color: "var(--accent)" }}
                >
                  + Add variable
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
                    onClick={() =>
                      setDraft((d) => ({ ...d, env: d.env.filter((_, i) => i !== idx) }))
                    }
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

      {/* ACP Runtimes updater section */}
      <div className="space-y-2.5 pt-2">
        <h3 className="text-[14px] font-semibold">ACP Runtimes</h3>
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
              const hasUpdate =
                Boolean(rt.latestVersion) &&
                rt.installedVersion !== rt.latestVersion;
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
                            {rt.status}
                          </span>
                        </div>
                        <div className="font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
                          {rt.packageName} · 已安裝 {rt.installedVersion ?? "無"} / 最新 {rt.latestVersion ?? "?"}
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
                      <button
                        type="button"
                        data-slot="button"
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
                      onChange={(e) =>
                        setCustomPaths((prev) => ({ ...prev, [rt.driver]: e.target.value }))
                      }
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

const EnvironmentsSection: React.FC = () => {
  const { localEnvironment, peers, settings } = useAppStore();
  const [tunnelToken, setTunnelToken] = useState("");
  const [tunnelHostname, setTunnelHostname] = useState(settings.tunnelHostname);
  const [tunnelBusy, setTunnelBusy] = useState(false);

  const [pairing, setPairing] = useState<PairingBundle | null>(null);
  const [pairUrl, setPairUrl] = useState("");
  const [pairCode, setPairCode] = useState("");
  const [pairName, setPairName] = useState("");
  const [linkBusy, setLinkBusy] = useState(false);

  useEffect(() => {
    setTunnelHostname(settings.tunnelHostname);
  }, [settings.tunnelHostname]);

  const handleRestartTunnel = async () => {
    setTunnelBusy(true);
    try {
      await api.patchSettings({
        tunnelEnabled: true,
        tunnelHostname: tunnelHostname.trim(),
        ...(tunnelToken.trim() ? { tunnelToken: tunnelToken.trim() } : {}),
      });
      await api.restartTunnel();
      setTunnelToken("");
      await appActions.refreshPeers();
      appActions.toast("已重啟 Cloudflare Tunnel", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "啟動 Tunnel 失敗", "error");
    } finally {
      setTunnelBusy(false);
    }
  };

  const handleGeneratePair = async () => {
    try {
      const bundle = await api.generatePairCode();
      setPairing(bundle);
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "產生配對碼失敗", "error");
    }
  };

  const handleLinkPeer = async () => {
    if (!pairCode.trim()) {
      appActions.toast("請輸入配對碼", "error");
      return;
    }
    setLinkBusy(true);
    try {
      await api.linkPeer({
        url: pairUrl.trim() || undefined,
        pairingCode: pairCode.trim(),
        name: pairName.trim() || undefined,
      });
      setPairUrl("");
      setPairCode("");
      setPairName("");
      await appActions.refreshPeers();
      appActions.toast("已連結遠端機器", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "連結失敗", "error");
    } finally {
      setLinkBusy(false);
    }
  };

  const qrPayload = pairing ? JSON.stringify(pairing) : "";

  return (
    <div className="space-y-5">
      {/* Local machine */}
      <div
        className="space-y-1.5 rounded-2xl border p-4 text-[12.5px]"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 font-semibold">
            <Server className="h-4 w-4 opacity-70" />
            <span>{localEnvironment?.name || settings.environmentName}</span>
            <span
              className="rounded-full px-2 py-0.5 text-[10.5px]"
              style={{ background: "rgba(22, 163, 74, 0.14)", color: "var(--success)" }}
            >
              Local
            </span>
          </div>
          <span className="font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment?.version ? `v${localEnvironment.version}` : ""}
          </span>
        </div>
        {localEnvironment?.urls?.length ? (
          <div className="space-y-0.5 font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment.urls.map((u) => (
              <div key={u}>{u}</div>
            ))}
          </div>
        ) : null}
      </div>

      {/* Cloudflare Tunnel */}
      <div
        className="space-y-3 rounded-2xl border p-4 text-[12.5px]"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 font-semibold">
            <Globe className="h-4 w-4 opacity-70" />
            <span>Cloudflare Tunnel</span>
          </div>
          <span className="text-[11px]" style={{ color: localEnvironment?.tunnelRunning ? "var(--success)" : "var(--text-muted)" }}>
            {localEnvironment?.tunnelRunning ? "運行中" : "未啟動"}
          </span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <label className="space-y-1 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>
              Tunnel Token {settings.hasTunnelToken ? "(已設定，留空保留)" : ""}
            </span>
            <input
              type="password"
              value={tunnelToken}
              onChange={(e) => setTunnelToken(e.target.value)}
              placeholder="貼上 cloudflared token"
              className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
              style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
            />
          </label>
          <label className="space-y-1 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>Hostname</span>
            <input
              type="text"
              value={tunnelHostname}
              onChange={(e) => setTunnelHostname(e.target.value)}
              placeholder="tavcode.example.com"
              className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none focus:border-[var(--focus)]"
              style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
            />
          </label>
        </div>

        <div className="flex justify-end">
          <button
            type="button"
            data-slot="button"
            disabled={tunnelBusy}
            onClick={() => void handleRestartTunnel()}
            className="h-8 rounded-full px-4 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ background: "var(--accent)" }}
          >
            {tunnelBusy ? "啟動中…" : "啟動 / 重啟 Tunnel"}
          </button>
        </div>
      </div>

      {/* Pairing & QR */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <div
          className="space-y-3 rounded-2xl border p-4 text-[12.5px]"
          style={{ background: "var(--surface)", borderColor: "var(--border)" }}
        >
          <div className="flex items-center justify-between">
            <span className="font-semibold">配對碼 / QR Code</span>
            <button
              type="button"
              data-slot="button"
              onClick={() => void handleGeneratePair()}
              className="h-7 rounded-full border px-3 text-[11.5px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
            >
              產生配對碼
            </button>
          </div>

          {pairing ? (
            <div className="flex flex-col items-center gap-2.5 pt-1">
              <QrCodeSvg value={qrPayload} size={148} />
              <button
                type="button"
                onClick={() => {
                  void copyText(pairing.pairingCode).then((ok) => {
                    if (ok) appActions.toast("已複製配對碼", "success");
                  });
                }}
                className="inline-flex items-center gap-1.5 rounded-full border px-3 py-1 font-mono text-[13px] font-semibold"
                style={{ borderColor: "var(--border)" }}
              >
                {pairing.pairingCode}
                <Copy className="h-3.5 w-3.5 opacity-60" />
              </button>
              <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                有效期限：{new Date(pairing.expiresAt).toLocaleTimeString("zh-TW")}
              </div>
            </div>
          ) : (
            <div className="py-6 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
              產生一次性配對碼以連結筆電或手機 PWA
            </div>
          )}
        </div>

        <div
          className="space-y-2.5 rounded-2xl border p-4 text-[12.5px]"
          style={{ background: "var(--surface)", borderColor: "var(--border)" }}
        >
          <div className="font-semibold">連結遠端機器</div>
          <input
            type="text"
            value={pairUrl}
            onChange={(e) => setPairUrl(e.target.value)}
            placeholder="URL（例如 https://pc.example.com 或 http://192.168.1.10:4380）"
            className="h-8 w-full rounded-xl border px-3 font-mono text-[11.5px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <input
            type="text"
            value={pairCode}
            onChange={(e) => setPairCode(e.target.value)}
            placeholder="配對碼"
            className="h-8 w-full rounded-xl border px-3 font-mono text-[12px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <input
            type="text"
            value={pairName}
            onChange={(e) => setPairName(e.target.value)}
            placeholder="顯示名稱（選填）"
            className="h-8 w-full rounded-xl border px-3 text-[12px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <div className="flex justify-end pt-1">
            <button
              type="button"
              data-slot="button"
              disabled={linkBusy}
              onClick={() => void handleLinkPeer()}
              className="h-8 rounded-full border px-4 text-[12px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
            >
              {linkBusy ? "連結中…" : "連結"}
            </button>
          </div>
        </div>
      </div>

      {/* Peer list */}
      <div className="space-y-2">
        <div className="text-[13px] font-semibold">已配對裝置</div>
        {peers.filter((p) => !p.isLocal).length === 0 ? (
          <div
            className="rounded-2xl border px-4 py-6 text-center text-[12px]"
            style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
          >
            尚未配對其他裝置
          </div>
        ) : (
          peers
            .filter((p) => !p.isLocal)
            .map((peer) => (
              <div
                key={peer.id}
                className="flex items-center justify-between gap-3 rounded-2xl border px-4 py-3 text-[12.5px]"
                style={{ background: "var(--surface)", borderColor: "var(--border)" }}
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2 font-medium">
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{
                        background:
                          peer.status === "online"
                            ? "var(--success)"
                            : peer.status === "connecting"
                              ? "var(--warning)"
                              : "var(--text-muted)",
                      }}
                    />
                    <span className="truncate">{peer.name}</span>
                  </div>
                  <div className="truncate font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
                    {peer.activeUrl || peer.urls[0] || "offline"}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => {
                    void api.deletePeer(peer.id).then(() => appActions.refreshPeers());
                  }}
                  className="rounded-full p-1.5 hover:bg-black/5 dark:hover:bg-white/10"
                  style={{ color: "var(--error)" }}
                  title="移除裝置"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            ))
        )}
      </div>
    </div>
  );
};

const ProcessesSection: React.FC = () => {
  const { processes } = useAppStore();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [killingAll, setKillingAll] = useState(false);

  const orphanCount = processes.filter((p) => p.status === "orphan").length;

  const handleKill = async (id: string, envId: string) => {
    setBusyId(id);
    try {
      const baseUrl = appActions.getPeerBaseUrl(envId);
      await api.killProcess(id, baseUrl);
      await appActions.refreshProcesses();
      appActions.toast("已終止程序", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "終止失敗", "error");
    } finally {
      setBusyId(null);
    }
  };

  const handleKillOrphans = async () => {
    setKillingAll(true);
    try {
      const res = await api.killOrphans();
      await appActions.refreshProcesses();
      appActions.toast(`已清除 ${res.killed} 個孤兒程序`, "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "清除失敗", "error");
    } finally {
      setKillingAll(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-[13px]" style={{ color: "var(--text-muted)" }}>
          共 {processes.length} 個背景程序 · {orphanCount} 個孤兒程序
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            data-slot="button"
            onClick={() => void appActions.refreshProcesses()}
            className="flex h-8 w-8 items-center justify-center rounded-full border hover:bg-black/5 dark:hover:bg-white/5"
            style={{ borderColor: "var(--border)" }}
            title="重新整理"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          {orphanCount > 0 && (
            <button
              type="button"
              data-slot="button"
              disabled={killingAll}
              onClick={() => void handleKillOrphans()}
              className="h-8 rounded-full px-3 text-[12px] font-medium text-white disabled:opacity-50"
              style={{ background: "var(--error)" }}
            >
              Kill All Orphans ({orphanCount})
            </button>
          )}
        </div>
      </div>

      {processes.length === 0 ? (
        <div
          className="rounded-2xl border px-4 py-12 text-center text-[12.5px]"
          style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
        >
          目前沒有追蹤中的背景程序
        </div>
      ) : (
        <div className="space-y-2">
          {processes.map((proc) => (
            <div
              key={proc.id}
              className="flex flex-col gap-2 rounded-2xl border p-3.5 text-[12.5px] sm:flex-row sm:items-center sm:justify-between"
              style={{ background: "var(--surface)", borderColor: "var(--border)" }}
            >
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="truncate font-medium">{proc.label || proc.commandLine}</span>
                  <span
                    className="rounded-full px-2 py-0.5 text-[10.5px] font-medium"
                    style={{
                      background:
                        proc.status === "orphan"
                          ? "rgba(220, 38, 38, 0.14)"
                          : proc.status === "detached"
                            ? "rgba(217, 119, 6, 0.14)"
                            : "rgba(22, 163, 74, 0.14)",
                      color:
                        proc.status === "orphan"
                          ? "var(--error)"
                          : proc.status === "detached"
                            ? "var(--warning)"
                            : "var(--success)",
                    }}
                  >
                    {proc.status}
                  </span>
                </div>
                <div className="truncate font-mono text-[11px]" style={{ color: "var(--text-muted)" }}>
                  PID {proc.pid} · {proc.commandLine}
                </div>
                <div className="flex flex-wrap items-center gap-2 text-[11px] tabular-nums" style={{ color: "var(--text-muted)" }}>
                  {proc.threadId && (
                    <button
                      type="button"
                      onClick={() => {
                        appActions.selectThread(proc.threadId!);
                        appActions.closeSettings();
                      }}
                      className="thread-ref-chip"
                    >
                      {proc.threadTitle || proc.threadId}
                    </button>
                  )}
                  {proc.ports.length > 0 && <span>Port: {proc.ports.join(", ")}</span>}
                  {proc.memoryMb !== null && <span>{Math.round(proc.memoryMb)} MB</span>}
                  <span>{formatUptime(proc.startedAt)}</span>
                  <span>{proc.environmentName}</span>
                </div>
              </div>

              <button
                type="button"
                data-slot="button"
                disabled={busyId === proc.id}
                onClick={() => void handleKill(proc.id, proc.environmentId)}
                className="h-7 shrink-0 rounded-full border px-3 text-[11.5px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
                style={{ borderColor: "var(--border)", color: "var(--error)" }}
              >
                Kill
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};

const NAV_ITEMS: Array<{ id: SettingsSection; label: string; icon: React.FC<{ className?: string }> }> = [
  { id: "general", label: "General", icon: Settings },
  { id: "appearance", label: "Appearance", icon: Palette },
  { id: "providers", label: "Providers", icon: Plus },
  { id: "environments", label: "Environments", icon: Server },
  { id: "processes", label: "Processes", icon: Activity },
];

export const SettingsModal: React.FC = () => {
  const { settingsOpen, settingsSection, processes } = useAppStore();
  const [navSearch, setNavSearch] = useState("");

  if (!settingsOpen) return null;

  const orphanCount = processes.filter((p) => p.status === "orphan").length;
  const visibleNav = NAV_ITEMS.filter((item) =>
    item.label.toLowerCase().includes(navSearch.trim().toLowerCase())
  );
  const currentLabel = NAV_ITEMS.find((i) => i.id === settingsSection)?.label ?? "General";

  return (
    <div
      className="modal-backdrop fixed inset-0 z-50 flex items-center justify-center p-2 sm:p-6"
      onClick={() => appActions.closeSettings()}
    >
      <div
        data-slot="dialog-popup"
        onClick={(e) => e.stopPropagation()}
        className="flex h-[86vh] w-full max-w-[960px] flex-col overflow-hidden rounded-[26px] border shadow-2xl md:flex-row"
        style={{
          background: "var(--surface-overlay)",
          borderColor: "var(--border)",
          color: "var(--text)",
        }}
      >
        {/* Left nav rail matching screenshot 5 & 9 */}
        <div
          className="flex shrink-0 flex-col border-b p-2.5 md:w-[215px] md:border-b-0 md:border-r"
          style={{ borderColor: "var(--border)", background: "var(--sidebar)" }}
        >
          <div
            className="mb-2 hidden h-8 items-center gap-1.5 rounded-full border px-2.5 md:flex"
            style={{ background: "var(--sidebar-control-surface)", borderColor: "transparent" }}
          >
            <Search className="h-3.5 w-3.5 opacity-55" />
            <input
              type="text"
              value={navSearch}
              onChange={(e) => setNavSearch(e.target.value)}
              placeholder="搜尋設定…"
              className="w-full bg-transparent text-[12px] outline-none"
            />
          </div>

          <nav className="flex gap-1 overflow-x-auto md:flex-col">
            {visibleNav.map((item) => {
              const Icon = item.icon;
              const active = settingsSection === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => appActions.setSettingsSection(item.id)}
                  className="flex shrink-0 items-center justify-between gap-2 rounded-full px-3 py-1.5 text-[12.5px] font-medium transition-colors md:w-full"
                  style={{
                    background: active ? "var(--sidebar-row-active)" : "transparent",
                    color: active ? "var(--text)" : "var(--sidebar-muted-foreground)",
                    boxShadow: active ? "inset 0 0 0 1px color-mix(in srgb, var(--accent) 40%, transparent)" : "none",
                  }}
                >
                  <span className="flex items-center gap-2">
                    <Icon className="h-3.5 w-3.5" />
                    {item.label}
                  </span>
                  {item.id === "processes" && orphanCount > 0 && (
                    <span
                      className="rounded-full px-1.5 text-[10px] font-bold text-white"
                      style={{ background: "var(--error)" }}
                    >
                      {orphanCount}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Right content pane */}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <div
            className="flex h-12 shrink-0 items-center justify-between border-b px-5"
            style={{ borderColor: "var(--border)" }}
          >
            <div className="text-[13px]" style={{ color: "var(--text-muted)" }}>
              Settings / <span className="font-medium" style={{ color: "var(--text)" }}>{currentLabel}</span>
            </div>
            <button
              type="button"
              data-slot="button"
              onClick={() => appActions.closeSettings()}
              className="flex h-8 w-8 items-center justify-center rounded-full hover:bg-black/5 dark:hover:bg-white/10"
              aria-label="關閉設定"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5 sm:px-7">
            <div className="mx-auto max-w-[680px]">
              {settingsSection === "general" && <GeneralSection />}
              {settingsSection === "appearance" && <AppearanceSection />}
              {settingsSection === "providers" && <ProvidersSection />}
              {settingsSection === "environments" && <EnvironmentsSection />}
              {settingsSection === "processes" && <ProcessesSection />}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
