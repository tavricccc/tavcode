import { Check, RefreshCw, Trash2, Upload } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";
import { parseImportedTheme } from "../lib/theme";
import { appActions, useAppStore } from "../store/useAppStore";

import { RowField, Switch } from "./SettingsControls";
export const GeneralSection: React.FC = () => {
  const { settings } = useAppStore();
  const [envName, setEnvName] = useState(settings.environmentName);

  useEffect(() => {
    setEnvName(settings.environmentName);
  }, [settings.environmentName]);

  return (
    <div className="general">
      <h3>工作環境</h3>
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
            value={settings.defaultEditor === "code" ? "vscode" : settings.defaultEditor}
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

      <h3>通知</h3>
      <div>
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
      </div>
      <h3>啟動與關閉</h3>
      <div>
        <RowField label="開機自動啟動背景服務" description="背景常駐執行，無終端視窗閃爍">
          <Switch
            checked={settings.autoStartDaemon}
            onChange={(v) => void appActions.updateSettings({ autoStartDaemon: v })}
          />
        </RowField>
        <RowField label="關閉視窗時縮到系統列" description="關閉視窗後仍會繼續執行任務">
          <Switch
            checked={settings.closeToTray}
            onChange={(v) => void appActions.updateSettings({ closeToTray: v })}
          />
        </RowField>
      </div>
    </div>
  );
};

export const AppearanceSection: React.FC = () => {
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
                  <div
                    className="flex h-7 w-7 shrink-0 overflow-hidden rounded-lg border"
                    style={{ borderColor: "var(--border)" }}
                  >
                    <span className="h-full w-1/2" style={{ background: lightCanvas }} />
                    <span className="h-full w-1/2" style={{ background: darkCanvas }} />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate text-[13px] font-medium">{item.theme.name}</div>
                    <div
                      className="flex items-center gap-1.5 text-[11px]"
                      style={{ color: "var(--text-muted)" }}
                    >
                      <span
                        className="inline-block h-2 w-2 rounded-full"
                        style={{ background: lightAccent }}
                      />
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
