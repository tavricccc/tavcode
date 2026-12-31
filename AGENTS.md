# tavcode

## 哪些要改

| 位置 | 內容 | 狀態 |
| --- | --- | --- |
| `native/client-core` | 各平台共用的協定、連線與對話邏輯，不依賴 GPUI | 開發中 |
| `native/client-ui` | 各平台共用的 GPUI 介面，平台差異集中在 `platform` 模組 | 開發中 |
| `native/desktop` | Windows 桌面外殼：啟動、視窗、系統匣、更新與安裝 | 開發中 |
| `native/daemon` | 原生背景服務（Rust） | 開發中 |
| `apps/web` | 網頁版與手機 PWA，也會打包進原生版 | **暫停** |
| `packages/shared` | 網頁版用的共用型別 | **暫停** |
| `apps/desktop`、`apps/daemon` | Electron 桌面版與它的 Node.js 背景服務 | **暫停** |

- 使用者沒有明確要求時，不要改 Electron 版和網頁版：不加功能、不修錯、不調介面、不補齊原生版的新功能。
- 使用者看得到的改動要同時考慮原生桌面版和 iPhone、iPad 版。只做一邊時，在回報中說明。
- 網頁版保留，不刪除。
- `client-core` 和 `client-ui` 要能為 iOS 編譯。只有桌面能用的套件放在 `native/desktop`，介面要用到時先在 `platform` 加方法。
- 網頁版接的是原生背景服務。新的 API 寫在 `native/daemon`，改動既有 API 時不要讓網頁版壞掉。

## 本機只做檢查

本機只跑不產生執行檔的檢查。`native/` 底下每個資料夾是獨立的 Cargo 專案，進到有改動的那個再執行：

```powershell
mbx check --workspace --all-targets --all-features --locked
```

- 測試、clippy、debug 與 release 建置、安裝檔、iOS 和 npm 建置都交給 GitHub Actions。推送後看結果，失敗就修正再推。
- 需要執行程式時，下載 Actions 產生的檔案來跑，不要在本機建置。
- Actions 還沒涵蓋的檢查，加進 `.github/workflows/`，不要改在本機跑。
- 唯一例外是發布前編譯 `native/ui-bundle` 的 `tavcode-ui` 來簽章，因為私鑰只留在本機。
- 回報時分清楚哪些只在本機檢查過，哪些已由 Actions 測試。

## 發布

只發布 Rust 原生版。安裝檔由 GitHub Actions 建置，不要在本機打包：

1. 改好版本號後，在本機執行 `tavcode-ui stamp --version <版本>` 和 `tavcode-ui sign --key ~/.tavcode-signing/ui-release.key`，一併提交 `bundle.json`、`bundle.lock`、`bundle.signed.json`。私鑰只留在本機。
2. 推送到 main。`Windows` 流程產生 `tavcode-windows`（安裝檔和 `latest.yml`），`iOS` 流程產生 `tavcode-ios-unsigned-ipa`。
3. 兩個流程都成功後，才用同一個 commit 的檔案建立發布頁。

發布頁要上傳同一次建置的安裝檔和 `latest.yml`。舊的 Electron 版靠 `latest.yml` 自動更新成原生版，缺了就收不到更新。

## 不要搬動或刪除 Electron 資料夾

原生版的建置仍會讀取 `apps/desktop`：

- `build/icon.png`、`build/icon.ico`：程式與工作列圖示
- `electron-builder.json`、`build/` 內的安裝腳本：原生安裝檔的設定
- `package.json`：安裝檔的版本號

`npm test` 和 `npm run typecheck` 也包含這兩個資料夾。改了 `packages/shared` 之後，要確認它們仍然通過。
