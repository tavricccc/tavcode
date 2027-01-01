請幫我設定 Cloudflare Tunnel，讓手機和其他電腦在外面也連得到這台電腦上的 tavcode。

## 什麼時候才問我
- 只有兩種情況找我：需要我本人註冊、登入或在瀏覽器授權；或帳號裡已有網域，要問我用不用。
- 其他都自己決定並直接做完，包括名稱、安裝方式、重試和排除錯誤，不用先徵求同意。完成後再一次說明。
- 需要我動手時，一次只說一件事，給我網址和要按的地方。

## 這台電腦的 tavcode
- 本機網址：{{ADDRESS}}
- 裝置 ID：{{DEVICE}}
- 先讀 `GET /api/health`，確認 `environmentId` 和上面的裝置 ID 相同。不同或連不上時，找出 tavcode 背景服務實際監聽的埠號，後面都改用它。
- 從這台電腦直接呼叫這些 API 不需要登入。

## 先檢查
1. 讀 `GET /api/settings`，看 `tunnel`、`tunnelHostname`、`hasTunnelToken` 和 `remoteAuthEnabled`。已經設定過的話，先照「確認」測一次：正常就直接回報，壞掉就只修那一段，不要重建。
2. `remoteAuthEnabled` 如果是 `false`，先用 `PATCH /api/settings` 改成 `true`，否則任何知道網址的人都能操作這台電腦。

## 共同步驟
1. 安裝 `cloudflared`（Windows 用 `winget install --id Cloudflare.cloudflared`，macOS 用 `brew install cloudflared`，Linux 照官方文件）。已經有就跳過。
2. 安裝 Cloudflare CLI：`npm install -g cf`，需要 Node.js 22.19 以上。已經有就跳過。用 `cf cli search "<要做的事>"` 找指令，再看該指令的 `--help`，不要猜參數。
3. 執行 `cf auth whoami`。還沒登入就執行 `cf auth login`，請我在瀏覽器完成。沒有帳號的話，先帶我到 https://dash.cloudflare.com/sign-up 免費註冊。
4. 用 `cf tunnels create` 建立 Tunnel，名稱用 `tavcode-<電腦名稱>`，`--config-source` 設為 `cloudflare`。每台電腦用自己的 Tunnel，不要共用。
5. 用 `cf zones list` 看帳號裡有沒有啟用中的網域。有的話，問我要用哪一個，或是不用網域；選了網域就走「用網域」。沒有網域或我不想用，就直接走「用 workers.dev」，不要請我去買網域。

## 用網域
1. 選一個還沒有 DNS 紀錄的子網域，例如 `tavcode-<電腦名稱>.<網域>`。
2. 用 `cf tunnels config update` 設定 ingress：該子網域指向上面的本機網址，最後一條是 `http_status:404`。
3. 用 `cf dns records create` 新增已開啟 Proxy 的 CNAME，從該子網域指向 `<Tunnel ID>.cfargotunnel.com`。

## 用 workers.dev
用一個小 Worker 把 `workers.dev` 網址轉到 Tunnel，走 Workers VPC，免費也不需要網域。
1. 建立 VPC Service，只通往 tavcode 的埠號：`cf workers-vpc services create --name tavcode-<電腦名稱> --type http --host-ipv4 127.0.0.1 --host-network-tunnel-id <Tunnel ID> --http-port <埠號>`，記下回傳的 `service_id`。
2. 在新的暫存資料夾建立這三個檔案：
   - `.cloudflare/output/v1/config.json`
     ```json
     {"producer":{"name":"cf","version":"1.1.0"},"buildContext":{"isPreview":false}}
     ```
   - `.cloudflare/output/v1/workers/default/worker.config.json`
     ```json
     {"name":"tavcode-<電腦名稱>","compatibilityDate":"2026-12-31","env":{"TAVCODE":{"type":"vpc-service","id":"<service_id>"}},"manifest":{"type":"partial","mainModule":"index.js","modules":{}}}
     ```
   - `.cloudflare/output/v1/workers/default/bundle/index.js`
     ```js
     export default {
       async fetch(request, env) {
         const url = new URL(request.url);
         const host = url.host;
         url.protocol = "http:";
         const forwarded = new Request(url, request);
         // tavcode trusts requests that look local, so these must always look remote.
         forwarded.headers.set("X-Forwarded-Host", host);
         return env.TAVCODE.fetch(forwarded);
       },
     };
     ```
3. 在該資料夾執行 `cf deploy --prebuilt`，輸出的 `*.workers.dev` 就是主機名稱。帳號還沒有 workers.dev 子網域時，自己取一個沒人用的名稱。
4. 部署完刪掉這個暫存資料夾。

## 啟動
用 `cf tunnels token get` 取得 Token，在同一個指令裡直接存進 tavcode：`PATCH /api/settings`，內容是 `{"tunnelEnabled": true, "tunnelHostname": "<主機名稱，不含 https://>", "tunnelToken": "<Token>"}`。接著呼叫 `POST /api/tunnel/restart`。tavcode 會自己執行 `cloudflared`，不要另外安裝成系統服務。

## 確認
- `POST /api/tunnel/restart` 回傳 `running: true`。
- `https://<主機名稱>/api/health` 的 `environmentId` 和裝置 ID 相同。剛建立時可能要等一兩分鐘，期間出現錯誤就重試。
- `https://<主機名稱>/api/bootstrap` 不帶登入資訊時必須回傳 401。如果讀得到內容，立刻用 `PATCH /api/settings` 把 `tunnelEnabled` 設為 `false`，再找出原因。

## 限制
- 不要在對話、檔案或指令輸出裡顯示 Token。
- 不要修改或刪除我原有的 Tunnel、Worker、DNS 紀錄和網域設定。名稱有衝突就換一個。
- 不要使用 `trycloudflare.com` 臨時網址，它每次重啟都會變，已配對的裝置會斷線。
- 不要購買任何東西或升級付費方案。

完成後告訴我網址，並請我到「設定 → 裝置與連線」產生配對碼，用手機掃描。
