import { type SettingsNavigation, useSettingsEdit } from "./useSettingsNavigation";
import { previewEnabled } from "../lib/conversationFiles";
import { Check, RefreshCw, Trash2, Upload } from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";
import type { AppSettings, MaintenanceStats, UpdateState, VoiceRecordMode } from "@tavcode/shared";
import { api } from "../lib/api";
import {
  VOICE_SEGMENT_MAX_SECONDS,
  VOICE_SEGMENT_MIN_SECONDS,
  clampVoiceSegmentSeconds,
  normalizeVoiceRecordMode,
} from "../lib/voiceRecorder";
import { parseImportedTheme } from "../lib/theme";
import {
  checkWebPushStatus,
  disableWebPush,
  enableWebPush,
  getNotificationCapabilities,
  requestLocalNotificationPermission,
} from "../lib/webNotifications";
import { appActions, useAppStore } from "../store/useAppStore";

import { confirmAction } from "./confirmAction";
import { RowField, Switch } from "./SettingsControls";
import { MdSelect } from "./MdSelect";

export const VoiceSection = ({ navigation }: { navigation: SettingsNavigation }) => {
  const { settings, localEnvironment, peers } = useAppStore();
  const deviceOptions = useMemo(() => {
    const list: Array<{ value: string; label: string }> = [];
    if (localEnvironment) {
      list.push({ value: localEnvironment.id, label: localEnvironment.name + (window.tavcodeDesktop ? "（本機）" : "") });
    }
    for (const p of peers) {
      if (p.isLocal) continue;
      list.push({
        value: p.id,
        label: p.status === "online" ? p.name : `${p.name}（離線）`,
      });
    }
    return list;
  }, [localEnvironment, peers]);

  const [targetEnvId, setTargetEnvId] = useState(() => localEnvironment?.id ?? "");
  useEffect(() => {
    if (!targetEnvId && localEnvironment?.id) setTargetEnvId(localEnvironment.id);
  }, [localEnvironment?.id, targetEnvId]);

  const isLocal = !targetEnvId || targetEnvId === localEnvironment?.id;
  const [remoteSettings, setRemoteSettings] = useState<AppSettings | null>(null);
  const [loadingRemote, setLoadingRemote] = useState(false);

  useEffect(() => {
    setRemoteSettings(null);
    setLoadingRemote(false);
    if (isLocal) return;
    const baseUrl = appActions.getPeerBaseUrl(targetEnvId);
    if (!baseUrl || baseUrl === "offline://device") return;
    let cancelled = false;
    setLoadingRemote(true);
    api
      .getSettings(baseUrl)
      .then((s) => {
        if (!cancelled) setRemoteSettings(s);
      })
      .catch(() => {
        if (!cancelled) setRemoteSettings(null);
      })
      .finally(() => {
        if (!cancelled) setLoadingRemote(false);
      });
    return () => {
      cancelled = true;
    };
  }, [isLocal, targetEnvId]);

  const activeSettings = isLocal ? settings : (remoteSettings ?? settings);
  const voiceMode = normalizeVoiceRecordMode(activeSettings.voiceRecordMode);
  const activeSegmentSeconds = clampVoiceSegmentSeconds(activeSettings.voiceSegmentSeconds);
  const [baseUrl, setBaseUrl] = useState(activeSettings.voiceBaseUrl ?? "");
  const [model, setModel] = useState(activeSettings.voiceModel ?? "");
  const [prompt, setPrompt] = useState(activeSettings.voicePrompt ?? "");
  const [segmentSecondsInput, setSegmentSecondsInput] = useState(String(activeSegmentSeconds));
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setBaseUrl(activeSettings.voiceBaseUrl ?? "");
    setModel(activeSettings.voiceModel ?? "");
    setPrompt(activeSettings.voicePrompt ?? "");
    setSegmentSecondsInput(String(clampVoiceSegmentSeconds(activeSettings.voiceSegmentSeconds)));
    setApiKeyInput("");
  }, [
    targetEnvId,
    activeSettings.voiceBaseUrl,
    activeSettings.voiceModel,
    activeSettings.voicePrompt,
    activeSettings.voiceSegmentSeconds,
  ]);

  const savePatch = async (patch: Partial<AppSettings> & { voiceApiKey?: string | null }) => {
    setSaving(true);
    try {
      const updated = await appActions.updateSettings(patch, isLocal ? undefined : targetEnvId);
      if (updated && !isLocal) setRemoteSettings(updated);
      if (updated && patch.voiceApiKey !== undefined) setApiKeyInput("");
    } finally {
      setSaving(false);
    }
  };

  const parsedSegmentSeconds = clampVoiceSegmentSeconds(segmentSecondsInput);
  const dirtyText =
    baseUrl.trim() !== (activeSettings.voiceBaseUrl ?? "") ||
    model.trim() !== (activeSettings.voiceModel ?? "") ||
    prompt !== (activeSettings.voicePrompt ?? "") ||
    (voiceMode !== "unlimited" && parsedSegmentSeconds !== activeSegmentSeconds) ||
    Boolean(apiKeyInput.trim());
  useSettingsEdit(navigation, dirtyText, saving);

  return (
    <div className="general">
      <div className="flex items-center justify-between gap-2">
        <h3 className="m-hide-subpage-title">語音轉錄</h3>
        {deviceOptions.length > 1 && (
          <MdSelect
            ariaLabel="選擇要設定語音的電腦"
            className="md-select-field"
            value={targetEnvId}
            options={deviceOptions}
            disabled={saving}
            onChange={async (id) => {
              if (id === targetEnvId) return;
              if (dirtyText && !(await confirmAction("要放棄尚未儲存的語音設定嗎？", "放棄變更"))) return;
              setTargetEnvId(id);
            }}
          />
        )}
      </div>
      {!isLocal && !remoteSettings ? (
        <div className="md-empty">{loadingRemote ? "讀取中…" : "無法取得這台裝置的語音設定"}</div>
      ) : <div data-defer-reload={dirtyText || undefined}>
        <RowField
          label="REST URL"
          description="語音由執行對話的電腦送出，可自訂中轉網址"
        >
          <input
            aria-label="REST URL"
            type="url"
            value={baseUrl}
            disabled={loadingRemote}
            onChange={(e) => setBaseUrl(e.target.value)}
            placeholder="留空使用 Gemini 預設網址"
            className="h-8 w-64 max-w-full rounded-(--pill) px-3 text-[12.5px] outline-none"
          />
        </RowField>

        <RowField
          label="Gemini API Key"
          description={activeSettings.hasVoiceApiKey ? "已設定（留空維持不變）" : "尚未設定，請填入 API Key"}
        >
          <div className="flex items-center gap-1.5">
            <input
              aria-label="Gemini API Key"
              type="password"
              value={apiKeyInput}
              disabled={loadingRemote}
              onChange={(e) => setApiKeyInput(e.target.value)}
              placeholder={activeSettings.hasVoiceApiKey ? "••••••••••••" : "AIza..."}
              className="h-8 w-44 max-w-full rounded-(--pill) px-3 text-[12.5px] outline-none"
            />
            {activeSettings.hasVoiceApiKey && (
              <button
                type="button"
                data-slot="button"
                disabled={saving}
                onClick={async () => {
                  if (await confirmAction("清除這台裝置的 Gemini API Key？", "清除")) await savePatch({ voiceApiKey: null });
                }}
                className="md-btn md-btn-sm md-btn-danger"
                title="清除已儲存的 API Key"
              >
                清除
              </button>
            )}
          </div>
        </RowField>

        <RowField label="模型" description="支援 Gemini 2.5 / 3.x 等所有支援音訊輸入的 REST 模型">
          <input
            type="text"
            aria-label="語音模型"
            value={model}
            disabled={loadingRemote}
            onChange={(e) => setModel(e.target.value)}
            placeholder="gemini-2.5-flash"
            className="h-8 w-52 max-w-full rounded-(--pill) px-3 text-[12.5px] outline-none"
          />
        </RowField>

        <RowField label="思考檔位" description="自動對應 Gemini 3 的 thinkingLevel 與 2.5 的 thinkingBudget">
          <MdSelect
            ariaLabel="語音轉寫思考檔位"
            className="md-select-field"
            value={activeSettings.voiceThinkingLevel ?? "off"}
            options={[
              { value: "off", label: "關閉（最快）" },
              { value: "minimal", label: "極低 (minimal)" },
              { value: "low", label: "低 (low)" },
              { value: "medium", label: "中 (medium)" },
              { value: "high", label: "高 (high)" },
            ]}
            onChange={(v) =>
              void savePatch({ voiceThinkingLevel: v as AppSettings["voiceThinkingLevel"] })
            }
          />
        </RowField>

        <RowField
          label="錄音模式"
          description={
            voiceMode === "chunked"
              ? "每段錄成獨立音檔並依序轉錄，停止時保留尾段"
              : voiceMode === "limit"
                ? "達上限秒數自動停止並轉錄"
                : "持續錄音直到手動停止"
          }
        >
          <div className="md-segmented" role="group" aria-label="錄音模式">
            {(
              [
                ["unlimited", "不限"],
                ["chunked", "分段"],
                ["limit", "上限"],
              ] as Array<[VoiceRecordMode, string]>
            ).map(([mode, label]) => (
              <button
                key={mode}
                type="button"
                aria-pressed={voiceMode === mode}
                disabled={saving || loadingRemote}
                onClick={() => {
                  if (voiceMode !== mode) void savePatch({ voiceRecordMode: mode });
                }}
              >
                {label}
              </button>
            ))}
          </div>
        </RowField>

        {voiceMode !== "unlimited" && (
          <RowField
            label={voiceMode === "chunked" ? "每段秒數" : "錄音上限（秒）"}
            description={`${VOICE_SEGMENT_MIN_SECONDS}–${VOICE_SEGMENT_MAX_SECONDS} 秒，預設 60 秒`}
          >
            <input
              type="number"
              aria-label={voiceMode === "chunked" ? "每段秒數" : "錄音上限秒數"}
              min={VOICE_SEGMENT_MIN_SECONDS}
              max={VOICE_SEGMENT_MAX_SECONDS}
              step={5}
              value={segmentSecondsInput}
              disabled={loadingRemote}
              onChange={(e) => setSegmentSecondsInput(e.target.value)}
              onBlur={() => setSegmentSecondsInput(String(clampVoiceSegmentSeconds(segmentSecondsInput)))}
              className="h-8 w-24 rounded-(--pill) px-3 text-right text-[12.5px] outline-none"
            />
          </RowField>
        )}

        <div className="setting-row !flex-col !items-stretch gap-2">
          <div>
            <div>轉錄指令</div>
          </div>
          <textarea
            aria-label="轉錄指令"
            rows={3}
            value={prompt}
            disabled={loadingRemote}
            onChange={(e) => setPrompt(e.target.value)}
            className="w-full resize-y rounded-xl p-2.5 text-[12.5px] leading-relaxed outline-none"
            style={{ background: "var(--canvas)", color: "var(--text)", border: "1px solid var(--border)" }}
          />
          <div className="flex justify-end">
            <button
              type="button"
              data-slot="button"
              disabled={saving || loadingRemote || !dirtyText}
              onClick={() => {
                const clamped = clampVoiceSegmentSeconds(segmentSecondsInput);
                setSegmentSecondsInput(String(clamped));
                void savePatch({
                  voiceBaseUrl: baseUrl.trim() || "https://generativelanguage.googleapis.com/v1beta",
                  voiceModel: model.trim() || "gemini-2.5-flash",
                  voicePrompt: prompt,
                  voiceSegmentSeconds: clamped,
                  ...(apiKeyInput.trim() ? { voiceApiKey: apiKeyInput.trim() } : {}),
                });
              }}
              className="md-btn md-btn-sm md-btn-filled"
            >
              {saving ? "儲存中…" : "儲存語音設定"}
            </button>
          </div>
        </div>
      </div>}
    </div>
  );
};

function DesktopUpdates() {
  const [state, setState] = useState<UpdateState>();
  const [error, setError] = useState(false);
  const update = window.tavcodeDesktop?.update;
  const run = (action?: "check" | "install" | boolean) => {
    update?.(action).then(value => { setState(value); setError(false); }).catch(() => setError(true));
  };
  useEffect(() => {
    if (!update) return;
    run();
    const timer = window.setInterval(() => run(), 2000);
    return () => clearInterval(timer);
  }, [update]);
  if (!update) return null;
  if (error) return <p>無法連線至桌面更新服務</p>;
  if (!state) return null;
  const { stage, version, next, percent, automatic } = state;
  const label = {
    disabled: "僅支援 Windows 安裝版", idle: "檢查是否有新版", checking: "檢查中…", current: "已是最新版本",
    downloading: "正在下載 " + next + " · " + percent + "%", ready: next + " 已下載",
    installing: "正在安裝…", error: "更新失敗",
  }[stage];
  return <>
    <h3>應用程式更新</h3>
    <div>
      <RowField label={"tavcode " + version} description={state.message || label}>
        <button className="md-btn md-btn-sm md-btn-tonal" disabled={["disabled","checking","downloading","installing"].includes(stage)}
          onClick={() => run(stage === "ready" ? "install" : "check")}>
          {stage === "ready" ? "重新啟動並安裝" : "檢查更新"}
        </button>
      </RowField>
      {stage !== "disabled" && <RowField label="自動更新" description="背景下載，結束程式與背景服務時自動安裝">
        <Switch checked={automatic} onChange={value => run(value)} />
      </RowField>}
    </div>
  </>;
}

function formatBytesMb(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(0, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function StorageMaintenanceRow() {
  const [stats, setStats] = useState<MaintenanceStats | null>(null);
  const [cleaning, setCleaning] = useState(false);

  useEffect(() => {
    let cancelled = false;
    api
      .getMaintenanceStats()
      .then((res) => {
        if (!cancelled) setStats(res);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  const handleCleanup = async () => {
    setCleaning(true);
    try {
      const res = await api.runMaintenanceCleanup({ closeIdleAgents: true, cleanTempUploads: true });
      setStats(res.stats);
      const savedBytes = res.reclaimedBytes + res.tempBytesReclaimed;
      const parts: string[] = [];
      if (savedBytes > 0) parts.push(`釋放 ${formatBytesMb(savedBytes)}`);
      if (res.eventsRemoved > 0) parts.push(`清除 ${res.eventsRemoved.toLocaleString()} 筆紀錄`);
      if (res.idleSessionsClosed > 0) parts.push(`關閉 ${res.idleSessionsClosed} 個閒置代理`);
      appActions.toast(parts.length ? `清理完成：${parts.join("、")}` : "資料庫與空間已是精簡狀態", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "清理失敗", "error");
    } finally {
      setCleaning(false);
    }
  };

  const summary = stats
    ? `資料庫 ${formatBytesMb(stats.dbBytes + stats.walBytes)}（${stats.eventCount.toLocaleString()} 筆）· 暫存 ${formatBytesMb(stats.tempUploadsBytes)} · 閒置代理 ${stats.idleAgentSessions} 個 · 服務 ${Math.round(stats.daemonMemoryMb)} MB`
    : "讀取空間使用量…";

  return (
    <RowField
      label="空間與記憶體維護"
      description={<span className="tabular-nums">{summary}</span>}
    >
      <button
        type="button"
        data-slot="button"
        disabled={cleaning}
        onClick={() => void handleCleanup()}
        className="md-btn md-btn-sm md-btn-tonal"
      >
        {cleaning ? "清理中…" : "立即清理"}
      </button>
    </RowField>
  );
}

export const GeneralSection = ({ navigation }: { navigation: SettingsNavigation }) => {
  const [preview, setPreview] = useState(previewEnabled);
  const { settings } = useAppStore();
  const [pull, setPull] = useState(() => localStorage.getItem("autoPull") !== "false");
  const [envName, setEnvName] = useState(settings.environmentName);
  const savedIdle = String(settings.agentIdleShutdownMinutes ?? 60);
  const [idle, setIdle] = useState(savedIdle);
  const validIdle = /^\d+$/.test(idle) && Number(idle) <= 10080;
  const editing = envName !== settings.environmentName || idle !== savedIdle;
  useSettingsEdit(navigation, editing);
  useEffect(() => setIdle(savedIdle), [savedIdle]);

  useEffect(() => {
    setEnvName(settings.environmentName);
  }, [settings.environmentName]);

  const worktreeDays =
    typeof settings.autoCleanWorktreeDays === "number"
      ? settings.autoCleanWorktreeDays
      : settings.autoCleanMergedWorktrees === false
        ? 0
        : 7;

  return (
    <div className="general" data-defer-reload={editing || undefined}>
      <h3>工作環境</h3>
      <div>
        <RowField label="自動拉取" description="新對話首次送出時自動更新目前分支">
          <Switch checked={pull} onChange={(value) => {
            localStorage.setItem("autoPull", String(value));
            setPull(value);
          }} />
        </RowField>
        <RowField label="機器名稱" description="顯示在對話列與跨裝置清單中">
          <div className="flex items-center gap-2">
            <input
              type="text"
              aria-label="機器名稱"
              value={envName}
              onChange={(e) => setEnvName(e.target.value)}
              className="h-8 w-44 rounded-(--pill) px-3 text-[12.5px] outline-none"
            />
            {envName.trim() && envName !== settings.environmentName && (
              <button
                type="button"
                data-slot="button"
                onClick={() => void appActions.updateSettings({ environmentName: envName.trim() })}
                className="h-8 rounded-(--pill) px-3 text-[12px] font-medium"
                style={{ background: "var(--accent)", color: "var(--accent-foreground)" }}
              >
                儲存
              </button>
            )}
          </div>
        </RowField>

        <RowField label="預設編輯器">
          <MdSelect
            ariaLabel="預設編輯器"
            className="md-select-field"
            value={settings.defaultEditor === "code" ? "vscode" : settings.defaultEditor}
            options={[
              { value: "vscode-insiders", label: "VS Code Insiders" },
              { value: "vscode", label: "VS Code" },
              { value: "cursor", label: "Cursor" },
              { value: "windsurf", label: "Windsurf" },
              { value: "zed", label: "Zed" },
            ]}
            onChange={(v) => void appActions.updateSettings({ defaultEditor: v })}
          />
        </RowField>
      </div>

      <h3>代理與上下文</h3>
      <div>
        <RowField
          label="代理閒置自動關閉"
          description={validIdle ? "工作結束後釋放記憶體。輸入 0 停用，預設 60 分鐘。" : "請輸入 0 到 10080 的整數"}
        >
          <div className="flex items-center gap-2">
            <input
              aria-label="代理閒置自動關閉分鐘數"
              type="text"
              inputMode="numeric"
              aria-invalid={!validIdle}
              className="h-8 w-20 rounded-(--pill) px-3 text-[12.5px]"
              value={idle}
              onChange={(e) => setIdle(e.target.value)}
            />
            分鐘
            {validIdle && idle !== savedIdle && (
              <button
                type="button"
                data-slot="button"
                className="h-8 rounded-(--pill) px-3 text-[12px] font-medium"
                style={{ background: "var(--accent)", color: "var(--accent-foreground)" }}
                onClick={() => {
                  setIdle(String(Number(idle)));
                  void appActions.updateSettings({ agentIdleShutdownMinutes: Number(idle) });
                }}
              >儲存</button>
            )}
          </div>
        </RowField>

        <RowField
          label="快取過期前自動壓縮"
          description="閒置達指定時間就送出 /compact，包含等待背景任務的時間"
        >
          <MdSelect
            ariaLabel="快取過期前自動壓縮"
            className="md-select-field"
            value={String(settings.autoCompactIdleMinutes ?? 45)}
            options={[
              { value: "0", label: "關閉" },
              { value: "15", label: "15 分鐘" },
              { value: "25", label: "25 分鐘" },
              { value: "30", label: "30 分鐘" },
              { value: "40", label: "40 分鐘" },
              { value: "45", label: "45 分鐘（預設）" },
              { value: "50", label: "50 分鐘" },
              { value: "55", label: "55 分鐘" },
              { value: "60", label: "60 分鐘" },
              { value: "90", label: "90 分鐘" },
              { value: "120", label: "120 分鐘" },
            ]}
            onChange={(v) => void appActions.updateSettings({ autoCompactIdleMinutes: Number(v) })}
          />
        </RowField>

        <RowField
          label="自動壓縮最低上下文"
          description="目前上下文低於此門檻時不觸發自動壓縮"
        >
          <MdSelect
            ariaLabel="自動壓縮最低上下文"
            className="md-select-field"
            value={String(settings.autoCompactMinTokens ?? 30_000)}
            options={[
              { value: "0", label: "不限" },
              { value: "10000", label: "10k tokens" },
              { value: "20000", label: "20k tokens" },
              { value: "30000", label: "30k tokens（預設）" },
              { value: "50000", label: "50k tokens" },
              { value: "80000", label: "80k tokens" },
              { value: "100000", label: "100k tokens" },
              { value: "150000", label: "150k tokens" },
            ]}
            onChange={(v) => void appActions.updateSettings({ autoCompactMinTokens: Number(v) })}
          />
        </RowField>

        <RowField
          label="額度重置後自動恢復"
          description="供應商有提供重設時間時，才會自動續送"
        >
          <Switch
            checked={settings.autoResumeEnabled !== false}
            onChange={(v) => void appActions.updateSettings({ autoResumeEnabled: v })}
          />
        </RowField>
      </div>

      <h3>儲存與自動清理</h3>
      <div>
        <RowField
          label="下一輪自動精簡工具紀錄"
          description="開始下一輪對話時，精簡上一輪工具調用的冗長輸出與內容，保留指令、參數與摘要"
        >
          <Switch
            checked={settings.compactCompletedTurns !== false}
            onChange={(v) => void appActions.updateSettings({ compactCompletedTurns: v })}
          />
        </RowField>

        <RowField
          label="自動清理已合併工作區"
          description="已合併且超過指定天數未變動時移除 worktree 與分支"
        >
          <MdSelect
            ariaLabel="自動清理已合併工作區"
            className="md-select-field"
            value={String(worktreeDays)}
            options={[
              { value: "0", label: "關閉" },
              { value: "3", label: "3 天" },
              { value: "7", label: "7 天（預設）" },
              { value: "14", label: "14 天" },
              { value: "30", label: "30 天" },
            ]}
            onChange={(v) => void appActions.updateSettings({ autoCleanWorktreeDays: Number(v) })}
          />
        </RowField>

        <RowField
          label="自動清理暫存上傳檔"
          description="清除系統暫存資料夾中超過時間的圖片與附件"
        >
          <MdSelect
            ariaLabel="自動清理暫存上傳檔"
            className="md-select-field"
            value={String(settings.autoCleanTempUploadsHours ?? 72)}
            options={[
              { value: "0", label: "關閉" },
              { value: "24", label: "1 天" },
              { value: "72", label: "3 天（預設）" },
              { value: "168", label: "7 天" },
              { value: "720", label: "30 天" },
            ]}
            onChange={(v) => void appActions.updateSettings({ autoCleanTempUploadsHours: Number(v) })}
          />
        </RowField>

        <StorageMaintenanceRow />
      </div>

      <h3>檔案</h3>
      <div><RowField label="工作面板檔案預覽" description="關閉後，本機檔案會在檔案總管顯示，遠端檔案會直接下載">
        <Switch checked={preview} onChange={enabled => {
          localStorage.setItem("tavcode.filePreview", enabled ? "on" : "off");
          setPreview(enabled);
          if (!enabled) appActions.closeSurfaceTab("preview");
        }} />
      </RowField></div>
      <h3>通知</h3>
      <div>
        {!window.tavcodeDesktop && <PushSetting />}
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
      {Boolean(window.tavcodeDesktop) && (
        <>
          <DesktopUpdates />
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
        </>
      )}
    </div>
  );
};

export const AppearanceSection: React.FC = () => {
  const { settings, themes, activeThemeId, resolvedAppearance } = useAppStore();
  const activeTheme = themes.find((t) => t.id === activeThemeId || t.palettes?.some((p) => p.id === activeThemeId));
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
    <div className="general space-y-6">
      <div>
        <RowField label="外觀模式">
          <div className="md-segmented">
            {(["system", "light", "dark"] as const).map((m) => (
              <button
                key={m}
                type="button"
                aria-pressed={settings.appearance === m}
                onClick={() => appActions.setAppearance(m)}
              >
                {m === "system" ? "系統" : m === "light" ? "淺色" : "深色"}
              </button>
            ))}
          </div>
        </RowField>
      </div>

      <section className="space-y-3 !p-0 !overflow-visible">
        <div className="flex items-center justify-between">
          <span className="text-[14px] font-semibold">主題</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              data-slot="button"
              onClick={() => void appActions.refreshThemes()}
              className="md-btn md-btn-icon"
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
              className="md-btn md-btn-tonal"
            >
              <Upload className="h-3.5 w-3.5" />
              匯入主題
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {themes.map((item) => {
            const active = item === activeTheme;
            const palette = active ? item.palettes?.find((p) => p.id === activeThemeId)?.theme : undefined;
            const { colors, variants, accent, canvas } = palette ?? item.theme;
            const lightAccent = colors.accent || accent || "#2563EB";
            const halves = [
              [colors.canvas || canvas || "#FFFFFF", lightAccent],
              [variants?.dark?.canvas || "#212123", variants?.dark?.accent || lightAccent],
            ];
            return (
              <div
                key={item.id}
                className="theme-card flex items-center justify-between rounded-2xl transition-colors"
                style={{
                  background: active ? "var(--accent-surface)" : "var(--muted)",
                  color: active ? "var(--accent-surface-foreground)" : "var(--text)",
                }}
              >
                <button type="button" aria-pressed={active} onClick={() => appActions.selectTheme(item.id)}
                  className="flex min-w-0 flex-1 items-center gap-2.5 rounded-2xl p-3 text-left">
                  <div
                    className="flex h-7 w-12 shrink-0 overflow-hidden rounded-lg border"
                    style={{ borderColor: "var(--border)" }}
                  >
                    {halves.map(([background, dot], i) => (
                      <span key={i} className="grid h-full w-1/2 place-items-center" style={{ background }}>
                        <span className="h-2 w-2 rounded-full" style={{ background: dot }} />
                      </span>
                    ))}
                  </div>
                  <span className="min-w-0 truncate text-[13px] font-medium">{item.theme.name}</span>
                  {active && <Check className="ml-auto h-4 w-4 shrink-0" style={{ color: "var(--accent)" }} />}
                </button>

                <div className="flex shrink-0 items-center gap-1">
                  {!item.builtin && (
                    <button
                      type="button"
                      onClick={async () => {
                        if (await confirmAction(`移除主題「${item.theme.name}」？`, "移除")) appActions.removeTheme(item.id);
                      }}
                      className="mr-1 rounded-(--pill) p-3 opacity-60 hover:opacity-100"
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
      </section>

      {activeTheme?.palettes && (
        <div>
          <RowField label="配色">
            <div className="palette-swatches">
              {activeTheme.palettes.map(({ id, name, theme }) => (
                <button
                  key={id}
                  type="button"
                  title={name}
                  aria-label={name}
                  aria-pressed={id === activeThemeId}
                  onClick={() => appActions.selectTheme(id)}
                  style={{
                    "--swatch": (resolvedAppearance === "dark" && theme.variants?.dark?.accent) || theme.colors.accent,
                  } as React.CSSProperties}
                />
              ))}
            </div>
          </RowField>
        </div>
      )}
    </div>
  );
};

function PushSetting() {
  const { localEnvironment, settings } = useAppStore();
  const [caps, setCaps] = useState(getNotificationCapabilities);
  const [enabled, setEnabled] = useState(false);
  const [busy, setBusy] = useState(false);

  const syncStatus = async () => {
    const nextCaps = getNotificationCapabilities();
    setCaps(nextCaps);
    if (!nextCaps.canUseWebPush) {
      setEnabled(false);
      return;
    }
    try {
      const status = await checkWebPushStatus(api, localEnvironment?.id);
      setEnabled(status.enabled);
      setCaps(getNotificationCapabilities());
    } catch {
      // keep previous state on transient network failure
    }
  };

  useEffect(() => {
    void syncStatus();
    const onVisible = () => {
      if (document.visibilityState === "visible") void syncStatus();
    };
    const onFocus = () => {
      void syncStatus();
    };
    const onSwMessage = (event: MessageEvent) => {
      if (event.data?.type === "PUSH_SUBSCRIPTION_CHANGED") void syncStatus();
    };
    let permStatus: PermissionStatus | null = null;
    const onPermChange = () => {
      void syncStatus();
    };
    if (navigator.permissions?.query) {
      void navigator.permissions
        .query({ name: "notifications" as PermissionName })
        .then((status) => {
          permStatus = status;
          status.addEventListener("change", onPermChange);
        })
        .catch(() => {});
    }
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onFocus);
    navigator.serviceWorker?.addEventListener("message", onSwMessage);
    return () => {
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onFocus);
      navigator.serviceWorker?.removeEventListener("message", onSwMessage);
      permStatus?.removeEventListener("change", onPermChange);
    };
  }, [localEnvironment?.id]);

  async function togglePush(on: boolean) {
    setBusy(true);
    try {
      const res = on
        ? await enableWebPush(api, localEnvironment?.id)
        : await disableWebPush(api);
      setEnabled(res.enabled);
      setCaps(getNotificationCapabilities());
    } catch (error) {
      setCaps(getNotificationCapabilities());
      appActions.toast(error instanceof Error ? error.message : "無法更新推播訂閱", "error");
    } finally {
      setBusy(false);
    }
  }

  async function grantBrowserNotification() {
    setBusy(true);
    try {
      const permission = await requestLocalNotificationPermission();
      setCaps(getNotificationCapabilities());
      if (permission === "granted") {
        appActions.toast("已開啟背景分頁通知權限", "success");
      } else if (permission === "denied") {
        appActions.toast("通知權限已被封鎖，請至瀏覽器網站設定允許通知", "error");
      }
    } finally {
      setBusy(false);
    }
  }

  const pushDescription = (() => {
    if (caps.isIosBrowserNotStandalone) return "iPhone / iPad 請先加入主畫面後開啟";
    if (!caps.isSecureContext) return "需要 HTTPS 或本機連線才能使用背景推播";
    if (!caps.canUseWebPush) return "此瀏覽器不支援背景推播，僅能在背景分頁時通知";
    if (caps.permission === "denied") return "通知權限已被封鎖，請至瀏覽器網站設定允許";
    if (!settings.notificationsEnabled) return "系統通知已關閉，開啟下方「系統通知」後才會發送";
    if (enabled) return "已訂閱目前主連線裝置的離線與背景推播";
    return "關閉分頁或 PWA 在背景時仍可收到重要通知";
  })();

  return (
    <>
      <RowField label="這台裝置的推播" description={pushDescription}>
        <Switch
          checked={enabled}
          disabled={!caps.canUseWebPush || caps.permission === "denied" || busy}
          onChange={togglePush}
        />
      </RowField>
      {caps.canUseWebNotifications && !caps.canUseWebPush && caps.permission !== "granted" && (
        <RowField
          label="背景分頁通知權限"
          description={
            caps.permission === "denied"
              ? "通知權限已被封鎖，請至瀏覽器網站設定允許"
              : "允許後，分頁在背景時可收到待核准與錯誤通知"
          }
        >
          <button
            type="button"
            data-slot="button"
            disabled={caps.permission === "denied" || busy}
            onClick={() => void grantBrowserNotification()}
            className="md-btn md-btn-sm md-btn-tonal"
          >
            允許通知
          </button>
        </RowField>
      )}
    </>
  );
}
