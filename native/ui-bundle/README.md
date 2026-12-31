# tavcode-ui-bundle

動態介面的格式、檢查、簽章更新與開發伺服器。改 `bundle/` 裡的樣式、排版、圖示、文字或動畫，不必重新編譯 App。

這個 crate 不依賴 GPUI，也不執行任何腳本：bundle 只有資料，所有元件與操作都由 Rust 定義。

## 資料夾

```text
bundle/
├── bundle.json            版本、revision、可用的執行環境範圍
├── tokens/                顏色、字型、間距、圓角、陰影、動畫、版面寬度分界
├── components/            各元件的尺寸。regular 是桌面，compact 只寫手機不同的值
├── layouts/               各元件裡要放哪些零件、順序為何
├── pages/<id>.json        完全由 bundle 描述的頁面，檔名就是頁面 ID
├── locales/zh-TW.json     固定文字
├── icons/*.svg
└── images/                svg、png、jpg、webp
schema/                    給編輯器與 agent 的 JSON Schema，由 Rust 型別產生
```

- `tokens`、`components`、`locales` 沒寫的欄位沿用 App 內建值；`layouts` 沒有整個檔案時才沿用。
- 每個 JSON 的 `$schema` 會讓編輯器自動提示可用的名稱與範圍。
- 這個資料夾也會編進 App，作為備援介面。

## 指令

在 repo 根目錄或 `native/ui-bundle` 執行。前面加上 `cargo run --manifest-path native/ui-bundle/Cargo.toml --`，或直接用建好的 `tavcode-ui`。

| 指令 | 用途 |
| --- | --- |
| `dev [資料夾]` | 監看並即時更新裝置，只聽 `127.0.0.1:4390` |
| `dev --listen 192.168.1.10:4390` | 開放手機連線，啟動時顯示配對碼 |
| `dev --pairing-code <碼>` | 固定配對碼（至少 8 字元）；透過 tunnel 對外時必須設定 |
| `watch [ws://…]` | 在終端機模擬一台裝置 |
| `validate [資料夾]` | 檢查 |
| `stamp --version <桌面版版本>` | 內容有變時把 revision 加一；`bundle.lock` 記住這一版的內容 |
| `schema` / `schema --check` | 重新產生／確認 `schema/` |
| `keygen --out <檔案>` | 產生私鑰檔，只顯示公鑰 |
| `sign --key <檔案>` | 只簽章，寫入 `bundle.signed.json`。每次 `stamp` 後執行並一併提交，GitHub 才能建置 |
| `assemble --out <資料夾>` | 核對 `bundle.signed.json` 並輸出和 `pack` 相同的檔案，不需要私鑰 |
| `pack --out <資料夾> --key <檔案>` | 簽章並輸出靜態網站檔案，也可用 `--key-env <變數>` |

區網的 `ws://` 沒有加密，只在信任的網路使用；其他情況請用 tunnel 的 `wss://`。

## 接進 App

```toml
tavcode-ui-bundle = { path = "../ui-bundle", default-features = false, features = ["dev-client"] }
```

正式版拿掉 `dev-client`，就完全不含連線到開發伺服器的程式碼。

```rust
let ui = UiRuntime::start(UiConfig {
    data_dir,                            // 只給這個 crate 用的資料夾
    trusted_keys: release_keys(),
    runtime: RuntimeInfo::current(),
});

// 繪製：只是取一個 Arc，不碰 JSON
let snap = ui.snapshot();
let size = snap.tokens.breakpoints.size_class(width);
let style = snap.components.composer.get(size);
let parts = &snap.layouts.composer.get(size).trailing;
let accent = gpui::rgba(snap.tokens.colors.palette(theme_id, dark).accent.0);

// 更新通知：snapshot、錯誤或連線狀態一變就重繪
let mut changes = ui.subscribe();
while changes.changed().await.is_ok() {
    let state = changes.borrow_and_update().clone(); // snapshot、source、problems、dev
    // cx.notify()
}

// 每個新 snapshot 的第一個畫面顯示後呼叫；沒呼叫就視為啟動失敗，兩次後自動退回
ui.confirm_shown()?;

// 正式更新：fetcher 由 App 用現有的 HTTP client 實作 `Fetcher`
if let UpdateCheck::Ready { .. } = ui.check_for_update(&fetcher, "https://…").await? {
    ui.apply_update()?; // 等不在組字時呼叫；不呼叫的話下次啟動才套用
}

// 開發連線：在 Tokio 執行，會自動重連；丟棄 future 後呼叫 leave_dev() 回到已安裝的介面
let refused = ui.follow_dev(DevTarget { url, pairing_code, device_name }).await;
```

- 圖示：`svg().path(snap.icon("mic"))`，`AssetSource::load` 轉呼叫 `ui.snapshot().asset(path)`。路徑帶有內容雜湊，換圖後不會顯示 GPUI 快取的舊圖。
- 圓角是套用使用者「圓角」設定之前的值，仍要經過 `theme.radius()`。
- 執行環境版本是這個 crate 的版本。新增元件、操作或欄位時提高次版本，並把 `bundle.json` 的 `runtime.min` 一起調高；不相容的改動提高主版本。

## 更新安全

- `manifest.json` 內含清單原文與 Ed25519 簽章；每個檔案以 SHA-256 命名放在 `objects/`，裝置只下載缺少的。
- 每次發布都要提高 `bundle.json` 的 `revision`。同一個 revision 換內容會被拒絕。
- 裝置記得收過的最高 revision，遠端永遠不能降版。本機退回只改變目前使用的版本，不會降低這個紀錄。
- 啟動後兩次都沒有成功顯示、檔案損壞或不相容時，自動退回上一個成功的版本，再不行就用內建的。
- 輪替金鑰：先把新公鑰加進 `RELEASE_KEYS` 並發布 App，期間用新舊兩把金鑰一起簽（重複 `--key`），等舊版 App 都更新後才停用舊金鑰。

GitHub Actions 的 `UI bundle` 可手動執行，讀取 repo secret `UI_BUNDLE_SIGNING_KEY` 簽章，結果只會是 artifact。

## 發布

`native/desktop/scripts/package.ps1` 會先執行 `stamp`，再用私鑰簽章，把結果放進安裝檔的 `ui-dist`。背景服務從程式旁的 `ui-dist` 提供給手機與桌面 App，測試時可用 `TAVCODE_UI_DIST_DIR` 指定別的資料夾。

- 私鑰預設在 `%USERPROFILE%\.tavcode-signing\ui-release.key`，也可用 `TAVCODE_UI_SIGNING_KEY` 指定。不要放進版控，並另外備份：遺失後要發布內含新公鑰的 App，裝置才會再接受更新。
- 改了 `bundle/` 之後要提交 `stamp` 更新的 `bundle.json` 與 `bundle.lock`。`validate` 會擋下忘記增加 revision 的內容。
- `pages/` 裡有 `icon` 的頁面會出現在設定的導覽列。
