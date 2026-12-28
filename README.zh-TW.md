# tavcode

[English](./README.md) | 繁體中文

一款原生的 **ACP（Agent Client Protocol）** 代理式開發環境（ADE），讓你在桌機、筆電與手機之間無縫執行、編排並切換多個 AI 程式開發代理。

本專案採 TypeScript monorepo 架構（`shared` + `daemon` + `web` + `desktop` Electron）。背景 Daemon 會持續在常駐狀態下執行，即使關閉桌面視窗或切換裝置，代理程式的任務也不會中斷。

![tavcode 桌面版工作區](./docs/screenshots/desktop-workspace.png)

## 介面預覽

| 多帳號用量與額度面板 | 多實例供應商與 ACP 執行環境 |
| --- | --- |
| ![多帳號用量與額度面板](./docs/screenshots/usage-quota.png) | ![多實例供應商與 ACP 執行環境](./docs/screenshots/settings-providers.png) |

<details>
<summary>手機 PWA 介面</summary>

<p align="center">
  <img src="./docs/screenshots/mobile-pwa.png" alt="tavcode 手機 PWA" width="320" />
</p>

</details>

## 核心特色

### 100% 原生 ACP 多供應商執行層
- **統一代理介面**：原生支援 **Claude Code**（`claude-code-acp`）、**Codex**（`codex-acp`）與 **Antigravity**（`antigravity-acp`）。
- **具名多實例與帳號隔離**：每個驅動都能建立多個具名帳號實例（例如工作與個人帳號）並配上簡短徽章，自由選擇共用本機設定（`shared`）或完全獨立目錄（`isolated`），並提供一鍵官方 CLI 登入。
- **獨立 ACP Runtime 更新器**：在「設定 → 服務供應商」內即可檢查版本、指定自訂執行檔路徑，並針對各驅動獨立更新 ACP 執行環境。
- **動態模型、模式與思考等級控制**：即時探索各實例的模型、模式與推理等級，支援 `Ctrl+1`–`Ctrl+9` 快速切換。

### 配額儀表板與自動續跑佇列
- **多帳號用量與額度面板**：在單一視窗檢視各帳號的剩餘額度與重置時間。
- **限流／額度耗盡自動續跑**：當代理觸發速率限制或額度上限時，自動排程續跑、顯示倒數計時、偵測提早恢復的額度，並支援隨時撤回編輯。

### 內建編排用 MCP 伺服器
每個 ACP 工作階段都會自動掛載帶對話級驗證權杖的本機 MCP 伺服器（`POST /mcp`）：
- **跨模型／跨裝置子代理委派**：透過 `delegate_task` 將任務指派給任一具名實例、模型、思考等級或已配對的遠端機器，支援共用工作區（`shared`）或隔離的 Git `worktree`，完成後自動通知父對話。
- **對話交接與檢索**：提供 `thread_create`、`thread_list`、`thread_read`、`thread_search`、`thread_send` 與 `thread_organize`，搭配 `thr_...` 對話 ID 一鍵複製與輸入框 `@thread` 引用。
- **互動式 HTML 預覽**：`html_preview` 與 `html_render` 可直接呈現圖表、比較表與 UI 原型，不需額外啟動開發伺服器。
- **遮罩式密鑰輸入**：`request_secret` 透過遮罩介面安全向使用者取得密碼、Token 或 sudo 密碼，絕不寫入對話紀錄，並支援 `0600` 暫存檔傳遞。
- **排程與系統工具**：內建 `schedule_task` / `schedule_list` / `schedule_cancel`、`mcp_server_update`、`register_background_process` 與 Windows `prepare_bash` 腳本暫存。

### 跨裝置 Peer Mesh 與手機 PWA
- **對稱式多機聯網**：以配對碼或 QR Code 串聯多台電腦，內建 `cloudflared` Tunnel 管理與多網址競速（區網 + Cloudflare Tunnel HTTPS/WSS），即使在封鎖 VPN 的網路環境也能順暢連線。
- **獨立手機 PWA 介面**：專為手機打造的響應式介面，支援滑動手勢、對話輪次滑動導覽（Turn Scrubber）、快取預覽與分頁歷史載入，任一台電腦關機時仍可切換操作另一台在線機器。
- **Web Push 主動通知**：可選開啟推播通知，當代理提出問題、等待核准、發生錯誤或完成任務時即時提醒。

### 為日常開發打造的介面與工具
- **三欄式工作區與右側功能抽屜**：整合即時 `子代理`（即時串流與直接回覆）、`變更 Diff`（檔案清單與統一差異檢視）與 `檔案`（目錄樹與程式碼／Markdown／圖片預覽）。
- **原生 ACP 互動表單與提問卡片**：在對話中直接以選項卡片與補充備註回覆代理的結構化提問。
- **語音輸入**：內建 Gemini REST 語音轉錄，可自訂轉錄提示詞並路由至目標裝置設定。
- **背景 Daemon 與孤兒行程追蹤**：桌面版關閉時常駐系統列不中斷任務；停止工作階段時嚴格清理行程樹，並在「處理程序」面板列出殘留背景行程的 PID、監聽埠、記憶體與執行時間，一鍵清理。
- **主題擴充**：內建淺色／深色主題，並支援匯入 T3 Theme JSON v1 主題樣式。

## 專案架構

```text
tavcode/
├── packages/shared/   # 共用 TypeScript 型別與通訊協定定義
├── apps/daemon/       # Node.js 背景 Daemon（ACP、MCP、SQLite、Peer Mesh、Tunnel、Push）
├── apps/web/          # React 19 + Vite + Tailwind CSS v4 網頁前端與 PWA
├── apps/desktop/      # Electron 桌面封裝（系統列、開機自啟、Windows NSIS 安裝程式）
└── scripts/           # 桌面版打包與 Windows 階段式熱更新腳本
```

## 快速開始

### 環境需求
- **Node.js** 22.13 以上與 **npm**
- 至少安裝一個支援的 CLI／ACP 代理（`claude`、`codex` 或 `agy`），或直接從「設定 → 服務供應商」安裝／更新執行環境
- *（選配）* 在 `PATH` 中安裝 `cloudflared` 以啟用遠端連線與多機配對

### 安裝與開發啟動

```bash
npm ci
```

在兩個終端機分別啟動 Daemon 與前端：

```bash
# 終端機 1：背景 Daemon（預設 http://127.0.0.1:4380）
npm run dev:daemon

# 終端機 2：網頁前端（Vite 開發伺服器）
npm run dev:web
```

或直接啟動 Electron 桌面版：

```bash
npm run dev:desktop
```

### 建置、型別檢查與測試

```bash
npm run build
npm run typecheck
npm test
```

### 打包 Windows 安裝程式

```bash
npm run package:win
```

產出的安裝檔位於 `release/tavcode Setup <version>.exe`。

## 多裝置連線與手機 PWA 部署

請參閱 [DEVICES.md](./DEVICES.md) 了解如何透過 Cloudflare Tunnel 配對多台電腦，以及部署獨立手機 PWA 入口。

詳細架構、API 規格與同步機制請參閱 [DESIGN.md](./DESIGN.md)。

## 快捷鍵

| 快捷鍵 | 功能 |
| --- | --- |
| `Ctrl+N` | 開啟新對話 |
| `Ctrl+,` | 開啟設定 |
| `F` / `D` / `A` | 切換右側面板至 檔案 / Diff / 子代理（非輸入框焦點時） |
| `Ctrl+1` – `Ctrl+9` | 在模型選擇器中快速選取可見模型 |
| `/` | 在設定視窗內聚焦搜尋欄 |

## 授權條款

`tavcode` 採用 **GNU Affero General Public License v3.0 (AGPL-3.0-only)** 授權。完整條文請參閱 [LICENSE](./LICENSE)。
