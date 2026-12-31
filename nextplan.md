# tavcode GPUI 跨平台移植與動態更新架構評估

**我建議移植至 iOS／iPadOS，也建議發展動態 UI，但暫時保留 PWA。**

目前的 GPUI 已經具備相當完整的 iOS 基礎，而且 tavcode 的 Client／Daemon 架構很適合這種移植。最大的工程挑戰會是手機操作體驗、文字輸入、長對話效能，以及如何讓既有 Rust UI 支援動態調整。

我最推薦的方向是：

- 保留 GPUI 原生 GPU 渲染。
- Windows 和 iOS 共用 Rust 業務邏輯及主要 UI 元件。
- 使用外部樣式、資源與有限度的宣告式 Layout。
- 開發時透過 WebSocket 即時同步 UI。
- 正式使用時透過簽名 UI Bundle 進行 OTA。
- Windows 額外使用 GPUI 官方 Rust Hot Reload。
- 初期不引入 JavaScript、Lua、WASM Runtime 或 WebView。

這樣有機會讓大部分日常 UI 調整完全不需要編譯 Rust，也不需要重新安裝 IPA。

以下分析基於 `C:\Users\tav\projects\tavcode` 的實際工作樹、`917bad6`、目前未提交的修改，以及截至 **2026 年 12 月 30 日** 的 GPUI 上游原始碼。

依照你的要求，這次**沒有執行任何測試、編譯、建置或安裝，也沒有修改任何檔案**。涉及效能、工期與重用率的數字是架構估算。

---

# 1. 整體可行性

| 項目 | 可行性 | 評估 |
|---|---|---|
| GPUI 移植至 iPhone | 🟢 高 | 已有官方 UIKit 與 Metal backend |
| GPUI 移植至 iPad | 🟢 高 | 現有桌面介面有不少可重用部分 |
| 共用 Rust 業務邏輯 | 🟢 很高 | Client／Daemon 已經分離 |
| 共用現有 GPUI 元件 | 🟡 中高 | 滑鼠操作和固定尺寸需要調整 |
| 中文輸入與軟體鍵盤 | 🟡 中 | 上游已有實作，但仍有已知問題 |
| 樣式及資源免編譯更新 | 🟢 很高 | 現有主題架構適合擴充 |
| 排版及頁面結構免編譯更新 | 🟢 高 | 需要建立受限制的 Layout Schema |
| 既有功能重新綁定 | 🟢 高 | 使用型別化 Action Registry |
| 任意 Rust 邏輯免編譯更新 | 🔴 低 | Rust 原生程式碼仍需要編譯 |
| iOS 正式 OTA UI 更新 | 🟢 高 | 使用資料型 Bundle |
| iOS 原生程式碼 OTA | 🔴 低 | 受 Code Signing 與執行權限限制 |
| 完全取代手機 PWA | 🟡 中高 | 需要先達成操作與功能完整性 |
| 完全淘汰瀏覽器版本 | 🟡 中 | 涉及另一個產品需求 |
| 避免 WebView 資源負擔 | 🟢 很高 | 推薦架構不需要瀏覽器引擎 |

---

# 2. 實際程式碼庫分析

## 2.1 現有架構比預期更適合移植

目前專案已經有相當清楚的服務邊界。

```text
Windows
│
├── native/desktop
│   └── Rust + GPUI
│
├── native/daemon
│   ├── Agent 執行
│   ├── 對話與資料管理
│   ├── 檔案操作
│   ├── REST API
│   └── WebSocket
│
└── apps/web
    └── React + PWA
```

iOS 不需要移植整個 tavcode。

原生手機程式只需要作為另一個 Client，透過現有網路協定連接 Windows 上的 Daemon。

```text
Windows GPUI ─────┐
                  │
iPhone GPUI ──────┼── HTTPS / WSS ── Rust Daemon
                  │                       │
iPad GPUI ────────┘                       ├── Agents
                                          ├── Files
                                          └── Sessions
```

這能直接避免 iOS 無法自由啟動子行程、執行 CLI、存取電腦檔案系統等問題。

即使 iPhone App 被系統暫停或關閉，Windows 上的 Agent 仍然能繼續執行。

## 2.2 現有 GPUI 規模

我對目前 `native/desktop/src/ui/` 進行了靜態統計。

| 項目 | 實際數量 |
|---|---:|
| Rust UI 檔案 | 29 |
| UI 程式碼行數 | 約 28,800 |
| `.on_click()` | 123 |
| 滑鼠相關 `.on_mouse_*()` | 52 |
| `.hover()` | 92 |
| 直接寫在程式裡的 `px(數字)` | 1,492 |
| `cx.listener()` | 275 |
| `.on_touch_*()` | 0 |
| `.on_long_press()` | 0 |
| `.on_back_gesture()` | 0 |

幾個重要檔案的規模：

| 檔案 | 行數 |
|---|---:|
| [ui/mod.rs](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/mod.rs) | 5,078 |
| [ui/messages.rs](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/messages.rs) | 4,891 |
| [ui/composer.rs](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/composer.rs) | 1,698 |
| [text_input.rs](file:///C:/Users/tav/projects/tavcode/native/desktop/src/text_input.rs) | 1,241 |

這些數字說明兩件事。

第一，現有介面已經很有重用價值，全部改寫成另一套 UI 語言的成本很高。

第二，目前尺寸、互動與排版仍然大量直接寫在 Rust 裡。要達到你希望的免編譯修改能力，必須逐步抽離這些設定。

---

## 2.3 各模組實際重用程度

以下是依照目前原始碼依賴關係估算的重用程度，並非已編譯驗證的比例。

| 模組 | 預估重用率 | 需要處理的部分 |
|---|---:|---|
| `protocol.rs` | 95–100% | 補手機端配對資料 |
| `api.rs` | 90–95% | 手機認證、配對與網路切換 |
| `ws.rs` | 85–95% | App 前背景切換及重連 |
| `timeline.rs` | 90–100% | 少量檔案引用相依 |
| `markdown.rs` | 90–100% | 可保留 Markdown 解析 |
| `theme.rs` | 85–95% | 字型、動態樣式 |
| `icons.rs` | 80–95% | 改為動態資源來源 |
| `ui/parts.rs` | 70–85% | 觸控尺寸、移除視窗控制項 |
| `ui/messages.rs` | 60–80% | 長按、選取、滾動、效能 |
| `ui/composer.rs` | 50–75% | 鍵盤、工具列、附件 |
| `text_input.rs` | 50–75% | UIKit 輸入整合 |
| `ui/settings/` | 55–80% | 頁面導覽與手機排版 |
| `ui/mod.rs` | 40–65% | 拆分狀態與平台功能 |
| `system.rs` | 0–15% | Windows 系統操作 |
| `daemon.rs` | 0–20% | 手機不啟動背景服務 |
| `setup.rs`、`update.rs` | 0–10% | Windows 安裝及更新機制 |

整體而言，我估計：

- **業務與資料邏輯可重用約 85–95%。**
- **原生 UI 程式碼可重用約 55–75%。**
- 手機導覽、輸入、附件及平台整合需要專門開發。

---

# 3. GPUI 最新 iOS 支援狀態

## 3.1 你已經使用支援 iOS 的版本

這是此次研究相當重要的發現。

目前的 [Cargo.toml:28](file:///C:/Users/tav/projects/tavcode/native/desktop/Cargo.toml#L28)：

```toml
gpui = "=0.3.0"
gpui_platform = "=0.3.0"
```

而 [Cargo.lock:1922](file:///C:/Users/tav/projects/tavcode/native/desktop/Cargo.lock#L1922) 已經包含：

```text
gpui_platform_ios 0.3.0
```

我也直接閱讀了本機 Cargo Registry 裡對應版本的 iOS 原始碼。

| 項目 | 狀態 |
|---|---|
| tavcode 使用版本 | 0.3.0 |
| crates.io 最新穩定版本 | 0.3.0 |
| 發布日期 | 2026-12-09 |
| 套件對應 commit | `531fd5df` |
| 最新上游 main | `a6bd2e0a` |
| iOS 渲染 | Metal |
| iOS 系統整合 | UIKit |

GPUI 現在有獨立的官方 repository。

- [GPUI 官方上游](https://github.com/zed-industries/gpui)
- [GPUI iOS backend](https://github.com/zed-industries/gpui/tree/main/crates/gpui_platform_ios)
- [gpui_platform_ios 0.3.0](https://docs.rs/crate/gpui_platform_ios/0.3.0)

官方目前仍將 iOS 標示為 Experimental。

**第一階段可以直接從現有 0.3.0 開始，不需要先更換 GPUI fork。**

## 3.2 官方 iOS 已經實作哪些功能

| 功能 | 上游狀態 | tavcode 還需要做什麼 |
|---|---|---|
| Metal GPU 渲染 | 已有 | 實機確認效能 |
| UIKit App 生命週期 | 已有 | 接上連線與狀態保存 |
| 點擊 | 已有 | 多數按鈕可沿用 |
| 原始觸控事件 | 已有 | 補手機手勢 |
| 慣性捲動 | 已有 | 和現有自動跟隨協調 |
| 長按 | 已有基礎辨識 | 實作選單與文字選取 |
| 邊緣返回手勢 | 已有 | 接上手機導覽堆疊 |
| 外接鍵盤 | 有基礎支援 | 驗證快捷鍵 |
| iPad 觸控板 | 已有捲動支援 | 驗證指標互動 |
| 軟體鍵盤 | 已有 | 補輸入框整合 |
| IME 組字 | 已有 UIKit 橋接 | 驗證中文輸入 |
| Safe Area | 已有 | 根 Layout 套用 |
| 旋轉與尺寸變化 | 已有 | 重新排列畫面 |
| 文字剪貼簿 | 已有 | 圖片及檔案另處理 |
| 原生檔案選擇器 | 尚未實作 | 自行橋接 UIKit |
| 儲存檔案對話框 | 尚未實作 | 自行橋接 UIKit |
| 完整多視窗體驗 | 仍有風險 | 初版使用單一場景 |

相關上游實作：

- [window.rs](https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform_ios/src/ios/window.rs)
- [text_input.rs](https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform_ios/src/ios/text_input.rs)
- [application.rs](https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform_ios/src/ios/application.rs)
- [platform.rs](https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform_ios/src/ios/platform.rs)

官方範例甚至已經使用和桌面版相同的 application 入口：

```rust
gpui_platform::application().run(|cx| {
    cx.open_window(WindowOptions::default(), |_, cx| {
        cx.new(|_| MobileApp::new())
    });
});
```

因此沒有必要先建立完整 SwiftUI App，再把 Rust 嵌進去。

---

## 3.3 最新上游有幾個值得注意的修正

目前發布的 0.3.0 尚未包含部分近期修正。

| 日期 | 上游修正 | 對 tavcode 的影響 |
|---|---|---|
| 12/29 | [#1214 鍵盤實際遮蔽範圍](https://github.com/zed-industries/gpui/pull/1214) | iPad 分割畫面與鍵盤位置 |
| 12/29 | [#1213 120Hz 更新率](https://github.com/zed-industries/gpui/pull/1213) | ProMotion 捲動與動畫 |
| 12/29 | [#1234 正確取得作用中視窗](https://github.com/zed-industries/gpui/pull/1234) | 焦點及視窗狀態 |
| 12/26 | [#852 返回手勢辨識](https://github.com/zed-industries/gpui/pull/852) | 側滑返回與手勢衝突 |

我的建議是先使用 0.3.0 進行架構設計，進入實機原型階段再比較穩定版和固定 commit 的上游版本。

不建議直接長期追蹤 `main`。GPUI 尚未到 1.0，近期連剪貼簿和執行器 API 都有變動。

## 3.4 尚未解決的上游問題

這幾個和 tavcode 的使用情境直接相關。

| Issue | 問題 | 影響 |
|---|---|---|
| [#719](https://github.com/zed-industries/gpui/issues/719) | 焦點切換至下一幀之間可能遺失輸入 | 快速輸入、貼上 |
| [#720](https://github.com/zed-industries/gpui/issues/720) | 軟體鍵盤 Return 以換行文字傳入 | 送出訊息 |
| [#1018](https://github.com/zed-industries/gpui/issues/1018) | 游標位於欄位開頭時刪除事件無法傳入 | 自訂編輯器 |
| [#238](https://github.com/zed-industries/gpui/issues/238) | 自動校正文字位置可能落後 | 輸入體驗 |
| [#1153](https://github.com/zed-industries/gpui/issues/1153) | 視窗釋放與 UIKit Scene 問題 | 重複開關視窗 |
| [#1243](https://github.com/zed-industries/gpui/issues/1243) | 高頻前景工作是否影響畫面提交仍待確認 | Agent 持續串流 |

這些問題不至於阻止開始移植，但會影響我是否建議你立即停止維護 PWA。

---

# 4. 哪些程式碼必須調整

## 4.1 Cargo 依賴

目前的 `Cargo.toml` 雖然已經將 Windows API 放在 `cfg(windows)`，仍有一些桌面依賴是無條件引入的。

| 依賴 | 目前版本 | iOS 評估 |
|---|---|---|
| `gpui` | 0.3.0 | 保留 |
| `gpui_platform` | 0.3.0 | 保留 |
| `serde`、`serde_json` | 1.x | 保留 |
| `reqwest` | 0.13.5 | 可沿用，驗證 TLS |
| `tokio` | 1.55.1 | 保留網路功能，拆出 process |
| `tokio-tungstenite` | 0.30 | 可沿用，驗證 WSS |
| `native-tls` | 0.2.18 | 有 Apple backend |
| `image` | 0.25.10 | 保留，限制圖片記憶體 |
| `pulldown-cmark` | 0.13 | 保留 |
| `sha2`、`hex` | 現有版本 | 可供 Bundle 完整性驗證 |
| `muda` | 0.20 | 移到桌面限定 |
| `tray-icon` | 0.25 | 移到桌面限定 |
| `rfd` | 0.17.2 | iOS 改用 UIKit |
| `open` | 5.4.5 | iOS 使用系統開啟介面 |
| `winresource` | 0.1 | Windows 建置專用 |
| `windows`、`windows-sys` | 現有版本 | 維持 Windows 限定 |

其中 `open` 比較容易被忽略。

我查看了它的 iOS 原始碼，實作是建立 `uiopen` 子行程。一般側載 App 不能依賴裝置上存在這類外部命令，所以仍然需要改成 UIKit 開啟網址。

## 4.2 桌面啟動流程

[main.rs:18](file:///C:/Users/tav/projects/tavcode/native/desktop/src/main.rs#L18) 目前負責：

- Windows 單一實例。
- 啟動或尋找 Daemon。
- 寫入 PID。
- 還原桌面視窗。
- 建立系統匣。
- 啟動 Tokio。
- 初始化 GPUI。

其中 Tokio、API、GPUI、字型初始化可以共用。

其他部分應留在 Desktop Shell。

手機需要自己的啟動流程：

```text
啟動 iOS App
    ↓
載入內建或上次成功的 UI Bundle
    ↓
讀取 Keychain 配對授權
    ↓
顯示最近快取的對話
    ↓
尋找可連線的 Daemon
    ↓
Bootstrap + WebSocket
    ↓
同步最新狀態
```

## 4.3 網路層是目前最有價值的資產

現有 [api.rs:17](file:///C:/Users/tav/projects/tavcode/native/desktop/src/api.rs#L17) 已經具備：

- 多裝置 API。
- 每個 Origin 獨立 Bearer Token。
- Bootstrap。
- 檔案上傳。
- 連線探測。
- 裝置身分驗證。

[ws.rs:39](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ws.rs#L39) 已具備：

- WebSocket 自動重新連線。
- 指數退避。
- `afterSeq` 接續。
- `thread_resync`。
- 訂閱管理。
- 心跳與連線探測。

這些都非常適合移到共用 Client Core。

但目前手機 PWA 另外有一些桌面版尚未完整涵蓋的能力。

- [connections.ts:73](file:///C:/Users/tav/projects/tavcode/apps/web/src/lib/connections.ts#L73) 的主機離線切換。
- [api.ts:343](file:///C:/Users/tav/projects/tavcode/apps/web/src/lib/api.ts#L343) 的手機配對碼兌換。
- [recentHistory.ts](file:///C:/Users/tav/projects/tavcode/apps/web/src/lib/recentHistory.ts) 的最近對話快取。

現有 Daemon 已經提供 `/api/peers/redeem`、`/api/peers/connections` 等端點，可以直接利用。

另外，原生版目前 [api.rs:930](file:///C:/Users/tav/projects/tavcode/native/desktop/src/api.rs#L930) 將 WebSocket Token 放在 URL query 中。手機版建議改為握手時傳入 Authorization header，減少授權資訊出現在代理伺服器及連線紀錄中的機會。現有 [auth.rs:90](file:///C:/Users/tav/projects/tavcode/native/daemon/src/auth.rs#L90) 已接受 Bearer header。

---

# 5. 推薦的新架構

我建議拆成四個主要部分。

```text
native/
│
├── client-core/
│   ├── protocol
│   ├── api
│   ├── websocket
│   ├── connections
│   ├── timeline
│   ├── markdown
│   ├── drafts
│   └── session
│
├── client-ui/
│   ├── components
│   ├── chat
│   ├── composer
│   ├── settings
│   ├── theme
│   ├── assets
│   └── dynamic_ui
│
├── desktop/
│   ├── main
│   ├── window
│   ├── tray
│   ├── daemon_launcher
│   ├── installer
│   └── updater
│
├── ios/
│   ├── main
│   ├── navigation
│   ├── lifecycle
│   ├── keychain
│   ├── permissions
│   └── platform
│
└── daemon/
    └── 維持現有架構
```

依賴方向：

```text
          Desktop Shell       iOS Shell
                │                │
                └───────┬────────┘
                        │
                    Client UI
                  Rust + GPUI
                        │
                   Client Core
                        │
                   Rust Daemon
```

## 5.1 最大的重構點是 TavcodeApp

[ui/mod.rs:332](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/mod.rs#L332) 的 `TavcodeApp` 目前同時持有：

- Tokio Runtime。
- API Client。
- Daemon 設定。
- WebSocket。
- 系統匣。
- 視窗。
- 主題。
- 對話。
- 草稿。
- 附件。
- 語音。
- 設定。
- 多裝置狀態。

這使得單獨重用某個畫面時，容易被迫帶入整個桌面應用程式。

建議逐步形成以下結構。

```rust
struct ClientState {
    sessions: SessionState,
    devices: DeviceState,
    conversations: ConversationState,
    drafts: DraftState,
    settings: SettingsState,
}

struct ClientUi {
    state: ClientState,
    theme: ThemeTokens,
    assets: UiAssets,
    navigation: NavigationState,
}
```

Desktop Shell 和 Mobile Shell 再各自持有自己的平台物件。

初期不需要導入 Redux、Elm 或另一套完整狀態框架。GPUI 的 Entity、Context、Event 已經足夠。

## 5.2 不要一次完成全部拆分

建議從以下順序開始：

1. 共用 `protocol`、`api`、`ws`。
2. 共用 `timeline`、`markdown`、`file_ref`。
3. 抽出 `theme`、`icons`、基礎元件。
4. 建立最小 iOS Shell。
5. 逐步把聊天與輸入邏輯從 `TavcodeApp` 移出。

這樣 Windows 可以持續開發，避免長時間維護一個尚未完成的大型重構分支。

---

# 6. 手機介面移植成本

## 6.1 響應式 Layout

目前 [system.rs:15](file:///C:/Users/tav/projects/tavcode/native/desktop/src/system.rs#L15) 設定：

```rust
WINDOW_MIN_WIDTH = 980.0
WINDOW_MIN_HEIGHT = 640.0
```

而 [panes.rs:14](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/panes.rs#L14) 設定：

```rust
MIN_PANE_WIDTH = 420.0
MAX_PANES = 4
```

現在的桌面 UI 明顯預期使用相對寬的畫面。

建議改為依實際可使用寬度劃分 Layout，支援 iPad 分割畫面與 Windows 窄視窗。

| Layout | 建議初始寬度 | 介面 |
|---|---|---|
| Compact | < 600 | 單頁導覽 |
| Medium | 600–899 | 可收合側欄 |
| Expanded | 900–1199 | 側欄＋聊天 |
| Wide | ≥ 1200 | 完整桌面、多對話 |

這些是設計起點，後續依內容實測調整。

現有 PWA 的 [useIsMobile.ts:3](file:///C:/Users/tav/projects/tavcode/apps/web/src/lib/useIsMobile.ts#L3) 則是以 899px 為分界，可以沿用其行為作為參考。

### iPhone

```text
┌─────────────────────┐
│  ‹   對話名稱     ⋯  │
├─────────────────────┤
│                     │
│     Conversation    │
│                     │
│     Tool Results    │
│                     │
├─────────────────────┤
│  ＋  輸入訊息    ↑   │
├─────────────────────┤
│ 對話    用量    設定  │
└─────────────────────┘
```

### iPad

```text
┌──────────┬─────────────────────┐
│ 對話列表  │    Chat Header      │
│          ├─────────────────────┤
│ Project  │                     │
│ Threads  │    Conversation     │
│          │                     │
│          ├─────────────────────┤
│ Settings │      Composer       │
└──────────┴─────────────────────┘
```

手機可以直接參考目前 [MobileShell.tsx:327](file:///C:/Users/tav/projects/tavcode/apps/web/src/components/MobileShell.tsx#L327) 的導覽方式，包括子任務頁面、側滑返回與設定頁面堆疊。

iPad 則比較適合重用現有 GPUI 的 Sidebar、Chat 與 Drawer。

## 6.2 文字輸入是最高風險項目

目前的 [text_input.rs:755](file:///C:/Users/tav/projects/tavcode/native/desktop/src/text_input.rs#L755) 已經實作 `EntityInputHandler`，包含：

- UTF-16 位置轉換。
- IME marked text。
- 選取範圍。
- 游標位置。
- 組字替換。
- 自訂文字排版。

這是非常好的起點。

但對照 GPUI 0.3.0 的 `EntityInputHandler`，目前尚未覆寫幾個 iOS 很重要的介面：

```rust
set_selected_text_range()
selection_bounds_for_range()
text_length_utf16()
text_input_configuration()
```

此外，應用程式主動變更文字與選取範圍時，還需要接上：

```rust
window.notify_text_input_changed(...)
window.notify_text_selection_changed(...)
```

目前桌面的 Enter 送出邏輯主要依賴快捷鍵，但 iOS 軟體鍵盤 Return 可能直接送入換行。

因此我會將手機預設設計成：

- Return 換行。
- 明確的送出按鈕。
- 外接鍵盤保留可設定快捷鍵。
- IME 組字期間禁止誤送。
- 熱更新期間保留輸入框 Entity 和焦點。

如果實機證明 GPUI 自訂輸入框的選取、中文組字、放大鏡或自動校正體驗仍不理想，我建議只將 Composer 的編輯區換成 UIKit `UITextView`。

其他畫面仍然使用 GPUI。

這是整個移植計畫最值得保留的備案。

## 6.3 長對話與捲動

[ui/messages.rs:1708](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/messages.rs#L1708) 目前會建立一份扁平的 `Vec<AnyElement>`，逐一產生已載入的 Timeline Block。

雖然已經有 `blocks_cache`，但畫面更新時仍可能建立大量 UI 元件。

目前還有：

- 自訂捲動跟隨動畫。
- 約 14ms 的動畫更新計時。
- 滑鼠拖曳選取。
- 右側對話快速跳轉。
- 長篇 Markdown 自訂繪製。

手機移植時應優先處理：

- 畫面範圍外的訊息延遲建立。
- 可變高度虛擬列表。
- 歷史訊息分頁。
- 圖片縮圖及記憶體上限。
- 使用者手動滑動時停止自動跟隨。
- 長按選取、複製及引用。
- 捲動位置以事件 ID 保存。

GPUI 本身已有 `list` 及 `ListState`，可以優先研究其適用性。

---

# 7. GPUI 元件庫與第三方方案

## 7.1 gpui-component / GPUI Kit

目前 tavcode 沒有直接依賴 `gpui-component`，主要使用自己的元件。

截至本次查詢，最新 `gpui-component 1.2.0` 的依賴已提供 GPUI `=0.3.0` 選項。

而 [GPUI Kit Mobile 文件](https://github.com/longbridge/gpui-kit/blob/main/website/docs/mobile.md) 也提到，團隊曾在行動平台驗證部分 AI 聊天介面，包括：

- TextView。
- Button。
- Menu。
- Popover。
- Scrollbar。
- Input。
- Textarea。
- 文字選取。

這對 tavcode 有高度參考價值。

不過，該文件的行動範例使用過 `gpui-pre-mobile` 相容分支，和官方 0.3.0 backend 的組合仍然需要額外確認。

**我會保留 tavcode 的設計系統，選擇性參考 GPUI Kit 的輸入與文字元件。**

## 7.2 gpui-mobile

[itsbalamurali/gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) 和 [Longbridge 的相容分支](https://github.com/longbridge/gpui-mobile) 提供另一條移植路線。

特別值得參考的是原生 Swift 容器搭配 GPUI 內容的做法。

但現在已有官方 iOS backend，初期直接依賴另一個 fork 會增加版本同步與維護成本。

除非遇到官方 backend 無法解決的重大問題，否則不優先採用。

---

# 8. Hot Reload 方案研究

這是我認為本次最值得投入的部分。

## 8.1 GPUI 已有官方 Hot Reload

GPUI 0.3.0 已經整合 Dioxus Subsecond。

相關實作：

- [官方整合 PR #65738](https://github.com/zed-industries/zed/pull/65738)
- [hot_reload.rs](https://github.com/zed-industries/gpui/blob/main/crates/gpui/src/hot_reload.rs)
- [Dioxus Hot Reload 文件](https://dioxuslabs.com/learn/0.7/essentials/ui/hotreload/)

運作方式大致如下：

```text
修改 Rust
    ↓
Dioxus CLI 偵測變動
    ↓
重新編譯受影響的 Rust 程式碼
    ↓
產生原生 Patch
    ↓
WebSocket 通知執行中的 GPUI
    ↓
Subsecond 替換函式
    ↓
重新渲染，保留既有狀態
```

GPUI 原始碼的 `build.rs` 已經包含 Windows 和 iOS，但需要啟用 `hot-reload` feature 及 debug assertions。

### 優點

- 不必大規模改寫 GPUI UI。
- 可以保留應用程式狀態。
- 修改真正的 Rust UI 程式碼。
- 保留 Rust 型別檢查。
- 不需要每次重新啟動整個程式。

### 限制

- 仍然需要 Rust 編譯。
- 仍會產生磁碟寫入。
- 修改 struct 結構與函式簽章可能需要重新啟動。
- 官方主要攔截 View 與 Component Render。
- iOS 實機還涉及 Apple 工具鏈與原生 Patch 簽名。

tavcode 特別需要注意兩個自訂 Element：

- [InputTextElement](file:///C:/Users/tav/projects/tavcode/native/desktop/src/text_input.rs#L994)
- [RichParagraph](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/messages.rs#L1155)

它們直接實作 `request_layout`、`prepaint`、`paint`。不能假設官方 Hot Reload 能完整涵蓋這些自訂繪製階段。

**結論：適合作為 Windows 的額外開發工具，不能單獨滿足你的免編譯需求。**

---

## 8.2 gpui_style_hot_reload

我查看了 [alanthinker/gpui_style_hot_reload](https://github.com/alanthinker/gpui_style_hot_reload) 的 README、依賴及其 Layout 設計。

它比名稱所描述的功能更完整。

已經示範：

- 修改 `styles.pjson` 即時套用。
- 修改 `layout.pjson` 即時重新排版。
- 綁定 Entity 頂層欄位。
- 綁定既有 Rust 事件。
- 在動態 Layout 中嵌入 Rust 元件。
- 將 Layout 轉換回 Rust 原始碼。

這其實相當接近你想要的架構。

不過現有依賴為：

```toml
gpui = "0.2.2"
gpui-component = "^0.5"
```

和 tavcode 所使用的 GPUI 0.3.0 有版本差異，而且額外依賴自訂 PJson、動態欄位存取巨集等專案。

我的評價是：

**設計值得借鑑，暫時不建議將整個專案直接引入 tavcode。**

尤其 tavcode 有大量敏感功能，包括終端機、檔案、Agent 核准與機密輸入。通用動態欄位存取會增加不必要的風險。

---

## 8.3 其他原生 Hot Reload

[Graham-04/gpui-hot-reload](https://github.com/Graham-04/gpui-hot-reload) 示範了：

- 原生 Rust Patch。
- 自訂 Element 更新。
- 狀態保存。
- Patch 記憶體預算。
- 超過上限自動重新啟動。

它也揭露了原生 Hot Reload 的一項實際代價。

動態載入的舊原生函式庫可能仍被引用，需要保留或安全地回收。該專案透過限制 Patch 數量與檔案總量來管理。

對於特別在意 SSD 寫入量和長時間常駐記憶體的 tavcode，我會優先選擇資料型 Hot Reload。

---

## 8.4 全部方案比較

| 方案 | Rust 免編譯 | iOS OTA | 改造成本 | 額外資源 | 建議 |
|---|---|---|---|---|---|
| GPUI 官方 Subsecond | ✗ | 不適合正式版 | 低 | 中 | Windows 輔助 |
| gpui_style_hot_reload | ✓ | 可改造 | 中 | 低 | 參考設計 |
| JSON Style Tokens | ✓ | ✓ | 低 | 極低 | **採用** |
| TOML Style Tokens | ✓ | ✓ | 低 | 極低 | 可選 |
| JSON Layout Schema | ✓ | ✓ | 中 | 低 | **採用** |
| 自訂完整 UI DSL | ✓ | ✓ | 高 | 低至中 | 暫緩 |
| Server-Driven UI | ✓ | ✓ | 中 | 低 | 採用其更新方式 |
| Rhai | ✓ | 技術上可行 | 中高 | 低至中 | 暫緩 |
| Lua | ✓ | 技術上可行 | 中高 | 低 | 暫緩 |
| QuickJS | ✓ | 技術上可行 | 高 | 中 | 暫緩 |
| WASM Interpreter | Rust 模組仍需編譯 | 技術上可行 | 高 | 中 | 暫緩 |
| Windows DLL Reload | ✗ | ✗ | 高 | 中 | 不採用 |
| WebView | ✓ | ✓ | 低至中 | 高 | 不符合目標 |

### 為什麼暫不引入腳本引擎？

Rhai、Lua、QuickJS 都可以支援在執行期間改變邏輯。

但一旦引入，就需要處理：

- Runtime 與 Rust 之間的資料交換。
- 腳本生命週期。
- 記憶體限制。
- 執行時間限制。
- 非同步 API。
- 型別錯誤。
- 腳本除錯。
- 權限隔離。

例如 [Rhai](https://rhai.rs/book/safety/max-operations.html) 預設沒有執行操作次數上限，需要額外配置。[Wasmi](https://github.com/wasmi-labs/wasmi) 則提供 WASM 直譯與執行配額機制，但仍需要設計 Host API。

你目前主要希望動態修改的是介面、排版、動畫與既有操作，這些都不需要完整程式語言。

---

# 9. 我最推薦的動態 UI 架構

## 9.1 三層架構

```text
┌──────────────────────────────────┐
│        Dynamic UI Bundle         │
│                                  │
│  Style · Layout · Assets · Text  │
│  Motion · Bindings · Pages       │
└────────────────┬─────────────────┘
                 │
          Schema 解碼與驗證
                 │
┌────────────────▼─────────────────┐
│       Rust Component Registry    │
│                                  │
│  Chat · Composer · Button        │
│  Settings · Timeline · Actions   │
└────────────────┬─────────────────┘
                 │
┌────────────────▼─────────────────┐
│              GPUI                │
│                                  │
│     Windows D3D11 / iOS Metal    │
└──────────────────────────────────┘
```

所有實際渲染仍然由 GPUI 完成。

外部檔案描述元件如何排列、使用什麼樣式、綁定哪些既有操作。

## 9.2 第一層：動態設計系統

現有 [theme.rs:50](file:///C:/Users/tav/projects/tavcode/native/desktop/src/theme.rs#L50) 已有 `ThemeTokens`。

而 [theme.rs:200](file:///C:/Users/tav/projects/tavcode/native/desktop/src/theme.rs#L200) 已支援 `ThemeJsonV1`、明暗主題、顏色與 `--round`。

[ui/mod.rs:1235](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/mod.rs#L1235) 也已經能重新套用主題、同步輸入框顏色和觸發重繪。

這代表第一層不需要推倒現有架構。

建議擴充成：

```text
ui-bundle/
├── tokens/
│   ├── colors.json
│   ├── typography.json
│   ├── spacing.json
│   ├── radius.json
│   ├── shadows.json
│   └── motion.json
├── layouts/
├── components/
├── locales/
└── assets/
```

例如：

```json
{
  "spacing": {
    "xs": 4,
    "sm": 8,
    "md": 12,
    "lg": 16
  },
  "composer": {
    "padding": 12,
    "gap": 8,
    "radius": 18,
    "minHeight": 48,
    "fontSize": 15
  },
  "motion": {
    "sidebarDuration": 280,
    "popupDuration": 160,
    "easing": "easeOutCubic"
  }
}
```

現有 Rust：

```rust
div()
    .px(px(12.0))
    .gap(px(8.0))
    .rounded(px(18.0))
```

改為：

```rust
div()
    .px(style.composer.padding)
    .gap(style.composer.gap)
    .rounded(style.composer.radius)
```

這類改動仍保留完整的 Rust GPUI 組合方式。

完成一次改造後，後續調整上述值就不需要重新編譯 Rust。

### 動畫也適合這樣處理

例如目前 [ui/mod.rs:4492](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/mod.rs#L4492) Sidebar 動畫直接寫入 `0.34` 秒。

[parts.rs:379](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/parts.rs#L379) 也有 1,400ms 的動畫常數。

可以將時間、位移、透明度、曲線參數外部化，動畫計算本身繼續使用 Rust。

---

## 9.3 第二層：動態元件排列

這是我覺得最值得採用的折衷方案。

現有 Composer 不需要拆成幾百個 JSON 節點。

只要讓它的主要區塊可配置。

```json
{
  "component": "Composer",
  "style": "composer.default",
  "slots": {
    "leading": [
      "AttachmentButton",
      "ModelPicker"
    ],
    "content": [
      "DraftEditor"
    ],
    "trailing": [
      "VoiceButton",
      "SendButton"
    ]
  }
}
```

如果 Coding Agent 想將麥克風移到左側，只需要修改：

```json
{
  "leading": [
    "AttachmentButton",
    "VoiceButton",
    "ModelPicker"
  ],
  "trailing": [
    "SendButton"
  ]
}
```

`DraftEditor`、錄音功能、附件處理、訊息送出仍然保留原本 Rust 實作。

這種做法可以逐步套用到：

- Composer 工具列。
- Header。
- Sidebar。
- 設定頁面。
- Model Picker。
- 各種選單。
- Usage 頁面。
- 對話卡片操作列。
- 手機底部導覽。

而且不用把現有 28,800 行 UI 全面轉換。

---

## 9.4 第三層：動態頁面

針對開發頻繁、內容主要是既有元件組合的頁面，可以支援完整的宣告式 Layout。

例如建立新的外觀設定頁：

```json
{
  "id": "settings.appearance",
  "type": "Column",
  "gap": "lg",
  "children": [
    {
      "type": "Section",
      "title": "外觀",
      "children": [
        {
          "type": "ThemePicker",
          "bind": "settings.activeTheme"
        },
        {
          "type": "Toggle",
          "label": "跟隨系統",
          "bind": "settings.followSystem"
        },
        {
          "type": "Slider",
          "label": "文字大小",
          "bind": "appearance.fontSize",
          "min": 12,
          "max": 22
        }
      ]
    }
  ]
}
```

只要這些元件與資料欄位已經存在，就能新增一個完整頁面，不需要重新建立 IPA。

初期支援的元件可以控制在大約 15–25 種：

```text
Row             Column
Stack           Scroll
Spacer          Divider
Text            Icon
Image           Button
Toggle          Slider
Select          TextField
Section         Card
List            Sheet
Toolbar         Slot
```

複雜功能則以 Rust 元件嵌入。

```json
{
  "type": "Slot",
  "name": "ConversationTimeline"
}
```

我不建議把 Markdown 解析、程式碼區塊、輸入框或完整 Timeline 改成通用 JSON 元件樹。

---

# 10. 型別安全與 Coding Agent 開發體驗

動態 UI 最容易失去的優勢就是 Rust 的型別安全。

因此 Schema 應該由 Rust 型別定義。

以下是概念示意：

```rust
#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum UiNode {
    Row {
        children: Vec<UiNode>,
    },
    Column {
        children: Vec<UiNode>,
    },
    Button {
        label: String,
        action: UiAction,
    },
    Slot {
        name: ComponentSlot,
    },
}
```

配合：

- `serde`。
- `schemars` 或同類型 JSON Schema 產生工具。
- IDE 自動完成。
- 欄位範圍驗證。
- 元件版本相容性驗證。

Coding Agent 可以直接取得機器可讀的 UI 定義，例如：

```text
ui-schema/
├── bundle.schema.json
├── components.schema.json
├── actions.schema.json
└── tokens.schema.json
```

這樣 Agent 修改介面時，可以精確知道允許哪些屬性與操作。

## 10.1 事件綁定

推薦使用有限的 Action Registry。

```rust
enum UiAction {
    OpenSettings,
    NewThread,
    ToggleSidebar,
    OpenUsage,
    SelectTheme,
}
```

Bundle 只需要描述：

```json
{
  "type": "Button",
  "label": "查看用量",
  "action": "OpenUsage"
}
```

Rust 收到操作後，呼叫既有功能。

### 必須限制的功能

tavcode 能夠操作 Agent、檔案與終端機，動態 UI 的權限設計尤其重要。

以下功能應保留 Rust 控制：

- 執行任意命令。
- 讀寫任意檔案。
- 取得 Token 或機密內容。
- 核准 Agent 高風險操作。
- 移除裝置。
- 變更安全設定。

即使 Bundle 經過簽名，也不應讓一般頁面自行組合出這些權限。核准卡片和機密輸入畫面應保留受信任的固定元件及明確的使用者操作。

## 10.2 如何保留狀態

熱更新時必須保持：

- 使用者尚未送出的文字。
- 中文組字。
- 游標及選取範圍。
- 捲動位置。
- 目前對話。
- 正在上傳的附件。
- 開啟中的選單。
- WebSocket 連線。

因此每個重要元件都需要穩定 ID。

```json
{
  "id": "chat.composer.editor",
  "type": "DraftEditor"
}
```

更新時替換 Layout 描述，保留對應的 GPUI Entity。

如果更新涉及正在組字的 Editor 結構，就等組字完成再切換該區域，避免丟字或鍵盤突然收起。

---

# 11. Development Hot Reload

這是我建議你日常使用的開發流程。

```text
            Coding Agent
                  │
             儲存 UI 檔案
                  │
                  ▼
          Windows UI Dev Server
          ├── File Watcher
          ├── Schema Validation
          ├── Asset Hash
          └── WebSocket
                  │
          ┌───────┼────────┐
          ▼       ▼        ▼
       Windows  iPhone    iPad
         GPUI    GPUI     GPUI
```

## 11.1 開發伺服器

第一版可以直接利用專案既有的 Node.js／TypeScript 工具環境。

新增一個獨立的小型開發工具，例如：

```text
tools/ui-dev/
```

負責：

- 監控 JSON、SVG、圖片等資源。
- 合併短時間內的多次儲存。
- 驗證 Schema。
- 計算變更內容。
- 透過 WebSocket 通知裝置。
- 提供資源下載。
- 收集每台裝置的更新結果。

這個 Node.js 程序只存在於開發環境。

手機及正式 Windows App 不需要內嵌 Node.js。

## 11.2 每次修改的流程

例如 Agent 修改設定按鈕圓角。

```text
Agent 修改 tokens/radius.json
              ↓
Watcher 收到變更
              ↓
驗證 JSON 與數值範圍
              ↓
通知所有裝置 revision 183
              ↓
裝置取得變更資料
              ↓
建立新的樣式快照
              ↓
GPUI notify()
              ↓
下一幀呈現新介面
```

整個流程不需要：

- Cargo。
- Rust 編譯。
- Windows Installer。
- GitHub Actions。
- macOS。
- IPA 重簽。

前提是修改內容已經納入動態 UI 支援範圍。

## 11.3 建議的開發體驗目標

以下是設計目標，尚未實測。

| 操作 | 目標更新時間 |
|---|---:|
| Windows 顏色、間距 | 50–150 ms |
| 區網 iPhone 樣式更新 | 100–300 ms |
| Layout 結構更新 | 100–500 ms |
| 小型 SVG 更新 | 100–500 ms |
| 遠端 Tunnel 更新 | 視網路，約 0.3–2 秒 |
| 大型圖片或字型 | 視下載及解碼時間 |

最重要的是語法錯誤不能讓 App 消失。

如果 Agent 寫錯欄位，Dev Server 應該回報：

```text
layouts/composer.json
第 18 行

未知元件 "MicButon"
建議使用 "MicButton"

目前裝置維持 revision 182
```

保留最後一次成功的畫面，讓 Agent 修正後再次更新。

## 11.4 Windows 可以直接預覽手機 Layout

這會大幅減少對 macOS 的依賴。

目前 Windows 最小視窗寬度為 980px，建議增加獨立的開發預覽模式。

例如：

```text
Phone Compact     390 × 844
Phone Large       430 × 932
iPad Portrait     834 × 1194
iPad Split        600 × 900
Desktop          1440 × 900
```

所有預覽直接使用共用 GPUI 元件，並允許模擬：

- Safe Area。
- 鍵盤遮蔽。
- 橫向與直向。
- 深色模式。
- 字體放大。
- 不同內容長度。

這能在 Windows 驗證大部分排版。

UIKit 輸入、觸控手感、Metal 效能、實際記憶體和生命週期仍然需要 iPhone 或 iPad。

---

# 12. Production OTA Update

正式 OTA 可以與開發 Hot Reload 共用相同的 UI Runtime 和 Bundle 格式。

兩者的差別主要是信任來源及更新策略。

| 項目 | Development | Production |
|---|---|---|
| 更新來源 | 開發電腦 | 受信任 HTTPS 站台 |
| 通知 | WebSocket | 啟動、恢復前景、手動檢查 |
| 驗證 | 已配對開發連線＋Schema | 數位簽名＋完整性＋相容性 |
| 套用 | 即時 | 安全時機 |
| 失敗 | 保留上個版本 | 自動 Rollback |
| 除錯 | 詳細錯誤 | 精簡診斷 |
| 正式版開發端口 | 關閉 | 不提供 |

## 12.1 Bundle 結構

```text
ui-bundle/
├── manifest.json
├── manifest.sig
├── tokens/
├── layouts/
├── components/
├── locales/
├── icons/
├── images/
└── fonts/
```

Manifest 概念：

```json
{
  "schemaVersion": 1,
  "bundleVersion": "1.8.3",
  "revision": 183,
  "runtime": {
    "min": "0.6.0",
    "maxExclusive": "0.8.0"
  },
  "requiredCapabilities": [
    "composer.v2",
    "settings.toggle",
    "navigation.stack"
  ],
  "files": [
    {
      "path": "layouts/composer.json",
      "sha256": "<完整 SHA-256>",
      "size": 1820
    }
  ]
}
```

版本要分開管理：

- **App Runtime Version**：已安裝的原生能力。
- **UI Bundle Version**：畫面與資源版本。
- **Schema Version**：資料格式。
- **Capabilities**：實際可用元件與操作。

Windows 和 iOS 不一定同時安裝最新版 Runtime，因此不能只依賴 App 版本字串。

## 12.2 增量更新

我建議採用以內容雜湊為識別的檔案儲存方式。

```text
objects/
├── 1a82f...
├── 79bd2...
└── f723c...
```

如果此次只修改：

- `colors.json`
- `composer.json`
- `send.svg`

App 就只下載這三個新內容。

沒有改變的字型、圖片、圖示全部保留。

初期不需要二進位差分演算法，也不需要每次重新下載整個 ZIP。

這同時降低頻寬、下載等待與 SSD 寫入。

## 12.3 簽名與完整性

推薦使用成熟的 Ed25519 實作搭配 SHA-256。

```text
發布端
    │
    ├── 每個檔案 SHA-256
    ├── 建立 Manifest
    └── 數位簽名
              │
              ▼
App 內建受信任公鑰
    │
    ├── 驗證 Manifest 簽名
    ├── 檢查版本與相容性
    ├── 下載必要檔案
    └── 驗證檔案內容
```

另外需要：

- 防止降版及重播舊版更新。
- 支援金鑰輪替。
- 檔案與解碼資源上限。
- 禁止任意路徑及外部資源引用。
- 正式簽名金鑰與開發環境隔離。
- 禁止 Bundle 直接存取 App Token。

可以參考 [The Update Framework 的更新安全設計](https://theupdateframework.io/docs/security/)。

## 12.4 Atomic Update 與 Rollback

```text
App Data/
├── objects/
├── manifests/
│   ├── 181.json
│   ├── 182.json
│   └── 183.json
├── active.json
└── pending.json
```

更新流程：

1. 下載新版 Manifest。
2. 驗證簽名及相容性。
3. 下載缺少的檔案。
4. 在背景完成解析與驗證。
5. 建立候選 UI。
6. 原子切換作用中的版本指標。
7. 下一次成功渲染及啟動後確認版本。
8. 清理不再被引用的舊資源。

如果 App 在下載期間關閉，舊版仍然可用。

如果新版造成解析失敗、必要元件缺失或連續啟動失敗，就回到本機上次成功的 Bundle。

App 本身永遠保留一份內建的最低可用介面。

本機失敗復原與遠端版本防降級需要分開處理，避免正常 Rollback 破壞更新安全性。

---

# 13. iOS 側載的實際限制

即使完全不考慮 App Store，iOS 仍有作業系統層級的限制。

Apple 官方文件說明了 [強制程式碼簽名](https://support.apple.com/guide/security/sec7c917bf14/web) 和 [Runtime 沙盒及可執行記憶體限制](https://support.apple.com/guide/security/sec15bfe098e/web)。

| 更新內容 | 是否需要新 IPA |
|---|---|
| 顏色、間距、圓角 | 不需要 |
| 已支援的字型樣式與大小 | 不需要 |
| App 內動態載入的字型資源 | 通常不需要 |
| SVG、圖片、介面圖示 | 不需要 |
| 介面文字、翻譯 | 不需要 |
| 動畫時間、曲線參數 | 不需要 |
| 既有元件重新排列 | 不需要 |
| 新增既有元件組成的頁面 | 不需要 |
| 重新綁定允許的既有 Action | 不需要 |
| 新增 Rust 元件類型 | 需要 |
| 新增原生業務邏輯 | 需要 |
| 修改 GPUI backend | 需要 |
| 新增 UIKit API 整合 | 需要 |
| 新增原生權限或 Entitlement | 需要 |
| 更換 App 主圖示及簽名包內資源 | 通常需要 |
| 更新 Rust 網路或渲染引擎 | 需要 |

### JIT 與直譯器

一般側載 App 不應假設具備任意 JIT 權限。

Rust 原生動態函式庫、下載後直接執行的新 Mach-O 程式碼，都受到 Code Signing 約束。

內建的 Lua、Rhai、QuickJS 或 WASM Interpreter 可以採用直譯方式處理資料與指令，不必依賴 JIT，但仍要負擔 Runtime 維護和執行安全成本。

目前推薦的 JSON 架構完全不需要這些機制。

### 側載簽名到期

這也是需要提早考慮的事情。

Apple 的免費 Personal Team provisioning profile 有 **7 天有效期限**。[Apple 官方帳號說明](https://developer.apple.com/help/account/basics/about-your-developer-account/)

也就是說，即使 UI 可以永久 OTA 更新，免費簽名仍然需要定期更新。

可以考慮 Windows 上的 [AltServer](https://faq.altstore.io/altstore-classic/altserver) 協助刷新，或者使用符合裝置註冊及簽名條件的 Apple Developer Program 部署方式。

UI OTA 無法延長 Apple 的原生簽名有效期限。

### 背景更新

iOS App 進入背景後可能被系統暫停，不能保證 WebSocket 永遠在線。[Apple UIKit 背景生命週期](https://developer.apple.com/documentation/uikit/preparing-your-ui-to-run-in-the-background)

因此開發模式應採用：

- 前景時即時更新。
- 恢復前景後比較最新 revision。
- 斷線期間錯過的版本直接同步至最新相容版本。

區網開發也需要處理 [iOS Local Network Privacy](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)，並提供正確的連線用途說明。

---

# 14. iOS 建置與部署最佳化

## 14.1 拆開三種等待時間

目前最大的問題是 GitHub Actions 排隊，這和編譯快取是兩個不同問題。

| 階段 | 現況／估計 | 可以改善的方式 |
|---|---|---|
| CI 排隊 | 你提供的 10–15 分鐘 | 減少觸發、固定 Mac Runner |
| Rust 與原生建置 | 尚未實測 | 依賴快取、模組拆分、Profile |
| 打包與簽名 | 尚未實測 | 自動簽名、重用 Runtime |
| 傳送與安裝 | 尚未實測 | 側載工具、部署自動化 |
| UI Bundle 更新 | 目標毫秒至數秒 | 完全繞過原生建置流程 |

即使成功把編譯時間縮短至 30 秒，排隊仍可能需要 15 分鐘。

所以最重要的最佳化其實是**讓更多修改完全不觸發 CI**。

## 14.2 建議 GitHub Actions 分成兩條流程

```text
UI 修改
    ↓
Windows / Linux
    ↓
Schema 驗證
    ↓
Bundle 產生與簽名
    ↓
發布靜態資源
```

```text
Rust / GPUI / UIKit 修改
    ↓
macOS Runner
    ↓
Rust iOS Build
    ↓
產生 .app
    ↓
Code Signing
    ↓
IPA
    ↓
側載
```

日常開發的 UI 更新直接走本機 Dev Server，甚至不需要上面第一條 Actions。

## 14.3 Cargo 與 Apple 快取

建議分開保存：

- Cargo Registry。
- Cargo Git dependencies。
- 可重用的 Rust 依賴產物。
- Apple 建置中間產物。
- 必要的 Swift／Objective-C 編譯快取。
- 可重用的 Metal Shader 產物。

快取識別至少需要包含：

```text
Runner architecture
Rust toolchain
Cargo.lock
Apple SDK
Xcode version
Target triple
Build profile
Rust flags
GPUI revision
```

實機與模擬器也必須分開。

```text
aarch64-apple-ios
aarch64-apple-ios-sim
```

官方 [Rust iOS Target 文件](https://doc.rust-lang.org/rustc/platform-support/apple-ios.html) 說明了 SDK 和工具鏈需求；GPUI 0.3.0 的 Apple build script 也會區分 `iphoneos` 和 `iphonesimulator` 編譯 Metal Shader。

快取可以參考 [GitHub Actions Dependency Caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)。

### Incremental Compilation

你的 [Cargo.toml](file:///C:/Users/tav/projects/tavcode/native/desktop/Cargo.toml) 目前已經設定：

```toml
[profile.dev]
debug = false
incremental = false

[profile.release]
debug = false
incremental = false
strip = "symbols"
lto = "thin"
codegen-units = 1
```

另有：

```toml
[profile.lab]
inherits = "release"
lto = false
codegen-units = 16
opt-level = 1
```

這個 `lab` Profile 已經很適合快速視覺開發。

我會優先沿用它，維持你現有的低磁碟寫入政策。

GitHub Hosted Runner 本身是短生命週期環境，保存龐大的 Incremental Cache 有時反而會增加壓縮、傳輸與解壓時間。應先以依賴產物快取為主。

## 14.4 Self-hosted Runner

| 方案 | 排隊 | 快取 | 維護 | 適合程度 |
|---|---|---|---|---|
| GitHub Hosted macOS | 不固定 | 需要還原 | 低 | 初期 |
| 自有 Mac mini | 通常很低 | 可持續保存 | 中 | 長期最佳 |
| 租用固定遠端 Mac | 通常較低 | 可持續保存 | 中 | 原生開發頻繁時 |
| 共享遠端 macOS CI | 視服務而定 | 視服務而定 | 低 | 過渡方案 |

目前我不建議為了這項移植立刻購買 Mac。

先完成 UI Runtime 的分離，觀察實際上每週需要幾次原生 iOS 編譯。如果仍然頻繁遇到原生功能修改，固定 Mac Runner 才更有價值。

需要注意 Self-hosted Runner 的簽名憑證與工作流程隔離，尤其公開 repository 不應讓未受信任 PR 直接使用簽名機器。[GitHub 官方建議](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners)

## 14.5 IPA 自動化

可以將下列工作放在同一條受信任的 macOS Workflow：

- 編譯 Rust。
- 建立或組合 iOS App Bundle。
- 匯入憑證至臨時 Keychain。
- 套用 Provisioning Profile。
- Code Signing。
- 驗證簽名及 Entitlements。
- 產生 IPA。
- 上傳受控 Artifact。

[GitHub 已有 Apple 憑證與簽名流程文件](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications)。

實際裝置安裝則依你採用的側載工具決定。GitHub Hosted Runner 無法直接存取你 Windows 旁邊的 iPhone，因此最後一段需要本機側載服務接手。

---

# 15. SSD 寫入量最佳化

我特別檢查了目前 tavcode 的 Windows 打包流程。

- [build.ps1:6](file:///C:/Users/tav/projects/tavcode/native/desktop/scripts/build.ps1#L6) 建置 Release 桌面程式。
- [package.ps1:76](file:///C:/Users/tav/projects/tavcode/native/desktop/scripts/package.ps1#L76) 處理桌面、Daemon、Web Dist。
- [installer.ps1:14](file:///C:/Users/tav/projects/tavcode/native/desktop/scripts/installer.ps1#L14) 另外建置 `tavcode-setup` 並封裝安裝程式。

目前還有幾個資源會直接影響 Rust 重編譯。

### SVG

[build.rs:5](file:///C:/Users/tav/projects/tavcode/native/desktop/build.rs#L5) 監控整個 `assets/icons`，產生 `icon_table.rs`，使用 `include_bytes!` 嵌入。

### 品牌圖示

[icons.rs:74](file:///C:/Users/tav/projects/tavcode/native/desktop/src/icons.rs#L74) 直接引用：

```rust
include_bytes!("../../../apps/web/src/marks/...")
```

### 字型

[theme.rs:39](file:///C:/Users/tav/projects/tavcode/native/desktop/src/theme.rs#L39) 直接內嵌五份字型。

我查看了現有檔案大小，合計約 **35.8 MB**。

建議將資源拆成：

```text
Runtime
├── 最低可用內建資源
└── UI Bundle Loader

UI Bundle
├── 動態 SVG
├── 動態圖片
├── 動態字型
└── 樣式與排版
```

開發時優先從外部檔案載入，正式版仍保留必要的離線備援資源。

這樣修改一個 SVG，就不需要重新觸發 Rust 編譯與連結。

### 預期改善

| 修改內容 | 現行流程 | 推薦流程 |
|---|---|---|
| 圓角 | Rust 編譯 | 更新 JSON |
| Padding | Rust 編譯 | 更新 JSON |
| 按鈕排列 | Rust 編譯 | 更新 Layout |
| SVG | Rust 編譯 | 更新資源 |
| 動畫時間 | Rust 編譯 | 更新 Motion |
| 新設定頁 | Rust 編譯 | 既有元件可直接組合 |
| 新增原生功能 | Rust 編譯 | Rust 編譯 |
| Windows 正式發行 | Installer | Installer |

真正能降低 SSD 寫入量的是減少進入編譯器及安裝包建置流程的次數。

建議繼續沿用現有 mbx 管理方式，不建立額外 Target 副本。

---

# 16. 效能及資源占用

## 16.1 這套架構不需要 WebView

推薦方案的執行方式：

```text
JSON
 ↓
反序列化
 ↓
Rust Layout / Style 結構
 ↓
GPUI Element
 ↓
Metal / D3D11
```

不需要：

- DOM。
- CSS Engine。
- JavaScript VM。
- 瀏覽器 Renderer Process。
- HTML Layout Engine。
- Rust 與 JavaScript 雙向橋接。

| 方案 | 額外執行環境 | 主要成本 |
|---|---|---|
| 純 Rust GPUI | 無 | 元件與 GPU |
| GPUI + Style JSON | 極少 | 樣式資料 |
| GPUI + Layout Schema | 少量 | Layout 描述與映射 |
| GPUI + Lua | 腳本 VM | GC、執行與跨語言呼叫 |
| GPUI + QuickJS | JS VM | GC、物件與橋接 |
| GPUI + WASM | Interpreter | 記憶體及 Host API |
| WebView | 瀏覽器引擎 | DOM、JS、渲染及程序 |

## 16.2 動態 UI 應該只在更新時解析

這是非常重要的實作原則。

避免每一幀：

```text
讀檔 → JSON 解析 → 字串查找 → 動態解譯 → Render
```

應該在收到新版時執行一次：

```text
Download
    ↓
Validate
    ↓
Deserialize
    ↓
Resolve Tokens / Actions / Assets
    ↓
建立不可變 UI Snapshot
```

平常 Render 只需要讀取已經解析好的 Rust 型別。

例如：

```rust
struct UiSnapshot {
    tokens: ResolvedTokens,
    layouts: LayoutRegistry,
    assets: AssetRegistry,
}
```

用 `Arc<UiSnapshot>` 或 GPUI Global 保存當前版本。

這樣即使收到非常頻繁的 Agent 串流訊息，也不需要反覆處理 JSON。

## 16.3 建議效能目標

以下是未來驗收預算，不是本次測量結果。

| 指標 | 建議目標 |
|---|---:|
| 靜態 UI 閒置 | 不持續要求重繪 |
| 動態 UI 額外常駐記憶體 | 先以低於 5 MB 為目標，不含圖片字型 |
| 一般樣式切換 | 不造成可感知停頓 |
| 60Hz 畫面時間 | 16.67ms 內 |
| 120Hz 畫面時間 | 8.33ms 內 |
| 背景 App | 停止非必要動畫及工作 |
| 已載入資源 | 設定容量上限與淘汰策略 |

目前 tavcode 更值得優先關注的資源風險，其實是長對話、大型圖片與附件。

例如 [attachments.rs:88](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/attachments.rs#L88) 目前會將檔案讀成完整的記憶體資料，而附件上限是 100 MB。即使 HTTP 傳輸分段，手機也可能先負擔完整檔案記憶體。

手機版需要支援直接從檔案串流上傳。

另外 [ui/mod.rs:745](file:///C:/Users/tav/projects/tavcode/native/desktop/src/ui/mod.rs#L745) 目前使用無上限 UI 訊息佇列，批次套用串流事件後再等待 24ms。移植時應確認大量輸出不會造成積壓與前景執行緒阻塞。

---

# 17. PWA 能否完全淘汰？

要先區分你想淘汰的兩種用途。

## 手機 App

我認為最終有機會完全取代。

前提是原生版完成：

- QR Code 配對。
- 多裝置授權。
- 主機離線切換。
- 對話快取。
- 中文輸入。
- 附件及相機。
- 語音錄製。
- 通知。
- 快速滑動及長對話。
- 背景恢復與資料同步。
- UI OTA。

## 瀏覽器存取

如果仍希望從任意一台沒有安裝 tavcode 的電腦或手機直接開網址登入，淘汰 PWA 會失去這項能力。

而且目前 Windows 包裝流程依賴 `apps/web/dist`，部分圖示也直接來自 `apps/web/src/marks`。

所以移除 PWA 還需要修改：

- `native/desktop/scripts/package.ps1`
- `native/desktop/scripts/installer.ps1`
- `native/desktop/src/icons.rs`
- `native/desktop/src/daemon.rs`
- Daemon 靜態資源服務
- `DEVICES.md`
- Windows 相關啟動及開啟網頁入口

### 未來另一個選項：GPUI Web

GPUI 現在也有官方 WebAssembly backend，可使用 WebGPU 或 WebGL2。[GPUI Web 文件](https://github.com/zed-industries/gpui/blob/main/docs/src/platforms/web.md)

長期可以研究：

```text
             Rust Client UI
                    │
       ┌────────────┼────────────┐
       │            │            │
    Windows        iOS          Web
     D3D11         Metal       WASM
```

這才是真正有機會統一全部前端技術棧的路線。

不過瀏覽器網路 API、WASM 體積、載入速度、文字輸入及現有 Tokio 依賴仍需要另外處理。

我會把它排在 iOS 穩定之後。

---

# 18. 建議實施順序與成本

下表是以一位熟悉 Rust／GPUI 的開發者估算的有效工程時間，包含基本驗證，未包含等待硬體、環境及上游修正的時間。

| 階段 | 工作 | 預估 |
|---|---|---:|
| A | 動態主題、間距、動畫、資源 | 3–6 天 |
| B | Windows Dev Server、檔案監控及即時更新 | 2–4 天 |
| C | Component Slots、Layout Schema、Action Registry | 5–10 天 |
| D | 抽離 Client Core、建立共用 UI 邊界 | 5–10 天 |
| E | iOS Shell、簽名與最小聊天原型 | 4–8 天 |
| F | 手機導覽、鍵盤、觸控、響應式介面 | 10–20 天 |
| G | OTA 簽名、快取、相容性與 Rollback | 4–8 天 |
| H | 附件、語音、通知及完整功能補齊 | 8–20 天 |
| I | 實機效能、穩定性及長期使用驗收 | 5–15 天 |

不需要等全部完成才能取得價值。

前三個階段就能改善目前 Windows 的日常開發效率。

我也會在 A、B 完成後，提前安排一次極小規模 iOS 可行性原型，優先排除 Metal、中文輸入及簽名方面的重大風險，再投入完整 UI 移植。

---

# 19. 最終建議

如果這是我負責決定 tavcode 下一階段的技術方向，我會選擇以下組合。

| 技術項目 | 最終選擇 |
|---|---|
| 原生 UI | GPUI 0.3.0 起步 |
| Windows | GPUI + D3D11 |
| iOS／iPadOS | GPUI + UIKit + Metal |
| 業務邏輯 | 共用 Rust Client Core |
| 狀態管理 | Rust + GPUI Entity |
| 動態樣式 | JSON Design Tokens |
| 動態排版 | JSON Schema + Rust Slots |
| 事件綁定 | Rust Action Enum |
| 開發更新 | File Watcher + WebSocket |
| 正式更新 | Signed UI Bundle |
| 資源管理 | Content Hash + 本機快取 |
| Windows Rust 更新 | GPUI Subsecond，選配 |
| iOS 編譯 | GitHub Actions macOS |
| 腳本引擎 | 暫不採用 |
| WebView | 不採用 |
| PWA | 保留至原生版達到功能完整性 |

**最值得先做的是動態 UI，接著才是全面移植 iOS。**

即使最後發現官方 GPUI iOS backend 仍有某些無法接受的限制，動態樣式、資源更新、元件排列、共用 Client Core 依然能持續改善目前的 Windows 版本。

而當這些基礎完成後，你理想中的日常開發流程就能成立：

> Agent 修改 UI，儲存檔案，Windows 和 iPhone 同時更新。只有新增原生能力、修改底層邏輯或更新 GPUI 時，才重新編譯及安裝。

這是目前兼顧原生效能、開發速度、SSD 寫入量和長期維護成本，最適合 tavcode 的方案。