import type { Thread } from "@tavcode/shared";
import { Bot, MessageSquareDashed, Server } from "lucide-react";
import React, { memo, useEffect, useState } from "react";
import { formatCompactCount, formatRelativeTime, monogramTone } from "../lib/format";
import { appActions } from "../store/useAppStore";
import { ProviderBadgeIcon } from "./ProviderIcons";
import { ThreadState } from "./ThreadState";

export function ProjectMark({ thread: t }: { thread: Thread }) {
  const mark = (t.projectMonogram || t.projectName?.slice(0, 2) || "").toUpperCase();
  const tone = monogramTone(mark);
  return mark ? (
    <b className="mono" style={{ background: tone.bg, "--tone": tone.fg } as React.CSSProperties}>
      {mark.slice(0, 2)}
    </b>
  ) : (
    <MessageSquareDashed />
  );
}

interface RowOptions {
  mobile?: boolean;
  showDevice: boolean;
  query: string;
  onSelect?: () => void;
  onMenu?: (menu: { x: number; y: number; thread: Thread }) => void;
}

interface ListProps extends RowOptions {
  threads: Thread[];
  activeId: string | null;
  matches: Record<string, { snippet: string }>;
}

// One clock for the list. Only rows with a changed label or thread need to render.
export const ThreadRows = memo(function ThreadRows({ threads, activeId, matches, ...options }: ListProps) {
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick(n => n + 1), 30_000);
    return () => clearInterval(timer);
  }, []);
  const now = Date.now();
  return threads.map(t => (
    <ThreadRow key={t.id} {...options} thread={t} active={t.id === activeId}
      snippet={options.query ? matches[t.id]?.snippet : undefined}
      time={t.autoResume ? <ThreadState thread={t} /> : formatRelativeTime(t.lastMessageAt, now)} />
  ));
});

interface RowProps extends RowOptions {
  thread: Thread;
  active: boolean;
  snippet?: string;
  time: React.ReactNode;
}

const ThreadRow = memo(function ThreadRow({
  thread: t, active, time, mobile, showDevice, snippet, query, onSelect, onMenu,
}: RowProps) {
  const select = () => {
    appActions.selectThread(t.id);
    if (query && snippet !== undefined) appActions.requestInThreadFind(t.id, query);
    onSelect?.();
  };
  const match = snippet && <div className="search-snippet truncate">{snippet}</div>;
  const stats = <>
    {!!t.totalSubagents && (mobile ? <span className="m-stat"><Bot />{t.totalSubagents}</span> : <><Bot />{t.totalSubagents}</>)}
    {!!t.diffAdded && <em className="plus">+{formatCompactCount(t.diffAdded)}</em>}
    {!!t.diffRemoved && <em className="minus">−{formatCompactCount(t.diffRemoved)}</em>}
    <ProviderBadgeIcon environmentId={t.environmentId} driver={t.providerDriver} badge={t.providerBadge} size={mobile ? 15 : 14} />
  </>;
  if (mobile) return (
    <button type="button" className="m-thread-row" data-active={active} onClick={select}>
      <div className="m-thread-top">
        <ProjectMark thread={t} />
        <strong className="truncate">{t.title}</strong>
        {t.autoResume ? time : <span className="m-thread-time">{time}</span>}
      </div>
      {match}
      <div className="m-thread-sub">
        <span className="truncate">{t.projectName || t.cwd.split(/[\\/]/).pop() || "無專案"}</span>
        {showDevice && <><Server /><span className="truncate">{t.environmentName}</span></>}
        {!t.autoResume && <ThreadState thread={t} />}
        <i className="grow" />
        {stats}
      </div>
    </button>
  );
  return (
    <button type="button" data-thread-item="" data-active={active} aria-current={active} onClick={select}
      onContextMenu={e => {
        e.preventDefault();
        onMenu?.({ x: Math.min(e.clientX, innerWidth - 180), y: Math.min(e.clientY, innerHeight - 134), thread: t });
      }}>
      <span>
        <ProjectMark thread={t} />
        <span className="truncate">{t.projectName || "無專案"}</span>
        <i className="grow" />
        {t.autoResume ? time : <><ThreadState thread={t} /><time className="thread-time">{time}</time></>}
      </span>
      <strong className="truncate" style={{ fontWeight: t.unread || active ? 550 : 400 }}>{t.title}</strong>
      {match}
      <span>
        {showDevice && <Server />}
        <span className="truncate">{showDevice ? t.environmentName : t.branch || t.providerInstanceName}</span>
        <i className="grow" />
        {stats}
      </span>
    </button>
  );
});
