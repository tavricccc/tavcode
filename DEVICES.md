# 兩台電腦與手機聯機與部署指南

建議兩台電腦各自提供 HTTPS 網址（透過 Cloudflare Tunnel），手機使用一個獨立的 HTTPS 靜態入口（推薦部署在 Cloudflare Workers Static Assets）。兩台電腦不必同時開機才能使用各自的專案，第一次雙向配對時則需要兩台都在線。

> 最快的做法：在「設定 → 裝置與連線 → Cloudflare Tunnel」按「請 AI 設定」，AI 會完成 Tunnel 設定，只有註冊和登入要自己做。沒有網域也可以，會改用免費的 `workers.dev` 網址。

## 部署電腦端（Windows 桌面版 + Cloudflare Tunnel）

1. 兩台都使用含雙向配對功能的同版 tavcode。從原始碼建置 Windows 安裝程式時，在專案根目錄用 Node.js 22.13 以上及 npm 執行（**不要**設定 `VITE_TAVCODE_ENTRY`）：
   ```bash
   npm ci
   npm run package:win
   ```
   完成後會產生 `release/tavcode Setup <version>.exe`，安裝到各台電腦並各自登入要用的 agent、準備專案目錄和 Git 權限。
2. 每台都要讓 tavcode 找得到 `cloudflared`。在 Cloudflare 建立各自獨立的 Tunnel，各設一個公開主機名稱（例如 `pc.example.com` 和 `laptop.example.com`），都指向各自電腦的 `http://127.0.0.1:4380`（如有改埠請改用實際值）。桌面版預設只監聽本機，不要直接填區網 IP 或對外開放 4380。
3. 在各自的「設定 → 裝置與連線」填入該機的 Tunnel Token 與主機名稱，按「啟動 / 重啟 Tunnel」。確認兩個 HTTPS 網址的 `/api/health` 都能回傳資料，且 `environmentId` 不同。請勿分享 Token、配對碼或 QR Code。
4. 在主機按「產生配對碼」，到另一台電腦的「連結遠端機器」輸入主機網址 `https://pc.example.com` 和配對碼。連結一次即可，兩邊的「已配對裝置」都應看到對方。變更公開網址後應重新配對。

## 部署手機獨立 PWA 入口（推薦：Cloudflare Workers Static Assets）

將前端靜態檔部署到獨立的 HTTPS 網域後，即使其中一台電腦關機，手機仍能隨時開啟 PWA 並自動連到另一台在線電腦。這個站台只提供前端介面，執行工作仍需要至少一台電腦在線；站台可存取裝置授權，請只使用自己控制的部署。

### 使用 Cloudflare CLI（`cf`）部署

1. 以主機的 Tunnel 網址作為預設入口建置前端（將範例網址換成你的主機網址）：
   ```bash
   # Bash
   VITE_TAVCODE_ENTRY=https://pc.example.com npm --workspace=@tavcode/web run build
   ```
   ```powershell
   # PowerShell
   $env:VITE_TAVCODE_ENTRY = "https://pc.example.com"
   npm --workspace=@tavcode/web run build
   Remove-Item Env:VITE_TAVCODE_ENTRY
   ```
2. 在專案根目錄建立 `.cloudflare/output/v1/`（已被 `.gitignore` 忽略，不會進版控）：
   - `.cloudflare/output/v1/config.json`：
     ```json
     {"producer":{"name":"cf","version":"1.1.0"},"buildContext":{"isPreview":false}}
     ```
   - `.cloudflare/output/v1/workers/default/worker.config.json`：
     ```json
     {
       "workersDev": false,
       "compatibilityDate": "2026-12-08",
       "triggers": [
         {
           "pattern": "app.example.com/*",
           "zone": "<你的 Cloudflare Zone ID>",
           "type": "fetch"
         }
       ],
       "name": "tavcode"
     }
     ```
   - 將 `apps/web/dist/` 完整複製到 `.cloudflare/output/v1/workers/default/assets/`（保留 `assets/`、`fonts/`、`manifest.json`、`sw.js` 等全部檔案）。
3. 執行部署：
   ```bash
   cf deploy --prebuilt
   ```
4. 在電腦端「設定 → 裝置與連線」將「獨立 PWA 網址」填入 `https://app.example.com`（若不想額外部署靜態站台，也可留空直接由電腦提供網頁）。

### 手機配對與驗收

- 只要兩台電腦已完成雙向配對，手機配對時只需其中一台在線即可：產生一次性配對碼並用手機掃 QR Code（或在獨立 PWA 頁面輸入該台主機網址與配對碼），手機會自動同步另一台電腦的連線與授權。確認能看到兩台裝置後即可加入主畫面。
- 驗收時先在新對話切換執行裝置，再關閉主機，確認手機仍可在另一台開新對話。切換的是連線入口，原對話、未提交檔案和執行中作業都留在原機。兩台若使用相同 Git `origin` remote，可在同一專案下切換裝置。

## 給 AI Agent 的部署與更新指引

當使用者要求「打包安裝程式」或「更新部署」時，請依下列步驟執行：

1. **優先讀取本機部署設定**：先檢查根目錄是否有被 `.gitignore` 忽略的 `DEPLOY.local.txt`。若有，直接依照裡面的網域、Zone ID、Worker 名稱與 `VITE_TAVCODE_ENTRY` 操作；若無，向使用者確認目標網域、Zone ID 與主機 Tunnel 網址後再建立。
2. **先打包桌面安裝程式（不要帶 `VITE_TAVCODE_ENTRY`）**：
   - 確認環境變數中沒有 `VITE_TAVCODE_ENTRY`，執行 `npm run package:win`。
   - 產出位於 `release/tavcode Setup <version>.exe`。桌面版內建的網頁應預設連線到自身 `location.origin`，所以必須在不帶 `VITE_TAVCODE_ENTRY` 的狀態下打包。
3. **再建置並部署獨立 PWA**：
   - 僅在該次建置設定 `VITE_TAVCODE_ENTRY=<主機 Tunnel HTTPS 網址>`，執行 `npm --workspace=@tavcode/web run build`，建置完立即清除該環境變數。
   - 清空並重新將 `apps/web/dist/` 完整複製到 `.cloudflare/output/v1/workers/default/assets/`（避免殘留舊版雜湊檔）。
   - 執行 `cf deploy --prebuilt` 上傳至 Cloudflare。
   - 驗證公開網址回傳 HTTP 200 且 HTML 指向新版的 JS/CSS 檔名。
4. **版控安全檢查**：絕對不要將 `.cloudflare/`、`release/`、`DEPLOY.local.txt` 或任何 Tunnel Token、配對碼、Zone ID 提交到 Git。
