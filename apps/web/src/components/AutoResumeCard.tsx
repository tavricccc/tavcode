import type { Thread } from "@tavcode/shared";
import { Clock3, Play, Trash2, X } from "lucide-react";
import React, { useEffect, useState } from "react";
import { appActions as act } from "../store/useAppStore";
import { DriverIcon } from "./ProviderIcons";

function formatCountdown(targetIso: string, nowMs: number): string {
  const diffSec = Math.max(0, Math.ceil((Date.parse(targetIso) - nowMs) / 1000));
  if (diffSec <= 0) return "即將送出";
  const d = Math.floor(diffSec / 86400);
  const h = Math.floor((diffSec % 86400) / 3600);
  const m = Math.floor((diffSec % 3600) / 60);
  const s = diffSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  if (d > 0) return `${d}d ${h}h ${pad(m)}m`;
  if (h > 0) return `${h}:${pad(m)}:${pad(s)}`;
  return `${pad(m)}:${pad(s)}`;
}

function formatClockTarget(targetIso: string): string {
  const dt = new Date(targetIso);
  if (Number.isNaN(dt.getTime())) return "";
  const now = new Date();
  const sameDay =
    dt.getFullYear() === now.getFullYear() &&
    dt.getMonth() === now.getMonth() &&
    dt.getDate() === now.getDate();
  const hhmm = dt.toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit", hour12: false });
  if (sameDay) return hhmm;
  return `${dt.getMonth() + 1}/${dt.getDate()} ${hhmm}`;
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
  const ar = thread.autoResume;
  const [now, setNow] = useState(Date.now);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!ar) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ar]);

  if (!ar) return null;

  const heading =
    ar.reason === "limit_reached"
      ? "已達額度上限 · 重置後自動繼續"
      : ar.reason === "quota_exhausted"
        ? "等待額度重置後送出"
        : "已排程 · 重置後自動送出";

  const clockTarget = formatClockTarget(ar.resumeAt);
  const countdown = formatCountdown(ar.resumeAt, now);

  return (
    <div className="ar-card" role="region" aria-label="自動恢復排程">
      <div className="ar-head">
        <span className="ar-pulse" aria-hidden="true" />
        <DriverIcon driver={thread.providerDriver} size={15} />
        <div className="ar-title-wrap">
          <div className="ar-title">{heading}</div>
          {ar.detail && <div className="ar-detail truncate">{ar.detail}</div>}
        </div>
        <div className="ar-timer" title={clockTarget ? `預計 ${clockTarget} 自動送出` : undefined}>
          <Clock3 size={12} />
          <span>{countdown}</span>
          {clockTarget && <small>{clockTarget}</small>}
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
              <button
                type="button"
                className="ar-item-del"
                title="移除此則"
                onClick={() => void act.removeAutoResumeItem(thread.id, item.id)}
              >
                <X size={12} />
              </button>
            </div>
          ))}
        </div>
      )}

      <div className="ar-foot">可在下方繼續輸入並送出，訊息會持續追加至此佇列</div>
    </div>
  );
};
