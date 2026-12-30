import { confirmAction } from "./confirmAction";
import type { AcpRuntimeInfo, ConfigMode, DriverKind, ProviderInstance } from "@tavcode/shared";
import { deriveBadge, normalizeInstanceName } from "@tavcode/shared";
import {
  ChevronDown,
  ChevronRight,
  Download,
  LogIn,
  Plus,
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";
import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api } from "../lib/api";
import { appActions, getDriverLabel, useAppStore } from "../store/useAppStore";
import { DriverIcon, ProviderBadgeIcon } from "./ProviderIcons";

import { RowField, Switch } from "./SettingsControls";
import { MdSelect } from "./MdSelect";
import { Md3eLoader } from "./Md3eLoader";

import { AccountStorage, RuntimeTools, useRuntimeTools } from "./RuntimeTools";
import { type SettingsNavigation, useSettingsEdit } from "./useSettingsNavigation";

interface InstanceDraft {
  id?: string;
  name: string;
  displayName: string;
  badge: string;
  driver: DriverKind;
  enabled: boolean;
  showInUsage: boolean;
  configMode: ConfigMode;
  shareHostConfig: boolean;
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
    shareHostConfig: inst.shareHostConfig !== false,
    configDir: inst.configDir ?? "",
    accountDir: inst.accountDir ?? "",
    command: inst.command ?? "",
    launchArgs: (inst.launchArgs ?? []).join(" "),
    env: Object.entries(inst.env ?? {}).map(([key, value]) => ({ key, value })),
    defaultModel: inst.defaultModel ?? "",
  };
}

function emptyDraft(configMode: ConfigMode = "isolated"): InstanceDraft {
  return {
    name: "",
    displayName: "",
    badge: "",
    driver: "claude",
    enabled: true,
    showInUsage: true,
    configMode,
    shareHostConfig: true,
    configDir: "",
    accountDir: "",
    command: "",
    launchArgs: "",
    env: [],
    defaultModel: "",
  };
}

export function ProvidersSection({ navigation }: { navigation: SettingsNavigation }) {
  const { instances: localInstances, runtimes: localRuntimes, localEnvironment, peers,
    settingsOpen, settingsEnvironmentId } = useAppStore();
  const localEnvId = localEnvironment?.id ?? "local";
  const [deviceId, setDeviceId] = useState(settingsOpen ? settingsEnvironmentId : undefined);
  const selectedEnvId = deviceId ?? localEnvId;
  const deviceOptions = useMemo(() => {
    const opts = [{ value: localEnvId, label: localEnvironment?.name || "本機" }];
    for (const p of peers) {
      if (p.isLocal || p.id === localEnvId) continue;
      opts.push({
        value: p.id,
        label: p.status === "online" ? p.name : `${p.name}（離線）`,
      });
    }
    return opts;
  }, [localEnvId, localEnvironment?.name, peers]);

  const local = selectedEnvId === localEnvId;
  const peer = peers.find((p) => p.id === selectedEnvId);
  const url = local ? undefined : peer?.status === "online" && peer.activeUrl
    ? peer.activeUrl.replace(/\/$/, "") : "offline://device";

  return (
    <ProviderDevice
      key={selectedEnvId}
      navigation={navigation}
      environmentId={selectedEnvId}
      targetBaseUrl={url}
      localInstances={localInstances}
      localRuntimes={localRuntimes}
      devicePicker={(deviceOptions.length > 1 || !local) && (
        <MdSelect ariaLabel="切換裝置" align="left" value={selectedEnvId} options={deviceOptions} onChange={setDeviceId} />
      )}
    />
  );
}

function ProviderDevice({ navigation, environmentId, targetBaseUrl, localInstances, localRuntimes, devicePicker }: {
  navigation: SettingsNavigation;
  environmentId: string;
  targetBaseUrl?: string;
  localInstances: ProviderInstance[];
  localRuntimes: AcpRuntimeInfo[];
  devicePicker: React.ReactNode;
}) {
  const { detail, setDetail } = navigation;
  const isLocal = !targetBaseUrl;
  const [remoteInstances, setRemoteInstances] = useState<ProviderInstance[]>([]);
  const [remoteRuntimes, setRemoteRuntimes] = useState<AcpRuntimeInfo[]>([]);
  const [remoteLoading, setRemoteLoading] = useState(!isLocal);
  const [remoteError, setRemoteError] = useState("");
  const [retry, setRetry] = useState(0);
  const instances = isLocal ? localInstances : remoteInstances;
  const runtimes = isLocal ? localRuntimes : remoteRuntimes;
  const selectedId = detail?.kind === "account" ? detail.id : "new";
  const runtime = detail?.kind === "runtime" ? runtimes.find((r) => r.driver === detail.driver) : undefined;
  const [draft, setDraft] = useState(() => emptyDraft());
  const original = useRef(draft);
  const aliasInput = useRef<HTMLInputElement>(null);
  const [customPath, setCustomPath] = useState("");
  const root = useRef<HTMLDivElement>(null);
  const listScroll = useRef(0);
  const [returnKey, setReturnKey] = useState("");
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [waitingLogin, setWaitingLogin] = useState<
    Record<string, { initialSignedIn: boolean; initialEmail: string | null; expiresAt: number }>
  >({});
  const lastFocusCheckRef = useRef(0);
  const [runtimeBusy, setRuntimeBusy] = useState<Record<string, boolean>>({});
  const dirty = detail?.kind === "account"
    ? JSON.stringify(original.current) !== JSON.stringify(draft)
    : Boolean(runtime && customPath !== (runtime.customBinaryPath ?? ""));

  const { tools, install: installTool, refresh: refreshTools } = useRuntimeTools(targetBaseUrl);
  const node = tools.find((tool) => tool.id === "node");
  const needsNode = Boolean(runtime && runtime.driver !== "antigravity" && node && node.status !== "installed");

  useSettingsEdit(navigation, dirty, saving);

  useLayoutEffect(() => {
    const scroller = root.current?.closest(".m-scroll-body, section");
    if (!scroller) return;
    scroller.scrollTop = detail ? 0 : listScroll.current;
    const target = detail ? root.current : root.current?.querySelector<HTMLElement>(`[data-entry="${CSS.escape(returnKey)}"]`);
    target?.focus({ preventScroll: true });
  }, [detail, returnKey]);

  useEffect(() => {
    if (!targetBaseUrl) return;
    if (targetBaseUrl === "offline://device") {
      setRemoteLoading(false);
      setRemoteError("此裝置目前離線");
      return;
    }
    let cancelled = false;
    setRemoteLoading(true);
    setRemoteError("");
    Promise.all([api.listInstances(targetBaseUrl), api.listRuntimes(targetBaseUrl)])
      .then(([insts, rts]) => {
        if (cancelled) return;
        setRemoteInstances(insts);
        setRemoteRuntimes(rts);
      })
      .catch((err) => {
        if (!cancelled) setRemoteError(err instanceof Error ? err.message : "無法連線到此裝置");
      })
      .finally(() => { if (!cancelled) setRemoteLoading(false); });
    return () => { cancelled = true; };
  }, [targetBaseUrl, retry]);

  const reloadCurrentTarget = async (alsoRefreshUsage = false) => {
    if (isLocal) {
      if (alsoRefreshUsage) await appActions.refreshUsage();
      await Promise.all([appActions.refreshInstances(), appActions.refreshRuntimes()]);
      return;
    }
    if (!targetBaseUrl || targetBaseUrl === "offline://device") return;
    if (alsoRefreshUsage) await api.refreshUsage(targetBaseUrl);
    const [insts, rts] = await Promise.all([
      api.listInstances(targetBaseUrl),
      api.listRuntimes(targetBaseUrl),
    ]);
    setRemoteInstances(insts);
    setRemoteRuntimes(rts);
  };

  const rememberList = (key: string) => {
    listScroll.current = root.current?.closest(".m-scroll-body, section")?.scrollTop ?? 0;
    setReturnKey(key);
  };
  const openAccount = (inst?: ProviderInstance) => {
    rememberList(inst?.id ?? "new");
    original.current = inst ? instanceToDraft(inst) : emptyDraft();
    setDraft(original.current);
    setShowAdvanced(false);
    setDetail({ kind: "account", id: inst?.id ?? "new", title: inst?.displayName ?? "新增供應商" });
  };

  const handleSave = async () => {
    const name = normalizeInstanceName(draft.name);
    if (!name) {
      aliasInput.current?.focus();
      appActions.toast("請輸入有效的別名", "error");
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
        const created = await api.createInstance(
          {
            name,
            displayName: draft.displayName.trim() || name,
            badge: (draft.badge.trim() || deriveBadge(name)).toUpperCase().slice(0, 3),
            driver: draft.driver,
            configMode: draft.configMode,
            shareHostConfig: draft.shareHostConfig,
            configDir: draft.configDir.trim() || undefined,
            accountDir: draft.accountDir.trim() || undefined,
            command: draft.command.trim() || undefined,
            launchArgs: args.length ? args : undefined,
            env: Object.keys(envObj).length ? envObj : undefined,
            defaultModel: draft.defaultModel.trim() || undefined,
            showInUsage: draft.showInUsage,
          },
          targetBaseUrl,
        );
        await reloadCurrentTarget();
        setDetail(null);
        appActions.toast(`已新增 ${created.displayName}`, "success");
      } else {
        await api.updateInstance(
          selectedId,
          {
            name,
            displayName: draft.displayName.trim() || name,
            badge: (draft.badge.trim() || deriveBadge(name)).toUpperCase().slice(0, 3),
            enabled: draft.enabled,
            showInUsage: draft.showInUsage,
            configMode: draft.configMode,
            shareHostConfig: draft.shareHostConfig,
            command: draft.command.trim(),
            launchArgs: args,
            env: envObj,
            defaultModel: draft.defaultModel.trim(),
          },
          targetBaseUrl,
        );
        await reloadCurrentTarget();
        setDetail(null);
        appActions.toast("已更新服務供應商", "success");
      }
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "儲存失敗", "error");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (id: string) => {
    if (!(await confirmAction(`刪除「${selectedInst?.displayName}」？`, "刪除"))) return;
    setSaving(true);
    try {
      await api.deleteInstance(id, targetBaseUrl);
      await reloadCurrentTarget();
      setDetail(null);
      appActions.toast("已刪除供應商", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "刪除失敗", "error");
    } finally {
      setSaving(false);
    }
  };

  const [loginBusy, setLoginBusy] = useState(false);
  const handleLogin = async (id: string) => {
    setLoginBusy(true);
    try {
      const targetInst = instances.find((i) => i.id === id);
      const res = await api.loginInstance(id, targetBaseUrl);
      if (!res.ok) throw new Error(res.message || "無法啟動登入視窗");
      setWaitingLogin((prev) => ({
        ...prev,
        [id]: {
          initialSignedIn: targetInst?.signedIn === true,
          initialEmail: targetInst?.accountEmail ?? null,
          expiresAt: Date.now() + 180_000,
        },
      }));
      appActions.toast("已啟動登入視窗，完成後會自動更新狀態", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "啟動登入失敗", "error");
    } finally {
      setLoginBusy(false);
    }
  };

  useEffect(() => {
    const waitingIds = Object.keys(waitingLogin);
    if (waitingIds.length === 0) return;

    const now = Date.now();
    let changed = false;
    const next = { ...waitingLogin };
    for (const id of waitingIds) {
      const meta = waitingLogin[id];
      const inst = instances.find((i) => i.id === id);
      const completed =
        !inst ||
        now >= meta.expiresAt ||
        (!meta.initialSignedIn && inst.signedIn === true) ||
        (meta.initialSignedIn && (inst.accountEmail ?? null) !== meta.initialEmail);
      if (completed) {
        delete next[id];
        changed = true;
      }
    }
    if (changed) {
      setWaitingLogin(next);
    }
  }, [instances, waitingLogin]);

  useEffect(() => {
    const waitingIds = Object.keys(waitingLogin);
    if (waitingIds.length === 0) return;
    if (targetBaseUrl === "offline://device") return;

    const checkWaiting = () => {
      const now = Date.now();
      if (now - lastFocusCheckRef.current < 2000) return;
      lastFocusCheckRef.current = now;
      void Promise.all(
        waitingIds.map((id) => api.refreshInstance(id, targetBaseUrl).catch(() => null)),
      ).then((results) => {
        if (!isLocal) {
          const updatedMap = new Map(
            results
              .filter((r): r is NonNullable<typeof r> => Boolean(r?.instance))
              .map((r) => [r.instance.id, r.instance]),
          );
          if (updatedMap.size > 0) {
            setRemoteInstances((prev) => prev.map((inst) => updatedMap.get(inst.id) ?? inst));
          }
        }
      });
    };

    const onFocus = () => checkWaiting();
    const onVisibility = () => {
      if (document.visibilityState === "visible") checkWaiting();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);

    const remoteTimer = !isLocal
      ? window.setInterval(() => {
          void api
            .listInstances(targetBaseUrl)
            .then((insts) => setRemoteInstances(insts))
            .catch(() => {});
        }, 10_000)
      : null;

    const soonestExpiry = Math.min(...Object.values(waitingLogin).map((w) => w.expiresAt));
    const expiryTimer = window.setTimeout(() => {
      const now = Date.now();
      setWaitingLogin((prev) => {
        const next: typeof prev = {};
        for (const [id, meta] of Object.entries(prev)) {
          if (meta.expiresAt > now) next[id] = meta;
        }
        return Object.keys(next).length === Object.keys(prev).length ? prev : next;
      });
    }, Math.max(500, soonestExpiry - Date.now() + 200));

    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
      if (remoteTimer !== null) window.clearInterval(remoteTimer);
      window.clearTimeout(expiryTimer);
    };
  }, [waitingLogin, isLocal, targetBaseUrl]);

  const handleRuntimeAction = async (driver: DriverKind, action: "check" | "update") => {
    setRuntimeBusy((prev) => ({ ...prev, [driver]: true }));
    try {
      const result =
        action === "check"
          ? await api.checkRuntime(driver, targetBaseUrl)
          : await api.updateRuntime(driver, targetBaseUrl);
      if (result.error) throw new Error(result.error);
      await reloadCurrentTarget();
      appActions.toast(action === "check" ? `已檢查 ${driver}` : `已更新 ${driver}`, "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "操作失敗", "error");
    } finally {
      setRuntimeBusy((prev) => ({ ...prev, [driver]: false }));
    }
  };

  /** Installs Node.js and then the runtime, following both until they are done. */
  const installWithNode = async (driver: DriverKind) => {
    setRuntimeBusy((prev) => ({ ...prev, [driver]: true }));
    try {
      await api.installRuntimeWithNode(driver, targetBaseUrl);
      for (;;) {
        await new Promise((resolve) => setTimeout(resolve, 1000));
        const [list] = await Promise.all([api.listRuntimes(targetBaseUrl), refreshTools()]);
        const current = list.find((rt) => rt.driver === driver);
        if (current?.status === "updating") continue;
        if (current?.error) throw new Error(current.error);
        break;
      }
      appActions.toast("已完成安裝", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "安裝失敗", "error");
    } finally {
      await reloadCurrentTarget().catch(() => {});
      setRuntimeBusy((prev) => ({ ...prev, [driver]: false }));
    }
  };

  const handleSaveCustomPath = async (driver: DriverKind) => {
    setSaving(true);
    try {
      await api.patchRuntime(
        driver,
        { customBinaryPath: customPath.trim() || null },
        targetBaseUrl,
      );
      await reloadCurrentTarget();
      setDetail(null);
      appActions.toast("已儲存自訂執行檔路徑", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "儲存路徑失敗", "error");
    } finally {
      setSaving(false);
    }
  };

  const selectedInst = selectedId !== "new" ? instances.find((i) => i.id === selectedId) : null;
  const hasAdvancedValues = Boolean(
    draft.command.trim() || draft.launchArgs.trim() || draft.env.length > 0,
  );

  const unavailable = remoteLoading || Boolean(remoteError) || targetBaseUrl === "offline://device";
  const busy = runtime && (runtimeBusy[runtime.driver] || runtime.status === "updating");
  return (
    <div ref={root} tabIndex={-1} className="providers" data-defer-reload={dirty || undefined}>
      {!detail && (
        <div className="provider-toolbar">
          {devicePicker || <h3>帳號</h3>}
          <button
            className="md-btn md-btn-icon ml-auto"
            title="重新整理"
            aria-label="重新整理"
            disabled={refreshing || remoteLoading || targetBaseUrl === "offline://device"}
            onClick={async () => {
              if (remoteError) return setRetry((n) => n + 1);
              setRefreshing(true);
              try {
                await reloadCurrentTarget(true);
              } catch (err) {
                appActions.toast(err instanceof Error ? err.message : "重新整理失敗", "error");
              } finally {
                setRefreshing(false);
              }
            }}
          >
            {refreshing || remoteLoading ? <Md3eLoader size={16} /> : <RefreshCw />}
          </button>
          <button className="md-btn md-btn-tonal" data-entry="new" disabled={unavailable} onClick={() => openAccount()}>
            <Plus /> 新增供應商
          </button>
        </div>
      )}
      {unavailable && <div className="md-empty" role="status">{remoteError || "正在讀取裝置…"}</div>}
      {!detail && !unavailable && (
        <>
          <div className="provider-list">
            {instances.map((inst) => (
              <button key={inst.id} data-entry={inst.id} onClick={() => openAccount(inst)}>
                <ProviderBadgeIcon driver={inst.driver} badge={inst.badge} environmentId={environmentId} size={19} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{inst.displayName}</span>
                  <small>{inst.accountEmail || inst.planLabel || inst.name}</small>
                </span>
                <span className="provider-meta" data-warn={inst.enabled && inst.signedIn === false}>
                  {!inst.enabled ? "已停用" : waitingLogin[inst.id] ? "等待登入" :
                    inst.signedIn === false ? "尚未登入" : inst.configMode === "shared" ? "共用" : "隔離"}
                </span>
                <ChevronRight />
              </button>
            ))}
            {!instances.length && <div className="md-empty">尚未新增供應商</div>}
          </div>
          <h3>ACP 執行環境</h3>
          <div className="provider-list">
            {runtimes.map((rt) => (
              <button key={rt.driver} data-entry={rt.driver} onClick={() => {
                rememberList(rt.driver);
                setCustomPath(rt.customBinaryPath ?? "");
                setDetail({ kind: "runtime", driver: rt.driver, title: rt.label + " 執行環境" });
              }}>
                <DriverIcon driver={rt.driver} size={19} />
                <span className="flex-1 truncate">{rt.label}</span>
                <span className="provider-meta" data-warn={rt.status === "error"}>
                  {runtimeBusy[rt.driver] || rt.status === "updating" ? "更新中" :
                    rt.status === "error" ? "更新失敗" : !rt.installedVersion ? "未安裝" :
                    rt.latestVersion && rt.latestVersion !== rt.installedVersion ? "可更新" : rt.installedVersion}
                </span>
                <ChevronRight />
              </button>
            ))}
            {!runtimes.length && <div className="md-empty">尚未取得執行環境資訊</div>}
          </div>
          <RuntimeTools tools={tools} onInstall={(id) => void installTool(id)} />
        </>
      )}
      {detail?.kind === "account" && (
        <fieldset disabled={unavailable || saving} className="provider-editor space-y-2">
          {selectedInst && (
            <div className="flex items-center gap-3 pb-2">
              <DriverIcon driver={draft.driver} size={20} />
              <div className="min-w-0 flex-1">
                <strong>{getDriverLabel(draft.driver)}</strong>
                <span className="provider-meta ml-2">
                  {waitingLogin[selectedId] ? "等待登入…" : selectedInst.signedIn === true ? "已登入" :
                    selectedInst.signedIn === false ? "尚未登入" : "狀態未確認"}
                </span>
                <small>{[selectedInst.accountEmail, selectedInst.cliVersion].filter(Boolean).join(" · ")}</small>
              </div>
              <button className="md-btn md-btn-tonal" disabled={loginBusy || Boolean(waitingLogin[selectedId])} onClick={() => void handleLogin(selectedId)}>
                <LogIn /> {selectedInst.signedIn ? "重新登入" : "登入"}
              </button>
            </div>
          )}
          <div className="fields">
            {selectedId === "new" && (
              <label className="text-[12px]">
                <span style={{ color: "var(--text-muted)" }}>服務類型</span>
                <MdSelect
                  ariaLabel="服務類型"
                  className="md-select-field w-full"
                  value={draft.driver}
                  options={[
                    { value: "claude", label: "Claude" },
                    { value: "codex", label: "Codex" },
                    { value: "antigravity", label: "Antigravity" },
                  ]}
                  onChange={(v) => setDraft((d) => ({ ...d, driver: v as DriverKind }))}
                />
              </label>
            )}

            <label className="text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>顯示名稱</span>
              <input
                type="text"
                value={draft.displayName}
                onChange={(e) => setDraft((d) => ({ ...d, displayName: e.target.value }))}
                placeholder="例如 工作帳號"
                className="md-input"
              />
            </label>

            <label className="text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>別名（必填）</span>
              <input
                type="text"
                ref={aliasInput}
                autoCapitalize="none"
                required
                value={draft.name}
                onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
                placeholder="例如 codex-work"
                className="md-input"
              />
            </label>

            <label className="text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>徽章</span>
              <input
                type="text"
                maxLength={3}
                value={draft.badge}
                onChange={(e) => setDraft((d) => ({ ...d, badge: e.target.value.toUpperCase() }))}
                placeholder="例如 CW"
                className="md-input uppercase"
              />
            </label>

            <label className="text-[12px]">
              <span style={{ color: "var(--text-muted)" }}>預設模型</span>
              <input
                type="text"
                value={draft.defaultModel}
                onChange={(e) => setDraft((d) => ({ ...d, defaultModel: e.target.value }))}
                placeholder="使用預設值"
                className="md-input"
              />
            </label>
          </div>

          <div className="divide-y" style={{ borderColor: "var(--border)" }}>
            {selectedInst && (
              <RowField label="啟用供應商">
                <Switch checked={draft.enabled} onChange={(v) => setDraft((d) => ({ ...d, enabled: v }))} />
              </RowField>
            )}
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

            {draft.configMode === "isolated" && (
              <RowField
                label="共用本機規則與設定"
                description="共用全域規則、技能與設定，登入憑證仍獨立"
              >
                <Switch
                  checked={draft.shareHostConfig}
                  onChange={(v) => setDraft((d) => ({ ...d, shareHostConfig: v }))}
                />
              </RowField>
            )}

            <RowField label="在用量中顯示">
              <Switch
                checked={draft.showInUsage}
                onChange={(v) => setDraft((d) => ({ ...d, showInUsage: v }))}
              />
            </RowField>
          </div>

          {/* Collapsible advanced settings */}
          <div className="pt-1">
            <button
              type="button"
              aria-expanded={showAdvanced}
              onClick={() => setShowAdvanced((v) => !v)}
              className="flex items-center gap-1 text-[12px] font-medium"
              style={{ color: "var(--text-muted)" }}
            >
              {showAdvanced ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
              <span>進階設定</span>
              {hasAdvancedValues && !showAdvanced && (
                <span className="ml-1 opacity-75">（已自訂）</span>
              )}
            </button>

            {showAdvanced && (
              <div className="mt-2 space-y-1.5 text-[12px]">
                {selectedInst && <AccountStorage instance={selectedInst} baseUrl={targetBaseUrl} />}

                {selectedId === "new" && (
                  <>
                    <label>
                      <span style={{ color: "var(--text-muted)" }}>設定資料夾</span>
                      <input
                        type="text"
                        value={draft.configDir}
                        onChange={(e) => setDraft((d) => ({ ...d, configDir: e.target.value }))}
                        placeholder="留空使用預設目錄"
                        className="md-input"
                      />
                    </label>
                    <label>
                      <span style={{ color: "var(--text-muted)" }}>帳號資料夾</span>
                      <input
                        type="text"
                        value={draft.accountDir}
                        onChange={(e) => setDraft((d) => ({ ...d, accountDir: e.target.value }))}
                        placeholder="留空使用獨立隔離目錄"
                        className="md-input"
                      />
                    </label>
                  </>
                )}
                <label>
                  <span style={{ color: "var(--text-muted)" }}>執行指令</span>
                  <input
                    type="text"
                    value={draft.command}
                    onChange={(e) => setDraft((d) => ({ ...d, command: e.target.value }))}
                    placeholder="留空使用託管 ACP 執行環境"
                    className="md-input"
                  />
                </label>
                <label>
                  <span style={{ color: "var(--text-muted)" }}>啟動參數</span>
                  <input
                    type="text"
                    value={draft.launchArgs}
                    onChange={(e) => setDraft((d) => ({ ...d, launchArgs: e.target.value }))}
                    placeholder="以空白分隔"
                    className="md-input"
                  />
                </label>

                {/* 環境變數 */}
                <div className="space-y-1.5 pt-1">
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
                        aria-label="變數名稱"
                        className="md-input !w-2/5"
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
                        aria-label="變數數值"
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
            )}
          </div>

          <div className="provider-actions">
            {selectedId !== "new" && showAdvanced ? (
              <button
                type="button"
                data-slot="button"
                onClick={() => void handleDelete(selectedId)}
                className="md-btn md-btn-danger"
              >
                <Trash2 className="h-3.5 w-3.5" />
                刪除供應商
              </button>
            ) : (
              <div />
            )}

            <button
              type="button"
              data-slot="button"
              disabled={saving || (selectedId !== "new" && !dirty)}
              onClick={() => void handleSave()}
              className="md-btn md-btn-filled"
            >
              {saving && <Md3eLoader size={13} />}
              {saving ? "儲存中…" : selectedId === "new" ? "新增供應商" : "儲存變更"}
            </button>
          </div>
        </fieldset>
      )}
      {runtime && (
        <fieldset className="provider-editor space-y-3" disabled={unavailable || busy || saving}>
          <div className="flex flex-wrap items-center gap-2">
            <DriverIcon driver={runtime.driver} size={20} />
            <div className="min-w-0 flex-1">
              <strong>{runtime.packageName}</strong>
              <small>{runtime.installedVersion ? "已安裝 " + runtime.installedVersion : "未安裝"}
                {runtime.latestVersion && " · 最新 " + runtime.latestVersion}</small>
            </div>
            <button className="md-btn md-btn-icon" title="檢查更新" aria-label="檢查更新"
              onClick={() => void handleRuntimeAction(runtime.driver, "check")}>
              {busy ? <Md3eLoader size={16} /> : <RefreshCw />}
            </button>
            {!needsNode && runtime.driver !== "antigravity" && (!runtime.installedVersion || runtime.status === "error" ||
              (runtime.latestVersion && runtime.latestVersion !== runtime.installedVersion)) && (
              <button className="md-btn md-btn-filled" onClick={() => void handleRuntimeAction(runtime.driver, "update")}>
                <Download /> {runtime.installedVersion ? "更新" : "安裝"}
              </button>
            )}
          </div>
          {needsNode && (
            <div className="provider-tool">
              <div className="min-w-0 flex-1">
                {node?.status === "installing" ? "正在安裝 Node.js" : "需要 Node.js 22 以上版本"}
                <small>{node?.error || "官方免安裝版，不需要管理員權限，裝好會接著安裝 ACP"}</small>
              </div>
              <button className="md-btn md-btn-filled" disabled={node?.status === "installing"}
                onClick={() => void installWithNode(runtime.driver)}>
                {node?.status === "installing"
                  ? <><Md3eLoader size={14} /> {node.percent != null ? `${node.percent}%` : "安裝中…"}</>
                  : <><Download /> 一鍵安裝</>}
              </button>
            </div>
          )}
          {runtime.error && <div className="minus" role="alert">{runtime.error}</div>}
          <label>
            <span>自訂執行檔路徑</span>
            <input className="md-input" value={customPath} onChange={(e) => setCustomPath(e.target.value)}
              placeholder={runtime.binaryPath || "留空使用預設路徑"} />
          </label>
          {dirty && <div className="flex justify-end">
            <button className="md-btn md-btn-tonal" onClick={() => void handleSaveCustomPath(runtime.driver)}>
              套用路徑
            </button>
          </div>}
        </fieldset>
      )}
    </div>
  );
}
