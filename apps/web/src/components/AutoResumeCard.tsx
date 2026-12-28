import type { Thread } from "@tavcode/shared";
import { Clock3, Pencil, Play, X } from "lucide-react";
import React, { useEffect, useState } from "react";
import { appActions as act, autoResumeEnabled, useAppStore } from "../store/useAppStore";
import { useQuotaStandby } from "../lib/useQuotaStandby";
import { scheduleKind, schedulePause } from "../lib/threadList";
import { DriverIcon } from "./ProviderIcons";

function formatCountdown(targetIso: string, nowMs: number): string {
  const diffSec = Math.max(0, Math.ceil((Date.parse(targetIso) - nowMs) / 1000));
  if (diffSec <= 0) return "即將送出";
  const totalMin = Math.floor(diffSec / 60);
  const s = diffSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(totalMin)}:${pad(s)}`;
}

function Countdown({ target }: { target: string }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const end = Date.parse(target);
    if (end <= Date.now()) return;
    const timer = setInterval(() => {
      const time = Date.now();
      setNow(time);
      if (time >= end) clearInterval(timer);
    }, 1000);
    return () => clearInterval(timer);
  }, [target]);
  return <span>{formatCountdown(target, now)}</span>;
}

export function pauseReason(thread: Thread) {
  return schedulePause(thread, autoResumeEnabled(thread.environmentId));
}

export const AutoResumeCard: React.FC<{
  thread?: Thread;
  scopeId?: string;
  providerInstanceId?: string;
  environmentId?: string;
}> = ({ thread, scopeId, providerInstanceId, environmentId }) => {
  const { instances, instancesByEnv } = useAppStore();
  const ar = thread?.autoResume;
  const paused = thread ? pauseReason(thread) : undefined;
  const resolvedScopeId = scopeId ?? thread?.id ?? "new";
  const resolvedProviderId = thread?.providerInstanceId ?? providerInstanceId;
  const resolvedEnvId = thread?.environmentId ?? environmentId;
  const { resetAt: standbyResetAt, active: standbyActive, overrideKey, defaultEnabled } =
    useQuotaStandby(resolvedScopeId, ar ? undefined : resolvedProviderId, resolvedEnvId);
  const [busy, setBusy] = useState(false);

  if (!ar && !standbyResetAt) return null;

  const resetTimeText = standbyResetAt
    ? new Date(standbyResetAt).toLocaleTimeString("zh-TW", {
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
      })
    : "";

  if (!ar && standbyResetAt && !standbyActive) {
    const manuallyCancelled = defaultEnabled;
    return (
      <div className="ar-card is-bypassed" role="region" aria-label="自動恢復排程">
        <div className="ar-bypass-row">
          <Clock3 size={14} className="ar-bypass-icon" />
          <span className="ar-bypass-text truncate">
            {manuallyCancelled
              ? "已暫時取消自動送出"
              : resetTimeText
                ? `額度已耗盡 · 預計 ${resetTimeText} 重置`
                : "額度已耗盡"}
          </span>
          <button
            type="button"
            className="ar-btn ar-btn-primary"
            title={manuallyCancelled ? "恢復額度重置後自動送出" : "為本次訊息開啟重置後自動送出"}
            onClick={() => act.setAutoResumeOverride(resolvedScopeId, overrideKey, true)}
          >
            <span>{manuallyCancelled ? "恢復自動送出" : "開啟單次自動送出"}</span>
          </button>
        </div>
      </div>
    );
  }

  const envInstances = (resolvedEnvId ? instancesByEnv[resolvedEnvId] : undefined) ?? instances;
  const driver =
    thread?.providerDriver ??
    envInstances.find((p) => p.id === resolvedProviderId)?.driver ??
    "codex";

  const heading = ar && scheduleKind(ar) === "retry"
    ? "自動恢復失敗 · 已排程重試"
    : ar?.reason === "limit_reached"
      ? "已達額度上限 · 重置後自動繼續"
      : ar?.reason === "manual"
        ? "已排程 · 重置後自動送出"
        : "額度已耗盡 · 重置後自動送出";

  const detail = ar
    ? ar.detail
    : resetTimeText
      ? `預計 ${resetTimeText} 重置，送出將排程自動執行`
      : undefined;

  const target = ar?.resumeAt ?? standbyResetAt!;

  return (
    <div className="ar-card" role="region" aria-label="自動恢復排程">
      <div className="ar-head">
        {!paused && <span className="ar-pulse" aria-hidden="true" />}
        <DriverIcon driver={driver} size={15} />
        <div className="ar-title-wrap">
          <div className="ar-title">{paused ?? heading}</div>
          {detail && <div className="ar-detail truncate">{detail}</div>}
        </div>
        <div className="ar-timer">
          {!paused && <Clock3 size={12} />}
          {paused ? <span>已暫停</span> : <Countdown key={target} target={target} />}
        </div>
        <div className="ar-actions">
          {ar && thread ? (
            <>
              <button
                type="button"
                className="ar-btn ar-btn-primary"
                disabled={busy || ar.providerInstanceId !== thread.providerInstanceId}
                title={ar.providerInstanceId !== thread.providerInstanceId ? "請先切回原供應商" : "立即送出排隊中的訊息"}
                onClick={async () => {
                  setBusy(true);
                  await act.triggerAutoResumeNow(thread.id);
                  setBusy(false);
                }}
              >
                <Play size={11} fill="currentColor" />
                <span>立即送出</span>
              </button>
              <button
                type="button"
                className="ar-btn ar-btn-secondary"
                disabled={busy}
                title="取消自動恢復"
                onClick={() => void act.cancelAutoResume(thread.id)}
              >
                <X size={12} />
                <span>取消</span>
              </button>
            </>
          ) : (
            <button
              type="button"
              className="ar-btn ar-btn-secondary"
              title="暫時取消自動送出，改為立即送出"
              onClick={() => act.setAutoResumeOverride(resolvedScopeId, overrideKey, false)}
            >
              <X size={12} />
              <span>暫時取消</span>
            </button>
          )}
        </div>
      </div>

      {ar && thread && ar.items.length > 0 && (
        <div className="ar-queue">
          {ar.items.map((item, idx) => (
            <div key={item.id} className="ar-item">
              <span className="ar-item-idx">{idx + 1}</span>
              <span className="ar-item-text">
                {item.content || `（${item.attachments?.length ?? 0} 個附件）`}
                {item.content && item.attachments?.length ? (
                  <em className="ar-item-att">+{item.attachments.length} 附件</em>
                ) : null}
              </span>
              <div className="ar-item-actions">
                <button
                  type="button"
                  className="ar-item-edit"
                  title="撤回並編輯"
                  onClick={() => void act.editAutoResumeItem(thread.id, item)}
                >
                  <Pencil size={11.5} />
                </button>
                <button
                  type="button"
                  className="ar-item-del"
                  title="移除此則"
                  onClick={() => void act.removeAutoResumeItem(thread.id, item.id)}
                >
                  <X size={12} />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
