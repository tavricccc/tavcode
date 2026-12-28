import React from "react";
import ReactDOM from "react-dom/client";
import "./index.css";
import { App } from "./App";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);

if (import.meta.env.PROD && !window.tavcodeDesktop) {
  let pendingReload = false;
  let lastCheckAt = 0;

  const hasUnsavedInput = () => {
    if (document.querySelector("[data-defer-reload], [data-uploading], .lightbox, .file-preview, [role=dialog]")) return true;
    for (const el of document.querySelectorAll("textarea")) {
      if ((el as HTMLTextAreaElement).value.trim().length > 0) return true;
    }
    for (const el of document.querySelectorAll('[contenteditable="true"]')) {
      if ((el.textContent ?? "").trim().length > 0) return true;
    }
    const active = document.activeElement;
    if (active instanceof HTMLInputElement && active.value.trim().length > 0) return true;
    return false;
  };

  const applyUpdateIfSafe = () => {
    const lastReload = Number(sessionStorage.getItem("tavcode_last_reload") || "0");
    if (Date.now() - lastReload < 30_000) return;
    if (hasUnsavedInput()) {
      pendingReload = true;
      return;
    }
    pendingReload = false;
    sessionStorage.setItem("tavcode_last_reload", String(Date.now()));
    window.location.reload();
  };

  const currentBundleSrc = () => {
    const script = document.querySelector<HTMLScriptElement>('script[type="module"][src^="/assets/"]');
    return script?.getAttribute("src") ?? null;
  };

  const checkLiveHtmlVersion = async () => {
    const running = currentBundleSrc();
    if (!running) return;
    try {
      const res = await fetch("/", { cache: "no-store" });
      if (!res.ok) return;
      const html = await res.text();
      const match = html.match(/src="(\/assets\/[^"]+\.js)"/);
      if (match?.[1] && match[1] !== running) {
        applyUpdateIfSafe();
      }
    } catch {
      // offline
    }
  };

  let swReg: ServiceWorkerRegistration | null = null;
  const triggerUpdateCheck = (force = false) => {
    const now = Date.now();
    if (!force && now - lastCheckAt < 30_000) return;
    lastCheckAt = now;
    void swReg?.update().catch(() => {});
    if (swReg?.active) {
      swReg.active.postMessage({ type: "CHECK_UPDATE", running: currentBundleSrc() });
    } else {
      void checkLiveHtmlVersion();
    }
  };

  if ("serviceWorker" in navigator) {
    let hadController = Boolean(navigator.serviceWorker.controller);
    navigator.serviceWorker.addEventListener("controllerchange", () => {
      if (hadController) applyUpdateIfSafe();
      hadController = true;
    });
    navigator.serviceWorker.addEventListener("message", (event) => {
      if (event.data?.type === "TAVCODE_SHELL_UPDATED" && !event.data.assets?.includes(currentBundleSrc())) {
        applyUpdateIfSafe();
      }
    });
    void navigator.serviceWorker
      .register("/sw.js", { updateViaCache: "none" })
      .then((reg) => {
        swReg = reg;
        triggerUpdateCheck(true);
      })
      .catch((error) => console.error("無法安裝離線介面", error));
  }

  // iOS Standalone PWA resumes without triggering a full navigation; check on foreground/pageshow.
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      if (pendingReload) applyUpdateIfSafe();
      else triggerUpdateCheck();
    }
  });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) triggerUpdateCheck(true);
  });
  window.addEventListener("focus", () => {
    if (pendingReload) applyUpdateIfSafe();
    else triggerUpdateCheck(false);
  });
  window.addEventListener("tavcode:reconnected", () => {
    if (pendingReload) applyUpdateIfSafe();
    else triggerUpdateCheck(true);
  });
  window.setInterval(() => {
    if (document.visibilityState !== "visible") return;
    if (pendingReload) applyUpdateIfSafe();
    else triggerUpdateCheck(false);
  }, 5 * 60 * 1000);
}
