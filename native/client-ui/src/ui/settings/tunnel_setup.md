請幫我設定 Cloudflare Tunnel，讓手機和其他電腦在外面也連得到這台電腦上的 tavcode。能做的都由你做，只有註冊、登入、付款和選網域交給我。每次要我動手時，一次只說一件事，給我網址和要按的地方。

## 這台電腦的 tavcode
- 本機網址：{{ADDRESS}}
- 裝置 ID：{{DEVICE}}
- 先讀 `GET /api/health`，確認 `environmentId` 和上面的裝置 ID 相同。不同或連不上時，找出 tavcode 背景服務實際監聽的埠號，後面都改用它。
- 從這台電腦直接呼叫這些 API 不需要登入。

## 先檢查
1. 讀 `GET /api/settings`，看 `tunnel`、`tunnelHostname`、`hasTunnelToken` 和 `remoteAuthEnabled`。已經設定過的話，先找出哪裡壞掉，只修那一段，不要重建。
2. `remoteAuthEnabled` 必須是 `true`。如果是 `false`，先停下來告訴我：這時開放 Tunnel，任何知道網址的人都能操作這台電腦。我同意後再改成 `true`。

## 步驟
1. 安裝 `cloudflared`（Windows 用 `winget install --id Cloudflare.cloudflared`，macOS 用 `brew install cloudflared`，Linux 照官方文件）。已經有就跳過。
2. 安裝 Cloudflare CLI：`npm install -g cf`，需要 Node.js 22.19 以上。已經有就跳過。用 `cf cli search "<要做的事>"` 找指令，再看該指令的 `--help`，不要猜參數。
3. 執行 `cf auth whoami`。還沒登入就執行 `cf auth login`，請我在瀏覽器完成；沒有帳號的話，先帶我到 https://dash.cloudflare.com/sign-up 免費註冊。
4. 用 `cf zones list` 找可用的網域。
   - 只有一個就用它，有多個就問我。
   - 一個都沒有時，告訴我固定網址需要一個放在 Cloudflare 的網域，讓我選擇把現有網域移過去，或自己買一個。購買一定由我操作。不要改用 `trycloudflare.com` 臨時網址，它每次重啟都會變，已配對的裝置會斷線。
5. 選一個還沒有 DNS 紀錄的子網域，例如 `tavcode-<電腦名稱>.<網域>`。用 `cf tunnels create` 建立 Tunnel，`--config-source` 設為 `cloudflare`。每台電腦用自己的 Tunnel，不要共用。
6. 用 `cf tunnels config update` 設定 ingress：該子網域指向上面的本機網址，最後一條是 `http_status:404`。
7. 用 `cf dns records create` 新增已開啟 Proxy 的 CNAME，從該子網域指向 `<Tunnel ID>.cfargotunnel.com`。
8. 用 `cf tunnels token get` 取得 Token，在同一個指令裡直接存進 tavcode：`PATCH /api/settings`，內容是 `{"tunnelEnabled": true, "tunnelHostname": "<子網域>", "tunnelToken": "<Token>"}`。接著呼叫 `POST /api/tunnel/restart`。tavcode 會自己執行 `cloudflared`，不要另外安裝成系統服務。

## 確認
- `POST /api/tunnel/restart` 回傳 `running: true`。
- `https://<子網域>/api/health` 的 `environmentId` 和裝置 ID 相同。DNS 剛建立時可能要等一兩分鐘。
- `https://<子網域>/api/bootstrap` 不帶登入資訊時必須回傳 401。如果讀得到內容，立刻用 `PATCH /api/settings` 把 `tunnelEnabled` 設為 `false`，再告訴我。

## 限制
- 不要在對話、檔案或指令輸出裡顯示 Token。
- 不要修改或刪除我原有的 Tunnel、DNS 紀錄和網域設定。名稱有衝突就換一個。

完成後告訴我網址，並請我到「設定 → 裝置與連線」產生配對碼，用手機掃描。
