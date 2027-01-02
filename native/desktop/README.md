# tavcode Native Desktop (Rust + GPUI)

原生 Rust + GPUI (`gpui 0.3.0`, Direct3D 11 GPU 渲染) 實作的 `tavcode` 桌面主程式，直接以原生 GPU 介面連線 `tavcode-daemon`（不嵌入 WebView）。

## Windows 原地升級

在「設定 → 一般 → 應用程式更新」檢查版本。按「更新並重啟」後會下載官方 Windows x64 安裝檔，比對 GitHub 的 SHA-256 和檔案大小，再開啟 Rust + GPUI 更新視窗。可攜版請從發布頁下載。自訂檢查來源只供測試，不能用來指定要執行的檔案。

更新程式會核對本機背景服務的執行檔路徑和連接埠。對話執行中、等待核准或正在寫入時，更新會等候並重試，可以取消。閒置後先讓背景服務安全退出，再通知桌面版連同系統匣一起關閉。舊原生版沒有退出通知，會在確認背景服務已停止後嘗試關閉視窗，仍留在系統匣才結束該安裝的桌面程序。無法確認服務身分時，請先從系統匣結束程式與背景服務再重試。

正式安裝檔由 GitHub Actions 的 `Windows` 流程建置，步驟在 `AGENTS.md` 的「發布」。需要在本機打包時，在專案根目錄執行 `./native/desktop/scripts/installer.ps1`，會產生 `release/native/tavcode-native-win-x64-<版本>.exe` 和對應的 `latest.yml`。可加 `-UseExistingBundle` 打包已確認的可攜版，或用 `-OutputDir release/native/preview` 隔離測試檔。安裝程式沿用 Electron 的應用程式識別碼、安裝位置、捷徑和解除安裝紀錄，可直接更新 Electron 版和 0.5.8 以前的原生版。原生版沿用 `~/.tavcode`。發布時須同時上傳外層安裝檔與同次建置的 `latest.yml`。

安裝程式直接把檔案寫到安裝位置，不經過 NSIS。更新時先在 tavcode 執行期間把有變動的檔案解到安裝資料夾內的暫存區，關閉 tavcode 後才改名換上；中途失敗會換回舊檔。解除安裝由 `tavcode.exe --uninstall` 執行，只刪除 `.tavcode-files` 列出的項目。

安裝檔的 `--verify` 會檢查內嵌檔案，`--preview ready|working|waiting|failed|uninstall` 只顯示該狀態的畫面，都不執行安裝。修改安裝畫面的文字後，要執行 `uv run --with fonttools native/desktop/scripts/build_setup_fonts.py` 更新內嵌字型。`scripts/test-installer.ps1` 會實際安裝、更新與解除安裝，只在 GitHub Actions 執行。

使用 PowerShell 7 執行 `./native/desktop/scripts/test-update-close.ps1 -CheckIdleTimer` 會啟動隔離的程式副本和模擬代理，測試核准等待、閒置釋放、接續對話與系統匣退出。

在本機使用 `./native/desktop/scripts/update-running-native.ps1` 可套用已建好的原生可攜版。更新程式會確認連接埠由這份安裝的背景服務使用，等所有對話閒置，再請背景服務檢查待寫入資料並安全停止。若還原失敗，備份位置會記在 `%LOCALAPPDATA%\tavcode-native-update.log`。

## 對話操作

- 「即時引導」會使用代理在連線時宣告的 `_session/steering` 能力。代理不支援或要求新回合時，引導訊息依送出順序排在一般排隊訊息前。按停止才會主動取消當前工作。
- 「設定 → 一般 → 代理閒置自動關閉」可輸入 1 至 10080 分鐘，預設 60，輸入 0 停用。進行中的對話、待核准、表單及機密輸入會保留。下次送出時會嘗試載入原工作階段，實際支援取決於代理。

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
- `../client-core/` — 不依賴 GPUI 的共用邏輯
  - `protocol.rs`, `api.rs`, `ws.rs`, `connection.rs` — REST 與 WebSocket 客戶端（依 origin 隔離 Bearer Token，絕不把本機 token 送到遠端裝置）、連線設定與 loopback 驗證。
  - `timeline.rs`, `markdown.rs`, `file_ref.rs`, `format.rs`, `document.rs` — 時間軸分組、Markdown、檔案路徑解析與權限、顯示格式、Office 文件讀取。
  - `ui_state.rs`, `notice.rs`, `media.rs`, `voice.rs`, `file_icons.rs` — 草稿保存、通知文字、影音格式、語音輸入狀態、檔案圖示對照。
- `../client-ui/` — 共用的 GPUI 介面，字型與圖示在 `assets/`
  - `ui/` — 側邊欄、對話、輸入框、資訊卡、預覽、設定與用量。
  - `theme.rs`, `icons.rs`, `text_input.rs`, `video.rs` — 主題、圖示、輸入框、影片畫面。
  - `platform.rs` — 介面需要的系統功能。各平台外殼實作 `Platform`，開視窗前呼叫 `platform::install`。
- `src/` — Windows 外殼
  - `main.rs`, `setup.rs` — 桌面程式與安裝程式的進入點。
  - `installer/` — 安裝、更新與解除安裝：檔案封裝、換檔、關閉程式、Windows 登錄與視窗。
  - `platform.rs` — 桌面版的 `Platform` 實作。
  - `daemon.rs` — 尋找、啟動與停止原生 `tavcode-daemon.exe`（不自動退回 Node）。
  - `system.rs`, `update.rs` — 視窗位置、單一實例、登入自動啟動、系統匣、檔案總管、檔案對話框與更新。
  - `audio.rs`, `video.rs`, `pdf.rs`, `voice.rs`, `notify.rs` — 以 Windows 內建功能播放影音、繪製 PDF、錄音與通知。
- `scripts/`
  - `build.ps1` — 建置精簡 Release 版 `tavcode.exe` 和安裝程式。
  - `package.ps1` — 組合獨立可攜目錄（`tavcode.exe` + 同目錄 `tavcode-daemon.exe` + 圖示）。
  - `run.ps1` — 啟動本機桌面程式（支援隔離測試參數）。
  - `benchmark.ps1` / `electron_bench.cjs` — 可重現的隔離效能基準腳本（複製執行檔至暫存目錄避開檔案鎖、啟動隔離 `tavcode-daemon.exe` 與隨機 loopback 埠、交替量測 GPUI 與隔離 Electron 5 輪中位數）。

## 建置與測試

```powershell
# 1. 單元與協定整合測試（含跨來源 token 隔離、/entry subpath 下鑽、合成 WAV 重試轉寫、搜尋／續跑／維護／Tunnel 協定）
cargo test --manifest-path native/client-core/Cargo.toml
cargo test --manifest-path native/client-ui/Cargo.toml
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
- `TAVCODE_WEB_DIST_DIR` — 明確覆寫背景服務供應網頁／手機端 UI 的靜態目錄；未設定時桌面拉起 `tavcode-daemon.exe` 會自動偵測同目錄 `web-dist/` 或工作區 `native/web-dist/`。
- `TAVCODE_NO_DAEMON_SPAWN=1` — 不自動拉起背景服務（僅連線既有服務）。
- `TAVCODE_DATA_DIR` / `TAVCODE_DESKTOP_DATA_DIR` — 分別覆寫背景服務資料庫與桌面視窗狀態／PID 目錄（`run.ps1 -DataDir` 會同時隔離兩者）。
- `TAVCODE_ISOLATED=1` — 停用單一實例鎖與系統列（供自動化測試與效能基準量測使用）。

## 已知限制與邊界說明

1. **自訂 T3 Theme CSS**：原生 GPUI 非 DOM 環境，已支援從 daemon 載入與匯入 T3 Theme JSON v1、顏色 token、深淺色與 `--round` 圓角倍數，但不執行任意 DOM/CSS 選擇器規則。
2. Windows 使用系統介面字型和中文字型，程式碼沿用 JetBrains Mono。裝飾動畫共用每秒 20 格的更新節奏，視窗不可見時暫停。

### 量測桌面資源

使用 PowerShell 7 執行 `./native/desktop/scripts/benchmark.ps1 -NativeIdleSeconds 8 -Runs 3`，加上 `-WithActiveAgent` 可測量模擬代理等待回覆的畫面。用 `-NativeBinary` 指定比較版本。每次以全新目錄建立 10 個對話，預熱 2 秒，回報工作集、私用記憶體、CPU 和 GPU 3D 引擎每秒使用的毫秒數。只計算桌面主程序，不含背景服務或代理。
