import { Copy, Download, RefreshCw, Terminal } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { ProviderInstance, StorageLocation, ToolInfo } from "@tavcode/shared";
import { api } from "../lib/api";
import { copyText } from "../lib/format";
import { appActions } from "../store/useAppStore";
import { Md3eLoader } from "./Md3eLoader";

/** Tools of one device, followed while one installs. Older devices do not know them and list none. */
export function useRuntimeTools(baseUrl?: string) {
  const [tools, setTools] = useState<ToolInfo[]>([]);
  const offline = baseUrl === "offline://device";
  const refresh = useCallback(async () => {
    if (offline) return;
    setTools(await api.listTools(baseUrl).catch(() => []));
  }, [baseUrl, offline]);
  useEffect(() => { void refresh(); }, [refresh]);

  const installing = tools.some((tool) => tool.status === "installing");
  useEffect(() => {
    if (!installing) return;
    const timer = window.setInterval(() => {
      // A missed answer keeps the last progress on screen.
      void api.listTools(baseUrl).then(setTools).catch(() => {});
    }, 800);
    return () => window.clearInterval(timer);
  }, [installing, baseUrl]);

  const install = async (id: string) => {
    try {
      setTools(await api.installTool(id, baseUrl));
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "無法開始安裝", "error");
    }
  };
  return { tools, install, refresh };
}

const PURPOSE: Record<string, string> = {
  node: "安裝與執行 Claude / Codex ACP 需要 Node.js 22 以上版本",
  pwsh: "選用，讓代理在新工作階段中使用 PowerShell 7（pwsh）",
};

function detail(tool: ToolInfo) {
  if (tool.status === "installed") return `v${tool.version ?? ""} · ${tool.managed ? "tavcode 託管" : "系統環境"}`;
  if (tool.status === "installing") {
    return tool.percent != null ? `正在下載官方免安裝版… ${tool.percent}%` : "正在驗證並解壓縮…";
  }
  if (tool.status === "error") return tool.error || "安裝失敗，請重試";
  return PURPOSE[tool.id] ?? "尚未安裝";
}

export function RuntimeTools({ tools, onInstall }: { tools: ToolInfo[]; onInstall: (id: string) => void }) {
  if (!tools.length) return null;
  return (
    <>
      <h3>執行環境工具</h3>
      <div className="provider-list">
        {tools.map((tool) => (
          <div key={tool.id} className="provider-tool">
            <Terminal data-ok={tool.status === "installed"} />
            <div className="min-w-0 flex-1">
              {tool.label}
              <small>{detail(tool)}</small>
            </div>
            {tool.status === "installing" && <Md3eLoader size={16} />}
            {(tool.status === "missing" || tool.status === "error") && (
              <button type="button" className="md-btn md-btn-tonal" onClick={() => onInstall(tool.id)}>
                {tool.status === "error" ? <><RefreshCw /> 重試</> : <><Download /> 安裝</>}
              </button>
            )}
          </div>
        ))}
      </div>
    </>
  );
}

const FOLDER: Record<StorageLocation["kind"], string> = {
  all: "儲存位置",
  config: "設定資料夾",
  account: "帳號資料夾",
};

/** Where the account really keeps its files, as the device works it out. */
export function AccountStorage({ instance, baseUrl }: { instance: ProviderInstance; baseUrl?: string }) {
  const [locations, setLocations] = useState<StorageLocation[]>([]);
  useEffect(() => {
    let current = true;
    api.instanceStorage(instance.id, baseUrl)
      .then((found) => { if (current) setLocations(found); })
      .catch(() => { if (current) setLocations([]); });
    return () => { current = false; };
  }, [instance, baseUrl]);
  // Devices that cannot tell still know the folders set by hand.
  const shown = locations.length ? locations : [
    ...(instance.configDir ? [{ kind: "config" as const, path: instance.configDir, exists: true }] : []),
    ...(instance.accountDir ? [{ kind: "account" as const, path: instance.accountDir, exists: true }] : []),
  ];
  return shown.map((location) => (
    <div key={location.kind} className="flex items-center gap-2" style={{ color: "var(--text-muted)" }}>
      <div className="min-w-0 flex-1 break-all">
        {FOLDER[location.kind]}{!location.exists && "（尚未建立）"}：{location.path}
      </div>
      <button type="button" className="md-btn md-btn-sm md-btn-icon" title="複製路徑" aria-label="複製路徑"
        onClick={() => void copyText(location.path).then((ok) =>
          appActions.toast(ok ? "已複製路徑" : "複製失敗", ok ? "info" : "error"))}>
        <Copy className="h-3.5 w-3.5" />
      </button>
    </div>
  ));
}
