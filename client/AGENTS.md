# client

tavcode 的新桌面介面。從 [anomalyco/opencode](https://github.com/anomalyco/opencode) 的 `packages/desktop` 分出來，起點是 `ae03b658805706dc44c53dfc851fc30e641d96c4`（MIT，授權見 `LICENSE` 和 `THIRD_PARTY_NOTICES.md`）。之後不再合併上游，需要的修正逐一挑進來。

- 後端是 `native/daemon`，介面直接使用 tavcode 的 API，不模仿 opencode 伺服器。連線與格式轉換放在 `crates/opencode-kit/src/tavcode`，共用 `native/client-core` 和 `native/protocol`。
- Rune 是外部套件，固定在 `Cargo.toml` 的版本，不分支、不修改。所有 Rune 套件用同一個 `rev`。
- 用不到的功能徹底移除：程式、設定頁、指令、選單、文字、資源和相依套件一起刪，不留開關或空殼。
- 不連到 opencode 的任何網址，不送遙測。唯一的暫時例外是內嵌瀏覽器的元件下載，正式發布前換成自己的來源。只向使用者自己的裝置要目前畫面需要的資料。
- 檔案預覽用這裡原有的那套，包含 Office。不帶 Chromium：PDF 用 Windows 內建的讀取器，HTML 和內嵌瀏覽器（含代理操作網頁）暫時照 opencode 原本的做法，不拆。
- 原有的動畫全部保留，新畫面缺的動畫要補上，用 `motion` 既有的節奏，不另訂一套。主題只用這裡內建的，不搬舊介面的主題。
- 模組分層見 `ARCHITECTURE.md`。狀態有多個階段時，用明確的 `enum` 加上單一轉換函式。
- 本機只做檢查，在 `client/` 執行 `mbx check -p opencode-desktop --no-default-features --features embed-plugins`。建置與測試交給 GitHub Actions。
- 新寫的邏輯要有測試。上游「不寫測試」的規定不適用。
