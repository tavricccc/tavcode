import { confirmAction } from "./confirmAction";
import type { PairingBundle } from "@tavcode/shared";
import { CircleCheck, CircleDashed, Copy, Globe, Server, Trash2 } from "lucide-react";
import React, { useEffect, useState } from "react";
import { api } from "../lib/api";
import { copyText } from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";

import { QrCodeSvg } from "./SettingsControls";
import { Md3eLoader } from "./Md3eLoader";
export const EnvironmentsSection: React.FC = () => {
  const { localEnvironment, peers, settings } = useAppStore();
  const [tunnelToken, setTunnelToken] = useState("");
  const [tunnelHostname, setTunnelHostname] = useState(settings.tunnelHostname);
  const [tunnelBusy, setTunnelBusy] = useState(false);

  const [pairing, setPairing] = useState<PairingBundle | null>(null);
  const [pairUrl, setPairUrl] = useState("");
  const [pairCode, setPairCode] = useState("");
  const [pairName, setPairName] = useState("");
  const [linkBusy, setLinkBusy] = useState(false);

  useEffect(() => {
    setTunnelHostname(settings.tunnelHostname);
  }, [settings.tunnelHostname]);

  const handleRestartTunnel = async () => {
    setTunnelBusy(true);
    try {
      await api.patchSettings({
        tunnelEnabled: true,
        tunnelHostname: tunnelHostname.trim(),
        ...(tunnelToken.trim() ? { tunnelToken: tunnelToken.trim() } : {}),
      });
      await api.restartTunnel();
      setTunnelToken("");
      await appActions.refreshPeers();
      appActions.toast("已重啟 Cloudflare Tunnel", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "啟動 Tunnel 失敗", "error");
    } finally {
      setTunnelBusy(false);
    }
  };

  const handleGeneratePair = async () => {
    try {
      const bundle = await api.generatePairCode();
      setPairing(bundle);
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "產生配對碼失敗", "error");
    }
  };

  const handleLinkPeer = async () => {
    if (!pairCode.trim()) {
      appActions.toast("請輸入配對碼", "error");
      return;
    }
    setLinkBusy(true);
    try {
      await api.linkPeer({
        url: pairUrl.trim() || undefined,
        pairingCode: pairCode.trim(),
        name: pairName.trim() || undefined,
      });
      setPairUrl("");
      setPairCode("");
      setPairName("");
      await appActions.refreshPeers();
      appActions.toast("已連結遠端機器", "success");
    } catch (err) {
      appActions.toast(err instanceof Error ? err.message : "連結失敗", "error");
    } finally {
      setLinkBusy(false);
    }
  };

  const [pwaOrigin, setPwaOrigin] = useState(() => localStorage.getItem("pwaOrigin") || "");
  const host = pairing?.urls.find((url) => url.startsWith("https://")) ||
    pairing?.urls.find((url) => !url.includes("127.0.0.1"));
  const appOrigin = pwaOrigin.trim().replace(/\/+$/, "") || host;
  const qrPayload = host && pairing && appOrigin
    ? appOrigin + "/#" + new URLSearchParams({ host, pair: pairing.pairingCode })
    : "";

  return (
    <div className="space-y-6">
      {/* Local machine */}
      <div className="md-card space-y-2 text-[13px]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2.5 font-semibold">
            <Server className="h-4 w-4 opacity-70" />
            <span>{localEnvironment?.name || settings.environmentName}</span>
            <span className="md-status" data-tone="success">
              <CircleCheck size={12} />
              本機
            </span>
          </div>
          <span className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment?.version ? `v${localEnvironment.version}` : ""}
          </span>
        </div>
        {localEnvironment?.urls?.length ? (
          <div className="space-y-0.5 text-[12px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment.urls.map((u) => (
              <div key={u}>{u}</div>
            ))}
          </div>
        ) : null}
      </div>

      {/* Cloudflare Tunnel */}
      <div className="md-card space-y-3.5 text-[13px]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2.5 font-semibold">
            <Globe className="h-4 w-4 opacity-70" />
            <span>Cloudflare Tunnel</span>
          </div>
          <span
            className="md-status"
            data-tone={localEnvironment?.tunnelRunning ? "success" : "muted"}
          >
            {localEnvironment?.tunnelRunning ? <CircleCheck size={12} /> : <CircleDashed size={12} />}
            {localEnvironment?.tunnelRunning ? "運行中" : "未啟動"}
          </span>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <label className="space-y-1.5 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>
              Tunnel Token {settings.hasTunnelToken ? "(已設定，留空保留)" : ""}
            </span>
            <input
              type="password"
              value={tunnelToken}
              onChange={(e) => setTunnelToken(e.target.value)}
              placeholder="貼上 cloudflared token"
              className="md-input"
            />
          </label>
          <label className="space-y-1.5 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>主機名稱</span>
            <input
              type="text"
              value={tunnelHostname}
              onChange={(e) => setTunnelHostname(e.target.value)}
              placeholder="tavcode.example.com"
              className="md-input"
            />
          </label>
        </div>

        <div className="flex justify-end">
          <button
            type="button"
            data-slot="button"
            disabled={tunnelBusy}
            onClick={() => void handleRestartTunnel()}
            className="md-btn md-btn-filled"
          >
            {tunnelBusy && <Md3eLoader size={13} />}
            {tunnelBusy ? "啟動中…" : "啟動 / 重啟 Tunnel"}
          </button>
        </div>
      </div>

      <div className="md-card">
        <label className="block space-y-1.5 text-[12.5px]">
          <span className="font-medium">獨立 PWA 網址（選填，僅限自己部署的 HTTPS 網站）</span>
          <input
            type="url"
            className="md-input"
            value={pwaOrigin}
            placeholder="https://app.example.com"
            onChange={(e) => {
              setPwaOrigin(e.target.value);
              localStorage.setItem("pwaOrigin", e.target.value);
            }}
          />
        </label>
      </div>

      {/* Pairing & QR */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <div className="md-card space-y-3 text-[13px]">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold">配對碼 / QR Code</span>
            <button
              type="button"
              data-slot="button"
              onClick={() => void handleGeneratePair()}
              className="md-btn md-btn-sm md-btn-tonal"
            >
              產生配對碼
            </button>
          </div>

          {pairing ? (
            <div className="flex flex-col items-center gap-3 pt-1">
              {qrPayload && (!pwaOrigin || /^https:\/\/[\w.-]+(:\d+)?\/?$/.test(pwaOrigin))
                ? <QrCodeSvg value={qrPayload} size={148} />
                : <span>請確認連線網址</span>}
              <button
                type="button"
                onClick={() => {
                  void copyText(pairing.pairingCode).then((ok) => {
                    if (ok) appActions.toast("已複製配對碼", "success");
                  });
                }}
                className="md-btn md-btn-tonal tabular-nums font-semibold tracking-wider"
              >
                {pairing.pairingCode}
                <Copy className="h-3.5 w-3.5 opacity-70" />
              </button>
              <div className="text-[11.5px]" style={{ color: "var(--text-muted)" }}>
                有效期限：{new Date(pairing.expiresAt).toLocaleTimeString("zh-TW")}
              </div>
            </div>
          ) : (
            <div className="py-6 text-center text-[12.5px]" style={{ color: "var(--text-muted)" }}>
              產生一次性配對碼以連結筆電或手機 PWA
            </div>
          )}
        </div>

        <div className="md-card space-y-3 text-[13px]">
          <div className="font-semibold">連結遠端機器</div>
          <input
            type="text"
            value={pairUrl}
            onChange={(e) => setPairUrl(e.target.value)}
            placeholder="網址（例如 https://pc.example.com 或 http://192.168.1.10:4380）"
            className="md-input"
          />
          <input
            type="text"
            value={pairCode}
            onChange={(e) => setPairCode(e.target.value)}
            placeholder="配對碼"
            className="md-input"
          />
          <input
            type="text"
            value={pairName}
            onChange={(e) => setPairName(e.target.value)}
            placeholder="顯示名稱（選填）"
            className="md-input"
          />
          <div className="flex justify-end pt-1">
            <button
              type="button"
              data-slot="button"
              disabled={linkBusy}
              onClick={() => void handleLinkPeer()}
              className="md-btn md-btn-filled"
            >
              {linkBusy && <Md3eLoader size={13} />}
              {linkBusy ? "連結中…" : "連結"}
            </button>
          </div>
        </div>
      </div>

      {/* Peer list */}
      <div className="space-y-3">
        <h3 className="!m-0 text-[15px] font-semibold">已配對裝置</h3>
        {peers.filter((p) => !p.isLocal).length === 0 ? (
          <div className="md-empty">尚未配對其他裝置</div>
        ) : (
          <div className="md-group">
            {peers
              .filter((p) => !p.isLocal)
              .map((peer) => (
                <div
                  key={peer.id}
                  className="flex items-center justify-between gap-3 px-4 py-3.5 text-[13px]"
                >
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex items-center gap-2 font-medium">
                      <span className="truncate">{peer.name}</span>
                      <span
                        className="md-status"
                        data-tone={
                          peer.status === "online"
                            ? "success"
                            : peer.status === "connecting"
                              ? "accent"
                              : "muted"
                        }
                      >
                        {peer.status === "connecting" ? (
                          <Md3eLoader size={11} />
                        ) : peer.status === "online" ? (
                          <CircleCheck size={12} />
                        ) : (
                          <CircleDashed size={12} />
                        )}
                        {peer.status === "online"
                          ? "線上"
                          : peer.status === "connecting"
                            ? "連線中"
                            : "離線"}
                      </span>
                    </div>
                    <div className="truncate text-[12px]" style={{ color: "var(--text-muted)" }}>
                      {peer.activeUrl || peer.urls[0] || "離線"}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={async () => {
                      if ((await confirmAction("移除「" + peer.name + "」？", "移除")))
                        void api
                          .deletePeer(peer.id)
                          .then(() => appActions.refreshPeers())
                          .catch((e) => appActions.toast(String(e), "error"));
                    }}
                    className="md-btn md-btn-sm md-btn-icon md-btn-danger"
                    title="移除裝置"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
          </div>
        )}
      </div>
    </div>
  );
};
