# tavcode

## 哪些要改

| 位置 | 內容 | 狀態 |
| --- | --- | --- |
| `native/desktop` | 原生桌面版（Rust + GPUI） | 開發中 |
| `native/daemon` | 原生背景服務（Rust） | 開發中 |
| `apps/web` | 網頁版與手機 PWA，也會打包進原生版 | 開發中 |
| `packages/shared` | 網頁版用的共用型別 | 開發中 |
| `apps/desktop`、`apps/daemon` | Electron 桌面版與它的 Node.js 背景服務 | **暫停** |

- 暫停的部分不加功能、不修介面、不補齊原生版的新功能。只有使用者明確要求時才改。
- 使用者看得到的改動要同時考慮原生桌面版和網頁版。只做一邊時，在回報中說明。
- 網頁版接的是原生背景服務。新的 API 寫在 `native/daemon`，舊背景服務回 404 時，網頁版要能正常顯示。

## 發布

只發布 Rust 原生版。發布頁要上傳 `release/native/` 裡同一次建置的安裝檔和 `latest.yml`。舊的 Electron 版靠 `latest.yml` 自動更新成原生版，缺了就收不到更新。

## 不要搬動或刪除 Electron 資料夾

原生版的建置仍會讀取 `apps/desktop`：

- `build/icon.png`、`build/icon.ico`：程式與工作列圖示
- `electron-builder.json`、`build/` 內的安裝腳本：原生安裝檔的設定
- `package.json`：安裝檔的版本號

`npm test` 和 `npm run typecheck` 也包含這兩個資料夾。改了 `packages/shared` 之後，要確認它們仍然通過。
