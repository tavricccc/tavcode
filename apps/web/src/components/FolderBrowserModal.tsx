import { ArrowUp, Check, ChevronRight, Folder, FolderOpen, Home, RefreshCw, X } from "lucide-react";
import React, { useEffect, useMemo, useState } from "react";
import { api, type BrowseDirResponse } from "../lib/api";
import { useIsMobile } from "../lib/useIsMobile";
import { usePresence } from "../lib/usePresence";
import { appActions, useAppStore } from "../store/useAppStore";
import { BottomSheet } from "./BottomSheet";
import { Md3eLoader } from "./Md3eLoader";

interface FolderBrowserModalProps {
  open?: boolean;
  initialDir: string;
  environmentId?: string;
  environmentName: string;
  onSelect: (dir: string) => void;
  onClose: () => void;
}

export const FolderBrowserModal: React.FC<FolderBrowserModalProps> = ({
  open = true,
  initialDir,
  environmentId,
  environmentName,
  onSelect,
  onClose,
}) => {
  const isMobile = useIsMobile();
  const desktopModal = usePresence(open && !isMobile, 220);
  const { projects, threads } = useAppStore();
  const baseUrl = appActions.getPeerBaseUrl(environmentId);

  const [data, setData] = useState<BrowseDirResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [manualPath, setManualPath] = useState(initialDir);

  const recentProjects = useMemo(() => {
    const map = new Map<string, { name: string; path: string }>();
    for (const p of projects) {
      if (environmentId && p.environmentId !== environmentId) continue;
      if (p.path) map.set(p.path.toLowerCase(), { name: p.name, path: p.path });
    }
    for (const t of threads) {
      if (environmentId && t.environmentId !== environmentId) continue;
      if (t.cwd && !map.has(t.cwd.toLowerCase())) {
        const name = t.projectName || t.cwd.split(/[\\/]/).filter(Boolean).pop() || t.cwd;
        map.set(t.cwd.toLowerCase(), { name, path: t.cwd });
      }
    }
    return Array.from(map.values()).slice(0, 12);
  }, [projects, threads, environmentId]);

  const browse = async (target?: string) => {
    setLoading(true);
    setError("");
    try {
      const res = await api.browseDirectories(target, baseUrl);
      setData(res);
      setManualPath(res.dir);
    } catch (err) {
      setError(err instanceof Error ? err.message : "無法讀取資料夾");
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (!open) return;
    void browse(initialDir || undefined);
  }, [open, environmentId]);

  useEffect(() => {
    if (!open || isMobile) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, isMobile, onClose]);

  const bodyContent = (
    <div className="folder-body">
      {recentProjects.length > 0 && (
        <div className="folder-projects">
          <div className="folder-section-label">專案清單</div>
          <div className="folder-project-chips">
            {recentProjects.map((p) => (
              <button
                key={p.path}
                type="button"
                className="folder-project-chip"
                title={p.path}
                onClick={() => {
                  onSelect(p.path);
                  onClose();
                }}
              >
                <Folder />
                <span className="truncate">{p.name}</span>
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="folder-nav">
        <button
          type="button"
          disabled={!data?.parent || loading}
          title="上一層資料夾"
          onClick={() => data?.parent && void browse(data.parent)}
        >
          <ArrowUp />
        </button>
        <form
          className="folder-path-form"
          onSubmit={(e) => {
            e.preventDefault();
            void browse(manualPath.trim() || undefined);
          }}
        >
          <input
            type="text"
            value={manualPath}
            onChange={(e) => setManualPath(e.target.value)}
            placeholder="輸入路徑後按 Enter 前往"
          />
        </form>
        {data?.roots && data.roots.length > 0 && (
          <div className="folder-roots">
            {data.roots.map((root, idx) => (
              <button
                key={root}
                type="button"
                aria-pressed={data.dir === root}
                title={root}
                onClick={() => void browse(root)}
              >
                {idx === 0 ? <Home /> : root.replace(/\\$/, "")}
              </button>
            ))}
          </div>
        )}
      </div>

      <div className="folder-list">
        {loading && !data ? (
          <div className="empty">
            <Md3eLoader size={20} contained label="讀取資料夾中…" />
          </div>
        ) : error ? (
          <p className="empty minus">{error}</p>
        ) : !data?.entries.length ? (
          <p className="empty">此目錄下沒有子資料夾</p>
        ) : (
          data.entries.map((entry) => (
            <button
              key={entry.path}
              type="button"
              className="folder-entry"
              onClick={() => void browse(entry.path)}
            >
              <Folder />
              <span className="truncate">{entry.name}</span>
              <ChevronRight className="ml-auto opacity-50" />
            </button>
          ))
        )}
      </div>
    </div>
  );

  const footerContent = (
    <div className="folder-footer">
      <span className="truncate text-[12px]" style={{ color: "var(--text-muted)" }}>
        {data?.dir || manualPath || "尚未選擇"}
      </span>
      {!isMobile && (
        <button type="button" className="folder-cancel" onClick={onClose}>
          取消
        </button>
      )}
      <button
        type="button"
        className="folder-confirm"
        disabled={!(data?.dir || manualPath.trim())}
        onClick={() => {
          const chosen = data?.dir || manualPath.trim();
          if (chosen) {
            onSelect(chosen);
            onClose();
          }
        }}
      >
        <Check />
        選擇此資料夾
      </button>
    </div>
  );

  if (isMobile) {
    return (
      <BottomSheet
        open={open}
        title="選擇工作目錄"
        subtitle={environmentName}
        tall
        zIndex={125}
        onClose={onClose}
        headerRight={
          <button
            type="button"
            className="bs-close"
            title="重新整理"
            onClick={() => void browse(data?.dir || manualPath || undefined)}
          >
            {loading ? <Md3eLoader size={15} /> : <RefreshCw />}
          </button>
        }
        footer={footerContent}
      >
        {bodyContent}
      </BottomSheet>
    );
  }

  if (!desktopModal.mounted) return null;
  const state = desktopModal.exiting ? "exiting" : "open";

  return (
    <div
      className="modal-backdrop veil"
      data-state={state}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-label="選擇工作目錄"
        data-slot="dialog-popup"
        data-state={state}
        className="dialog folder-dialog"
      >
        <header>
          <FolderOpen />
          <span>選擇工作目錄</span>
          <span className="folder-env-pill">{environmentName}</span>
          <button
            type="button"
            title="重新整理"
            onClick={() => void browse(data?.dir || manualPath || undefined)}
          >
            {loading ? <Md3eLoader size={14} /> : <RefreshCw />}
          </button>
          <button type="button" title="關閉" onClick={onClose}>
            <X />
          </button>
        </header>

        {bodyContent}
        {footerContent}
      </div>
    </div>
  );
};
