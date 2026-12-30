import { ArrowUp, Check, ChevronRight, Folder, FolderOpen, Home, RefreshCw, Server, X } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";
import { api, type BrowseDirResponse } from "../lib/api";
import { useIsMobile } from "../lib/useIsMobile";
import { usePresence } from "../lib/usePresence";
import { appActions, useAppStore } from "../store/useAppStore";
import { BottomSheet } from "./BottomSheet";
import { Md3eLoader } from "./Md3eLoader";
import { MdSelect } from "./MdSelect";

interface FolderBrowserModalProps {
  open?: boolean;
  initialDir: string;
  environmentId?: string;
  environmentName: string;
  onSelect: (dir: string, environmentId?: string) => void;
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
  const { localEnvironment, peers } = useAppStore();

  const devices = [...(localEnvironment ? [localEnvironment] : []), ...peers.filter((p) => !p.isLocal)];
  const deviceLabel = (d: (typeof devices)[number]) =>
    d.name + (d.status !== "online" ? "（離線）" : d.isLocal && window.tavcodeDesktop ? "（本機）" : "");

  const [selectedEnvId, setSelectedEnvId] = useState(environmentId || localEnvironment?.id || "");
  const [data, setData] = useState<BrowseDirResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [manualPath, setManualPath] = useState(initialDir);

  const activeDevice = devices.find((d) => d.id === selectedEnvId);
  const activeEnvName = activeDevice ? deviceLabel(activeDevice) : environmentName;

  const request = useRef(0);
  const browse = async (target?: string, envId = selectedEnvId, typed = false) => {
    const current = ++request.current;
    setLoading(true);
    setError("");
    try {
      const baseUrl = appActions.getPeerBaseUrl(envId || undefined);
      const res = await api.browseDirectories(target, baseUrl, typed);
      if (current !== request.current) return;
      setData(res);
      setManualPath(res.dir);
    } catch (err) {
      if (current !== request.current) return;
      setError(err instanceof Error ? err.message : "無法讀取資料夾");
    } finally {
      if (current === request.current) setLoading(false);
    }
  };

  useEffect(() => {
    if (!open) return;
    const nextEnv = environmentId || localEnvironment?.id || "";
    setSelectedEnvId(nextEnv);
    setData(null);
    setManualPath(initialDir);
    void browse(initialDir || undefined, nextEnv);
    return () => { request.current++; };
  }, [open, environmentId]);

  useEffect(() => {
    if (!open || isMobile) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, isMobile, onClose]);

  const handleSwitchEnv = (nextEnvId: string) => {
    if (nextEnvId === selectedEnvId) return;
    setSelectedEnvId(nextEnvId);
    setData(null);
    setManualPath("");
    void browse(undefined, nextEnvId);
  };

  const homeRoot = data?.roots?.[0];
  const driveRoots = (data?.roots ?? []).slice(1);
  const activeDrive =
    driveRoots.find((r) => (data?.dir || "").toLowerCase().startsWith(r.toLowerCase())) ?? driveRoots[0] ?? "";

  const envOptions = devices.map((d) => ({
    value: d.id,
    label: deviceLabel(d),
    disabled: d.status !== "online",
  }));

  const bodyContent = (
    <div className="folder-body">
      {isMobile && devices.length > 1 && (
        <div className="folder-mobile-env">
          <Server />
          <MdSelect
            ariaLabel="選擇電腦"
            placement="bottom"
            align="left"
            className="folder-env-select"
            value={selectedEnvId}
            options={envOptions}
            onChange={handleSwitchEnv}
          />
        </div>
      )}

      <div className="folder-nav">
        <button
          type="button"
          disabled={!data?.parent || loading}
          aria-label="上一層資料夾"
          title="上一層資料夾"
          onClick={() => data?.parent && void browse(data.parent)}
        >
          <ArrowUp />
        </button>
        {homeRoot && (
          <button
            type="button"
            aria-pressed={data?.dir === homeRoot}
            aria-label="家目錄"
            title={homeRoot}
            onClick={() => void browse(homeRoot)}
          >
            <Home />
          </button>
        )}
        {driveRoots.length > 1 ? (
          <MdSelect
            ariaLabel="切換磁碟"
            placement="bottom"
            align="left"
            className="folder-drive-select"
            value={activeDrive}
            options={driveRoots.map((root) => ({
              value: root,
              label: root.replace(/\\$/, ""),
            }))}
            onChange={(root) => void browse(root)}
          />
        ) : driveRoots.length === 1 ? (
          <button
            type="button"
            aria-pressed={data?.dir === driveRoots[0]}
            title={driveRoots[0]}
            onClick={() => void browse(driveRoots[0])}
          >
            {driveRoots[0].replace(/\\$/, "")}
          </button>
        ) : null}
        <form
          className="folder-path-form"
          onSubmit={(e) => {
            e.preventDefault();
            void browse(manualPath.trim() || undefined, selectedEnvId, true);
          }}
        >
          <input
            type="text"
            aria-label="工作目錄路徑"
            enterKeyHint="go"
            readOnly={loading}
            value={manualPath}
            onChange={(e) => setManualPath(e.target.value)}
            placeholder="輸入路徑後按 Enter 前往"
          />
        </form>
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

  const pendingPath = manualPath.trim() !== data?.dir || Boolean(error);
  const footerContent = (
    <div className="folder-footer">
      <span className="truncate text-[12px]" style={{ color: "var(--text-muted)" }}>
        {manualPath.trim() || "尚未選擇"}
      </span>
      {!isMobile && (
        <button type="button" className="folder-cancel" onClick={onClose}>
          取消
        </button>
      )}
      <button
        type="button"
        className="folder-confirm"
        disabled={loading || !manualPath.trim()}
        onClick={() => {
          if (pendingPath || !data) return void browse(manualPath.trim(), selectedEnvId, true);
          onSelect(data.dir, selectedEnvId || undefined);
          onClose();
        }}
      >
        {loading ? <Md3eLoader size={15} /> : pendingPath ? <ChevronRight /> : <Check />}
        {pendingPath ? "前往" : "選擇此資料夾"}
      </button>
    </div>
  );

  if (isMobile) {
    return (
      <BottomSheet
        open={open}
        title="選擇工作目錄"
        subtitle={devices.length <= 1 ? activeEnvName : undefined}
        tall
        zIndex={125}
        onClose={onClose}
        headerRight={
          <button
            type="button"
            className="bs-close"
            title="重新整理"
            onClick={() => void browse(manualPath.trim() || data?.dir || undefined)}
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
          {devices.length > 1 ? (
            <MdSelect
              ariaLabel="選擇電腦"
              placement="bottom"
              align="left"
              className="folder-env-select"
              value={selectedEnvId}
              options={envOptions}
              onChange={handleSwitchEnv}
            />
          ) : (
            <span className="folder-env-pill">{activeEnvName}</span>
          )}
          <button
            type="button"
            title="重新整理"
            onClick={() => void browse(manualPath.trim() || data?.dir || undefined)}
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
