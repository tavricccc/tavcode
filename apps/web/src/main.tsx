import React from "react";
import ReactDOM from "react-dom/client";
import "./index.css";
import { App } from "./App";


ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);

if (import.meta.env.PROD && !window.tavcodeDesktop && "serviceWorker" in navigator) {
  void navigator.serviceWorker.register("/sw.js").catch((error) => console.error("無法安裝離線介面", error));
}
