use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn native_update_checker_rejects_electron_assets_and_verifies_local_mock_feed() {
    use tavcode_desktop::system::{
        ReleaseAssetInfo, ReleaseMetadata, check_native_release_feed,
        download_update_asset_to_file, evaluate_native_release,
    };

    // 1. Release with ONLY Electron installer must be rejected (never misinstalled)
    let electron_only = ReleaseMetadata {
        tag_name: "v0.9.0".to_string(),
        assets: vec![ReleaseAssetInfo {
            name: "tavcode-Setup-0.9.0.exe".to_string(),
            browser_download_url: "http://127.0.0.1:1/electron.exe".to_string(),
            size: 90_000_000,
            digest: None,
        }],
    };
    let res = evaluate_native_release("0.2.0", &electron_only, "windows", "x86_64");
    assert_eq!(res.stage, "disabled");
    assert!(res.message.contains("Electron"));

    // A dual release must offer only the native installer to the GPUI app.
    let mut mixed = electron_only.clone();
    mixed.tag_name = "v0.3.0".into();
    mixed.assets.push(ReleaseAssetInfo {
        name: "tavcode-native-win-x64-0.3.0.exe".into(),
        browser_download_url: "https://example.org/native.exe".into(),
        size: 49_000_000,
        digest: None,
    });
    let update = evaluate_native_release("0.2.0", &mixed, "windows", "x86_64");
    assert_eq!(update.stage, "available");
    assert_eq!(update.asset_name.as_deref(), Some("tavcode-native-win-x64-0.3.0.exe"));
    assert_eq!(evaluate_native_release("0.3.0", &mixed, "windows", "x86_64").stage, "current");

    // 2. Local mock release server serving a matching native asset + downloadable payload
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());
    let base_bg = base.clone();

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("");
            if first.starts_with("GET /releases/latest") {
                let body = json!({
                    "tag_name": "v0.3.0",
                    "assets": [{
                        "name": "tavcode-native-win-x64.zip",
                        "browser_download_url": format!("{base_bg}/download/tavcode-native-win-x64.zip"),
                        "size": 16
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            } else if first.starts_with("GET /download/tavcode-native-win-x64.zip") {
                let payload = b"MOCK_NATIVE_ZIP!";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.write_all(payload).await;
            }
        }
    });

    let feed_res = check_native_release_feed(&format!("{base}/releases/latest"), "0.2.0").await;
    assert_eq!(feed_res.stage, "available");
    assert_eq!(feed_res.next_version.as_deref(), Some("0.3.0"));
    let dl_url = feed_res.download_url.expect("native asset download url");

    let tmp_file = std::env::temp_dir().join(format!("tavcode_mock_upd_{}.zip", std::process::id()));
    let nbytes = download_update_asset_to_file(&dl_url, &tmp_file).await.unwrap();
    assert_eq!(nbytes, 16);
    assert_eq!(std::fs::read(&tmp_file).unwrap(), b"MOCK_NATIVE_ZIP!");
    let _ = std::fs::remove_file(&tmp_file);
}
