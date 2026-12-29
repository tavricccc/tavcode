# tavcode Native Desktop (Rust + GPUI)

原生 Rust + GPUI (`gpui 0.3.0`, Direct3D 11 GPU 渲染) 實作的 `tavcode` 桌面主程式，直接以原生 GPU 介面連線 `tavcode-daemon`（不嵌入 WebView）。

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

## 建置與測試

```powershell
# 1. 單元與協定整合測試（含跨來源 token 隔離、/entry subpath 下鑽、合成 WAV 重試轉寫）
cargo test --manifest-path native/desktop/Cargo.toml

# 2. 建置精簡 Release 執行檔
./native/desktop/scripts/build.ps1

# 3. 打包獨立目錄（含同目錄 tavcode-daemon.exe）
./native/desktop/scripts/package.ps1

# 4. 啟動（預設連接 127.0.0.1:4380）
./native/desktop/scripts/run.ps1
```

## 環境變數

- `TAVCODE_DAEMON_HOST` / `TAVCODE_DAEMON_PORT` / `TAVCODE_DAEMON_URL` — 指定背景服務位址（預設 `http://127.0.0.1:4380`）。
- `TAVCODE_DAEMON_BIN` — 明確指定 `tavcode-daemon.exe` 路徑。
- `TAVCODE_NO_DAEMON_SPAWN=1` — 不自動拉起背景服務（僅連線既有服務）。
- `TAVCODE_DESKTOP_DATA_DIR` — 覆寫 `window-state.json` 與 `daemon.pid` 儲存目錄（隔離測試用）。
- `TAVCODE_ISOLATED=1` — 停用單一實例鎖與系統列（供自動化測試與效能基準量測使用）。

## 已知限制與尚未完全還原項目

1. **Quick Look 圖片預覽**：目前會經所屬裝置 API 驗證與載入圖片位元組並顯示尺寸／格式／大小，本機可點「開啟」或「在檔案總管中顯示」、遠端可「下載」，但 GPUI 視窗內直接點陣解碼繪製縮圖尚未實作。
2. **設定 → 服務供應商表單欄位**：供應商切換、啟用／用量開關、共用／隔離切換、登入、新增與刪除均已接通 API，但顯示名稱／別名／徽章／預設模型與 ACP 自訂執行檔路徑目前為檢視欄位，尚未改為可編輯輸入框。
3. **自訂 T3 Theme CSS**：原生 GPUI 非 DOM 環境，已支援顏色 token、深淺色與 `--round` 圓角倍數，但不執行任意自訂 CSS 規則。
4. **進階桌面互動**：側邊欄／右側抽屜拖曳調整寬度、輸入框 `/` 斜線指令與 `@` 對話自動完成彈窗、拖放檔案上傳與 Markdown 表格／語法高亮目前尚未完整實作。
5. **自動更新下載安裝器**：已實作 `/api/health` `supportsIdleShutdown` 與 `/api/shutdown?forUpdate=1` 流程，但尚未串接 GitHub Release 安裝檔下載與自動套用。
