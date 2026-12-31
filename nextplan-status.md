# nextplan.md 執行現狀與已決定事項

> **2026-12-31 更新：全部完成並合入 `main`。** 以下是 12-30 的中途紀錄，只供回顧。手機端最後改成和 PWA 一樣的「頁面＋底部面板」。

整理自對話 `thr_43urn2b7`（nextplan.md PWA 與手機端）與 `thr_puwvh37z`（接手 `thr_43urn2b7`），對照截至 **2026-12-30** 的實際 Git 分支與 worktree 狀態。

---

## 1. 整體進度總覽

- **整體完成度**：約 **46%**（33% 已完成測試並合入整合分支 `native-mobile`，約 13% 為初版已寫好但因額度上限中斷）。
- **目前狀態**：
  - `thr_43urn2b7`（Claude Opus）在第一波完成 2 項、第二波啟動後撞到 5 小時額度上限中斷。
  - `thr_puwvh37z`（`agy_private` / Gemini Carbon）接手並重派 3 個子代理，執行約 9 分鐘後撞到 Gemini 個人額度上限中斷。
  - **`main` 分支完全未動**（目前停在 `65c2653`，領先 `origin/main` 15 個 commit），所有原生手機端與動態 UI 改動皆在 `native-mobile` 與各任務分支上。

| 項目 | 佔比 | 狀態 | 分支／最新 Commit |
| --- | ---: | --- | --- |
| 拆出共用 `client-core` 與 `client-ui` | 15% | ✅ 已完成並合入 | `tavcode/still-pond` (`f885654`) → 已合入 `native-mobile` (`2cb2e95`) |
| 動態 UI 核心、簽章更新與開發伺服器 | 18% | ✅ 已完成並合入 | `tavcode/crisp-maple` (`435d658`) → 已合入 `native-mobile` (`22488c3`) |
| iOS 外殼、UIKit 橋接與雲端建置 | 17% | ⏸️ 中斷（約 60%） | `tavcode/pure-hill` (`34c2caa`，已推遠端，worktree 另有 8 檔未提交修正) |
| 對話捲動虛擬化與超長回覆分段 | 15% | ⏸️ 中斷（約 10%） | `tavcode/bright-sage` (`22488c3`，worktree 乾淨、無未提交修改) |
| 手機與 iPad 介面、配對與離線快取 | 20% | ⏸️ 中斷（約 10%） | `tavcode/pure-lake` (`22488c3`，worktree 有 2 檔未提交修改) |
| 動態 UI 接進兩端介面＋手機介面接入 iOS | 10% | ⏳ 尚未開始 | 待前兩項合入 `native-mobile` 後執行 |
| 最終整合、全套驗證與合入 `main` | 5% | ⏳ 尚未開始 | 由主對話統一整合 |

---

## 2. 已決定的原則與範圍

以下皆為使用者在 `thr_43urn2b7` 與 `thr_puwvh37z` 中明確確認的決策，接手時直接沿用，不必再問：

1. **執行範圍**：依據 [nextplan.md](file:///C:/Users/tav/projects/tavcode/nextplan.md) **一次做完，包含手機端（iPhone／iPad）**，不照原計畫分批延後。
2. **PWA 處置**：**先不動 PWA**，這次完全不修改、也不排移除步驟。
3. **順便修正長文捲動掉幀**：
   - 現有桌面版對話無虛擬化，每次重畫都會重建全部已載入訊息。
   - 除了清單虛擬化，**單則超長回覆也必須切到段落或程式碼區塊**，避免捲到單則長文時仍整則重算。
   - 同步維護跨訊息選字複製、搜尋跳轉、右側快速跳轉與自動跟隨到底部，並以功能測試驗證不退化（手機版共用同一套程式）。
4. **絕對不搶焦點**：
   - 不開會跳到前景的視窗，不模擬鍵盤滑鼠；測試優先以無視窗方式執行。
   - 若真的需要開視窗，僅能開在螢幕外、不取得焦點且用完即關；做不到就跳過並在回報中標為未驗證。
   - iOS 畫面驗證一律在 GitHub Actions 模擬器跑截圖，再用讀檔工具檢視。
5. **不做任何效能量測／基準**：
   - 本機與 GitHub Actions **都不量每幀耗時、不跑效能 benchmark、不設耗時門檻**（GitHub macOS runner 本身效能不穩定）。
   - 捲動修正只修邏輯並用功能測試確認行為正確，流暢度由使用者實機體感確認。
6. **GitHub Actions 使用原則**：
   - repo 為公開專案，macOS runner 不計費，可自由使用。
   - iOS workflow 只確認四件事：**能編譯、能啟動不閃退、畫面與功能正確、產出可側載 IPA**。
   - 推送 iOS 分支（`tavcode/pure-hill`）會連帶推上 `main` 尚未推送的 15 個 commit（先前已確認無私人資料）；`main` 本身不推。
7. **協作與模型分工**：
   - 主對話只負責調配子代理與最後整合，不親自做大型實作；並行子代理上限為 **3 個**。
   - 原指定子代理用 `claude` 的 Opus `low`；因額度用盡，在 `thr_puwvh37z` 改確認使用 `agy_private` 的 `Gemini Carbon (low)`（之後接手可視當下額度重新確認）。
   - 所有 Rust 建置／檢查／測試一律走 `mbx`。

---

## 3. 各模組詳細現狀

### 已完成並合入 `native-mobile`（`22488c3`）

1. **共用 Crate 拆分**（來源：`thr_2j22c23x` · `tavcode/still-pond` `f885654` → 合入 `2cb2e95`）
   - `native/client-core`（`tavcode_client_core`）：`api`、`ws`、`protocol`、`connection`、`timeline`、`markdown`、`file_ref`、`file_icons`、`format`、`document`、`media`、`notice`、`ui_state`、`voice`、`project_paths`。
   - `native/client-ui`（`tavcode_client_ui`）：`ui`（含 `TavcodeApp`）、`theme`、`icons`、`text_input`、`video`、`platform`、字型、圖示與 `build.rs`。
   - `native/desktop`（`tavcode_desktop`）：Windows 桌面外殼（`main`、視窗、系統匣、daemon 啟動、更新等）。
   - **驗證狀態**：三個 crate 原有測試全過；`client-core` 與 `client-ui` 通過 `aarch64-apple-ios` 的 `cargo check`。因「不搶焦點」原則，**尚未開窗比對桌面版實際畫面**。

2. **動態 UI 執行核心與開發伺服器**（來源：`thr_u33gpapv` · `tavcode/crisp-maple` `435d658` → 合入 `22488c3`）
   - 新增 `native/ui-bundle`：樣式／排版 JSON 驗證器、簽章驗證、差異下載更新、失敗自動退回上一版或內建介面、開發伺服器（`dev-client` feature 隔離，正式版不含開發伺服器連線碼）、CLI 與 GitHub Actions schema 檢查。
   - **驗證狀態**：33 個功能測試全過、clippy 與 schema 檢查通過；已移除原本的耗時毫秒顯示。**尚未接進桌面與手機介面**。

### 中斷待續（皆已切出分支與 worktree）

3. **iOS 外殼、UIKit 橋接與雲端建置**
   - 分支：`tavcode/pure-hill`（最新 commit `34c2caa`，已推至 `origin/tavcode/pure-hill`）
   - Worktree：`C:\Users\tav\.tavcode\worktrees\pure-hill`
   - 進度：
     - `thr_6nrz2xsp` 已完成 `native/ios` 外殼初版、系統功能模組（UIKit 橋接、GPUI 與 UIKit 雙輸入方案）、平行化模擬器測試 workflow（`.github/workflows/ios.yml`）與 README。
     - 當時遇到 GitHub Actions 官方效能降級、macOS runner 長期排隊，首次雲端建置（run `52758604986`）剛產出錯誤後，由 `thr_dxwhctdc` 接手修編譯錯誤並撞到額度上限。
   - **未提交修改（8 檔，+23 / -13）**：`native/ios/Cargo.lock`、`native/ios/system/Cargo.toml`、`native/ios/system/src/{keyboard,pasteboard,permissions,picker,qr,text_view}.rs`。
   - **待完成**：確認並提交上述修正、完成首次雲端編譯通過、跑通模擬器測試並檢視截圖、產出 IPA。

4. **對話捲動虛擬化**
   - 分支：`tavcode/bright-sage`（基準 `native-mobile` `22488c3`）
   - Worktree：`C:\Users\tav\.tavcode\worktrees\bright-sage`
   - 進度：`thr_csf94pyw` 與 `thr_9adm4e25` 皆在盤點完程式碼後撞到額度上限，**worktree 乾淨（0 變更）**。
   - **待完成**：實作對話清單虛擬化與超長單則回覆分段（`messages.rs`），補齊跨區段選字複製、搜尋跳轉、右側快速跳轉與自動跟隨的功能測試。

5. **手機與 iPad 介面**
   - 分支：`tavcode/pure-lake`（基準 `native-mobile` `22488c3`）
   - Worktree：`C:\Users\tav\.tavcode\worktrees\pure-lake`
   - 進度：`thr_frcnkdfe` 無變更；`thr_km9fmtuz` 盤點完剛開始修改就撞到額度上限（避開 `messages.rs` 避免與虛擬化衝突）。
   - **未提交修改（2 檔，+14 / -1）**：`native/client-core/Cargo.toml`、`native/client-core/src/protocol.rs`。
   - **待完成**：比照現有 PWA 補齊配對碼兌換、主機離線切換、最近對話離線快取、串流附件上傳、四級響應式版面（Compact / Medium / Expanded / Wide）、輸入法組字保護與開發尺寸預覽。

### 尚未開始（下一波）

6. **動態 UI 接進桌面與手機介面**（待 4、5 合入 `native-mobile` 後執行，因會改動大量 UI 檔案）。
7. **將共用手機介面接入 `native/ios` 並產出最終 IPA**（待 3、5、6 完成後串接）。
8. **最終整合、全套測試驗證與合入 `main`**（合入前確認桌面版實際畫面、清理已合併分支與 worktree）。

---

## 4. 下次接手建議順序

1. 先檢查三個 worktree 的現況：
   - `pure-hill`：檢視 `native/ios/system` 的 8 檔未提交修正，跑 `aarch64-apple-ios` 檢查後提交推送，看 GitHub Actions 結果。
   - `pure-lake`：檢視 `client-core` 的 2 檔未提交修改後繼續實作手機／iPad 介面。
   - `bright-sage`：直接從 `22488c3` 開始實作對話虛擬化與長回覆分段。
2. 以上三項互不衝突，可同時派 3 個子代理並行推進（記得帶入「不搶焦點、不做效能量測、PWA 不動、走 `mbx`」規則）。
3. 三項完成並合入 `native-mobile` 後，再派「動態 UI 接線」與「共用手機介面接入 `native/ios` 產出最終 IPA」，最後統一整合進 `main`。
