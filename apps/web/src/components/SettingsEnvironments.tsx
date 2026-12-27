import { confirmAction } from "./confirmAction";
import type { PairingBundle } from "@tavcode/shared";
import { Copy, Globe, Server, Trash2 } from "lucide-react";
import React, { useEffect, useState } from "react";
import { api } from "../lib/api";
import { copyText } from "../lib/format";
import { appActions, useAppStore } from "../store/useAppStore";

import { QrCodeSvg } from "./SettingsControls";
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
    <div className="space-y-5">
      {/* Local machine */}
      <div
        className="space-y-1.5 rounded-2xl border p-4 text-[12.5px]"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 font-semibold">
            <Server className="h-4 w-4 opacity-70" />
            <span>{localEnvironment?.name || settings.environmentName}</span>
            <span
              className="rounded-full px-2 py-0.5 text-[10.5px]"
              style={{ background: "rgba(22, 163, 74, 0.14)", color: "var(--success)" }}
            >
              本機
            </span>
          </div>
          <span className="text-[11px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment?.version ? `v${localEnvironment.version}` : ""}
          </span>
        </div>
        {localEnvironment?.urls?.length ? (
          <div className="space-y-0.5 text-[11px]" style={{ color: "var(--text-muted)" }}>
            {localEnvironment.urls.map((u) => (
              <div key={u}>{u}</div>
            ))}
          </div>
        ) : null}
      </div>

      {/* Cloudflare Tunnel */}
      <div
        className="space-y-3 rounded-2xl border p-4 text-[12.5px]"
        style={{ background: "var(--surface)", borderColor: "var(--border)" }}
      >
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 font-semibold">
            <Globe className="h-4 w-4 opacity-70" />
            <span>Cloudflare Tunnel</span>
          </div>
          <span
            className="text-[11px]"
            style={{ color: localEnvironment?.tunnelRunning ? "var(--success)" : "var(--text-muted)" }}
          >
            {localEnvironment?.tunnelRunning ? "運行中" : "未啟動"}
          </span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <label className="space-y-1 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>
              Tunnel Token {settings.hasTunnelToken ? "(已設定，留空保留)" : ""}
            </span>
            <input
              type="password"
              value={tunnelToken}
              onChange={(e) => setTunnelToken(e.target.value)}
              placeholder="貼上 cloudflared token"
              className="h-8 w-full rounded-xl border px-3 text-[11.5px] outline-none"
              style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
            />
          </label>
          <label className="space-y-1 text-[12px]">
            <span style={{ color: "var(--text-muted)" }}>主機名稱</span>
            <input
              type="text"
              value={tunnelHostname}
              onChange={(e) => setTunnelHostname(e.target.value)}
              placeholder="tavcode.example.com"
              className="h-8 w-full rounded-xl border px-3 text-[11.5px] outline-none"
              style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
            />
          </label>
        </div>

        <div className="flex justify-end">
          <button
            type="button"
            data-slot="button"
            disabled={tunnelBusy}
            onClick={() => void handleRestartTunnel()}
            className="h-8 rounded-full px-4 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ background: "var(--accent)" }}
          >
            {tunnelBusy ? "啟動中…" : "啟動 / 重啟 Tunnel"}
          </button>
        </div>
      </div>

      <label className="block text-xs">
        獨立 PWA 網址（選填，僅限自己部署的 HTTPS 網站）
        <input type="url" className="mt-1 w-full rounded-xl border p-2" value={pwaOrigin}
          placeholder="https://app.example.com"
          onChange={(e) => {
            setPwaOrigin(e.target.value);
            localStorage.setItem("pwaOrigin", e.target.value);
          }} />
      </label>
      {/* Pairing & QR */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <div
          className="space-y-3 rounded-2xl border p-4 text-[12.5px]"
          style={{ background: "var(--surface)", borderColor: "var(--border)" }}
        >
          <div className="flex items-center justify-between">
            <span className="font-semibold">配對碼 / QR Code</span>
            <button
              type="button"
              data-slot="button"
              onClick={() => void handleGeneratePair()}
              className="h-7 rounded-full border px-3 text-[11.5px] font-medium hover:bg-black/5 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
            >
              產生配對碼
            </button>
          </div>

          {pairing ? (
            <div className="flex flex-col items-center gap-2.5 pt-1">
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
                className="inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[13px] font-semibold"
                style={{ borderColor: "var(--border)" }}
              >
                {pairing.pairingCode}
                <Copy className="h-3.5 w-3.5 opacity-60" />
              </button>
              <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                有效期限：{new Date(pairing.expiresAt).toLocaleTimeString("zh-TW")}
              </div>
            </div>
          ) : (
            <div className="py-6 text-center text-[12px]" style={{ color: "var(--text-muted)" }}>
              產生一次性配對碼以連結筆電或手機 PWA
            </div>
          )}
        </div>

        <div
          className="space-y-2.5 rounded-2xl border p-4 text-[12.5px]"
          style={{ background: "var(--surface)", borderColor: "var(--border)" }}
        >
          <div className="font-semibold">連結遠端機器</div>
          <input
            type="text"
            value={pairUrl}
            onChange={(e) => setPairUrl(e.target.value)}
            placeholder="網址（例如 https://pc.example.com 或 http://192.168.1.10:4380）"
            className="h-8 w-full rounded-xl border px-3 text-[11.5px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <input
            type="text"
            value={pairCode}
            onChange={(e) => setPairCode(e.target.value)}
            placeholder="配對碼"
            className="h-8 w-full rounded-xl border px-3 text-[12px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <input
            type="text"
            value={pairName}
            onChange={(e) => setPairName(e.target.value)}
            placeholder="顯示名稱（選填）"
            className="h-8 w-full rounded-xl border px-3 text-[12px] outline-none"
            style={{ background: "var(--surface-raised)", borderColor: "var(--border)" }}
          />
          <div className="flex justify-end pt-1">
            <button
              type="button"
              data-slot="button"
              disabled={linkBusy}
              onClick={() => void handleLinkPeer()}
              className="h-8 rounded-full border px-4 text-[12px] font-medium hover:bg-black/5 disabled:opacity-50 dark:hover:bg-white/5"
              style={{ borderColor: "var(--border)" }}
            >
              {linkBusy ? "連結中…" : "連結"}
            </button>
          </div>
        </div>
      </div>

      {/* Peer list */}
      <div className="space-y-2">
        <div className="text-[13px] font-semibold">已配對裝置</div>
        {peers.filter((p) => !p.isLocal).length === 0 ? (
          <div
            className="rounded-2xl border px-4 py-6 text-center text-[12px]"
            style={{ borderColor: "var(--border)", color: "var(--text-muted)" }}
          >
            尚未配對其他裝置
          </div>
        ) : (
          peers
            .filter((p) => !p.isLocal)
            .map((peer) => (
              <div
                key={peer.id}
                className="flex items-center justify-between gap-3 rounded-2xl border px-4 py-3 text-[12.5px]"
                style={{ background: "var(--surface)", borderColor: "var(--border)" }}
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2 font-medium">
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{
                        background:
                          peer.status === "online"
                            ? "var(--success)"
                            : peer.status === "connecting"
                              ? "var(--warning)"
                              : "var(--text-muted)",
                      }}
                    />
                    <span className="truncate">{peer.name}</span>
                  </div>
                  <div className="truncate text-[11px]" style={{ color: "var(--text-muted)" }}>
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
                  className="rounded-full p-1.5 hover:bg-black/5 dark:hover:bg-white/10"
                  style={{ color: "var(--error)" }}
                  title="移除裝置"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            ))
        )}
      </div>
    </div>
  );
};
