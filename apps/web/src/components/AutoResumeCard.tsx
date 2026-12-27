import type { Thread } from "@tavcode/shared";
import { Clock3, Pencil, Play, Trash2, X } from "lucide-react";
import React, { useEffect, useState } from "react";
import { appActions as act, autoResumeEnabled, useAppStore } from "../store/useAppStore";
import { DriverIcon } from "./ProviderIcons";

function formatCountdown(targetIso: string, nowMs: number): string {
  const diffSec = Math.max(0, Math.ceil((Date.parse(targetIso) - nowMs) / 1000));
  if (diffSec <= 0) return "即將送出";
  const totalMin = Math.floor(diffSec / 60);
  const s = diffSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(totalMin)}:${pad(s)}`;
}

export function pauseReason(thread: Thread) {
  if (!thread.autoResume) return;
  if (thread.autoResume.providerInstanceId !== thread.providerInstanceId) return "已切換供應商，排程暫停";
  if (!autoResumeEnabled(thread.environmentId)) return "已關閉自動恢復";
}

export function AutoResumeChip({ thread }: { thread: Thread }) {
  if (!thread.autoResume) return null;
  const paused = pauseReason(thread);
  return <span className="ar-list-chip" title={paused ?? "已排程重置後自動恢復"}>
    {paused ? "已暫停" : <><Clock3 size={12} /> {formatShortAutoResume(thread.autoResume.resumeAt, Date.now())}</>}
  </span>;
}

export function formatShortAutoResume(targetIso: string, nowMs: number): string {
  const diffSec = Math.max(0, Math.ceil((Date.parse(targetIso) - nowMs) / 1000));
  if (diffSec <= 60) return "即將恢復";
  const h = Math.floor(diffSec / 3600);
  const m = Math.floor((diffSec % 3600) / 60);
  if (h >= 24) return `${Math.floor(h / 24)}d ${h % 24}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}

export const AutoResumeCard: React.FC<{ thread: Thread }> = ({ thread }) => {
  useAppStore();
  const ar = thread.autoResume;
  const paused = pauseReason(thread);
  const [now, setNow] = useState(Date.now);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!ar || paused) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ar?.resumeAt, paused]);

  if (!ar) return null;

  const heading =
    ar.reason === "limit_reached"
      ? "已達額度上限 · 重置後自動繼續"
      : ar.reason === "quota_exhausted"
        ? "等待額度重置後送出"
        : "已排程 · 重置後自動送出";

  const countdown = formatCountdown(ar.resumeAt, now);

  return (
    <div className="ar-card" role="region" aria-label="自動恢復排程">
      <div className="ar-head">
        {!paused && <span className="ar-pulse" aria-hidden="true" />}
        <DriverIcon driver={thread.providerDriver} size={15} />
        <div className="ar-title-wrap">
          <div className="ar-title">{paused ?? heading}</div>
          {ar.detail && <div className="ar-detail truncate">{ar.detail}</div>}
        </div>
        <div className="ar-timer">
          {!paused && <Clock3 size={12} />}
          <span>{paused ? "已暫停" : countdown}</span>
        </div>
        <div className="ar-actions">
          <button
            type="button"
            className="ar-btn ar-btn-primary"
            disabled={busy}
            title="立即送出排隊中的訊息"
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
            className="ar-btn ar-btn-ghost"
            disabled={busy}
            title="取消自動恢復"
            onClick={() => void act.cancelAutoResume(thread.id)}
          >
            <Trash2 size={12} />
          </button>
        </div>
      </div>

      {ar.items.length > 0 && (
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
