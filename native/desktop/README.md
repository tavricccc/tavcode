# tavcode Native Desktop (Rust + GPUI)

原生 Rust + GPUI (`gpui 0.3.0`, Direct3D 11 GPU 渲染) 實作的 `tavcode` 桌面主程式，直接以原生 GPU 介面連線 `tavcode-daemon`（不嵌入 WebView）。

## Windows 原地升級

在專案根目錄執行 `./native/desktop/scripts/installer.ps1`，會建置原生可攜版，再用既有 NSIS 流程產生 `release/native/tavcode-native-win-x64-<版本>.exe`。若已確認可攜版是本次要交付的內容，可加上 `-UseExistingBundle` 直接打包。

安裝程式與 Electron 共用應用程式識別碼，沿用原安裝位置和捷徑。請等工作結束，從系統匣選「結束並停止背景服務」，再執行安裝程式。原生版沿用 `~/.tavcode`，不會匯入 Electron 本機儲存的收藏模型和上次開啟的對話位置。

在本機使用 `./native/desktop/scripts/update-running-native.ps1` 可套用已建好的原生可攜版。先保留未送出的草稿。更新程式會確認連接埠由這份安裝的背景服務使用，等所有對話閒置，再請背景服務檢查待寫入資料並安全停止。若還原失敗，備份位置會記在 `%LOCALAPPDATA%\tavcode-native-update.log`。

## 對話操作

- 在輸入框鍵入 `/` 可查看帳號提供的指令和本機捷徑。用上下鍵選取，Enter 或 Tab 插入指令，Esc 關閉。供應商指令可再加參數後送出，與捷徑同名時優先。新對話沿用同裝置、同專案、同帳號已載入的指令。
- 在時間軸頂端按「載入更早的訊息」可往前翻頁。用向下箭頭回到最新訊息。
- 展開「處理中」可查看正在執行的子任務。完成後，結果會留在對話中，收合工作紀錄也能看到。點選結果可開啟子對話。
- 按回覆下方的複製圖示可複製整段回覆，包含 Markdown 格式。舊對話也支援這項操作。
- 額度用盡時會等所有已用完的時段重置。若尚未產生答覆也沒有執行工具，會保留原訊息與附件。已開始工作則改用繼續指令，後續排隊內容會一併排定。切換帳號會暫停原排程。

## 預覽與舊對話

- 桌面圖片預覽可雙擊進入全視窗。用左右方向鍵換圖、加減鍵縮放、`0` 還原、`Esc` 關閉。手機可在圖片預覽點全螢幕按鈕，雙指縮放，回到原比例後左右滑動換圖。
- 錄音時按 × 取消，點麥克風結束並轉寫。取消會捨棄尚未寫入草稿的片段，保留草稿中已有的文字。
- 舊對話下次送出時，若 tavcode 管理的 Git 工作目錄已被移除，背景服務會嘗試重新開啟原分支。原分支也不存在時，會從專案目前的 HEAD 建立新的獨立分支並提示。無法還原已刪除的未提交變更。

## 目錄結構

- `Cargo.toml` / `Cargo.lock` — 獨立 Cargo 專案，產出執行檔 `tavcode` (`tavcode.exe`)，授權 `AGPL-3.0-or-later`。
- `.cargo/config.toml` — 精簡建置設定（`debug = false`、`incremental = false`、`strip = "symbols"`、`_LINK_=/DEBUG:NONE`）。
- `src/`
  - `protocol.rs`, `api.rs`, `ws.rs` — REST & WebSocket 協定客戶端（依 origin 隔離 Bearer Token，絕不把本機 token 送到遠端 peer）；支援 `/api/threads/:id/messages/:eventId/entry` 與 `/api/threads/:id/entry`（含 `path` + `subpath`）、form/secret 回覆、配對碼與遠端裝置管理、附件上傳與語音轉寫。
  - `daemon.rs` — 原生 `tavcode-daemon.exe` 探索、無黑窗背景啟動、健康檢查與安全停機（不自動退回 Node）；以 `url::Url` 嚴格驗證 loopback。
  - `file_ref.rs` — 跨平台路徑／資料夾／檔案／圖片／`file://` URI 解析、行號提取、工作區逃逸防護與本機／遠端權限矩陣。
  - `voice.rs` — Windows 原生 WinMM 麥克風錄音（點一下開始／再點一下結束並送轉寫、失敗保留音訊可重試、不自動錄音）與自動化測試用合成 WAV 產生器。
  - `theme.rs`, `icons.rs`, `text_input.rs`, `markdown.rs`, `timeline.rs` — MD3 Expressive 主題與 OKLCH 5 色盤、內嵌 SVG 向量圖示、IME 原生輸入框、原生 Markdown 與時間軸分組。
  - `system.rs` — 視窗幾何記憶、Windows 單一實例鎖、登入自動啟動（`HKCU\...\Run --background`）、系統列選單、安全本機檔案總管開啟／顯示與遠端下載。
  - `ui/` — 三欄式主工作區（側邊欄 `uniform_list` 虛擬化列表、主對話串與浮動輸入框、右側不重疊 ContextCard 與 SurfaceDrawer）、原地 Quick Look 預覽、設定視窗與用量視窗。
- `scripts/`
  - `build.ps1` — 建置精簡 Release 版 `tavcode.exe`。
  - `package.ps1` — 組合獨立可攜目錄（`tavcode.exe` + 同目錄 `tavcode-daemon.exe` + 圖示）。
  - `run.ps1` — 啟動本機桌面程式（支援隔離測試參數）。
  - `benchmark.ps1` / `electron_bench.cjs` — 可重現的隔離效能基準腳本（複製執行檔至暫存目錄避開檔案鎖、啟動隔離 `tavcode-daemon.exe` 與隨機 loopback 埠、交替量測 GPUI 與隔離 Electron 5 輪中位數）。

## 建置與測試

```powershell
# 1. 單元與協定整合測試（含跨來源 token 隔離、/entry subpath 下鑽、合成 WAV 重試轉寫、搜尋／續跑／維護／Tunnel 協定）
cargo test --manifest-path native/desktop/Cargo.toml

# 2. 建置精簡 Release 執行檔
./native/desktop/scripts/build.ps1

# 3. 打包獨立可攜目錄（自動組裝 tavcode.exe + tavcode-daemon.exe + web-dist/，缺漏自動建置、失敗即中止）
./native/desktop/scripts/package.ps1

# 4. 啟動（預設優先使用 bundle 目錄並連接 127.0.0.1:4380；可搭配 -DataDir 與 -Port 完全隔離桌面與 daemon 資料）
./native/desktop/scripts/run.ps1
# 隔離測試範例：
./native/desktop/scripts/run.ps1 -Port 4588 -DataDir "$env:TEMP\tavcode-isolated" -Isolated

# 5. 可重現隔離效能基準（GPUI vs 隔離 Electron，同原生 Rust daemon + 10 筆對話）
powershell.exe -NoProfile -ExecutionPolicy Bypass -File ./native/desktop/scripts/benchmark.ps1 -Runs 5
```

## 實測效能基準（Windows 11，5 輪中位數，同隔離原生 Rust daemon + 10 筆對話）

條件：外部起程（`Process.Start`）至首幀繪出對話清單（GPUI `window.on_next_frame` vs Electron `requestAnimationFrame × 2` after `[data-thread-item]`），無額外加罰、不含截圖延遲。

| 指標 | 原生 Rust + GPUI | 隔離 Electron | 倍率 |
| :--- | ---: | ---: | ---: |
| 外部起程 → 首幀繪出（中位數） | **124.99 ms**（優化前 157.02 ms） | 747.40 ms | **5.98x** |
| 行程內部 → 首幀繪出（中位數） | **97.99 ms**（Tokio 0.12 ms / D3D11 視窗 91.60 ms / 並行 bootstrap 91.71 ms） | 682.33 ms | **6.96x** |
| 工作集記憶體 RSS（中位數） | **65.1 MB**（1 程序） | 374.2 MB（4 程序） | **5.75x** |
| 執行檔體積 | **22.23 MB** | 239.30 MB | **10.76x** |

## 環境變數

- `TAVCODE_DAEMON_HOST` / `TAVCODE_DAEMON_PORT` / `TAVCODE_DAEMON_URL` — 指定背景服務位址（預設 `http://127.0.0.1:4380`）。
- `TAVCODE_DAEMON_BIN` — 明確指定 `tavcode-daemon.exe` 路徑（預設優先使用與 `tavcode.exe` 同目錄的執行檔）。
- `TAVCODE_WEB_DIST_DIR` — 明確覆寫背景服務供應網頁／手機端 UI 的靜態目錄；未設定時桌面拉起 `tavcode-daemon.exe` 會自動偵測同目錄 `web-dist/` 或工作區 `apps/web/dist/`。
- `TAVCODE_NO_DAEMON_SPAWN=1` — 不自動拉起背景服務（僅連線既有服務）。
- `TAVCODE_DATA_DIR` / `TAVCODE_DESKTOP_DATA_DIR` — 分別覆寫背景服務資料庫與桌面視窗狀態／PID 目錄（`run.ps1 -DataDir` 會同時隔離兩者）。
- `TAVCODE_ISOLATED=1` — 停用單一實例鎖與系統列（供自動化測試與效能基準量測使用）。

## 已知限制與邊界說明

1. **自訂 T3 Theme CSS**：原生 GPUI 非 DOM 環境，已支援從 daemon 載入與匯入 T3 Theme JSON v1、顏色 token、深淺色與 `--round` 圓角倍數，但不執行任意 DOM/CSS 選擇器規則。
2. **自動更新套用**：已實作原生版本比對與平台／架構檢查（嚴格排除 Electron 安裝包），並支援 `/api/health` `supportsIdleShutdown` 檢查；待正式發布原生桌面安裝資產後再啟用自動下載套用。
