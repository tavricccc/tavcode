//! `tavcode-ui`: check, preview, sign and pack interface bundles.

use clap::{Parser, Subcommand};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tavcode_ui_bundle::dev::{DevEvent, DevServer, DevTarget, ServerOptions};
use tavcode_ui_bundle::{
    BundleFiles, Diagnostic, ReleaseKey, RuntimeInfo, UiConfig, UiError, UiRuntime, UiSnapshot, UiSource, assemble,
    pack, release_keys, schemas, sign,
};

#[derive(Parser)]
#[command(name = "tavcode-ui", version, about = "檢查、預覽、簽章與打包 tavcode 的動態介面")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 監看 bundle 資料夾，存檔後立即更新連線中的裝置
    Dev {
        /// bundle 資料夾，預設是 native/ui-bundle/bundle
        dir: Option<PathBuf>,
        /// 監聽位址。要給手機連線時指定區網位址，例如 192.168.1.10:4390
        #[arg(long, default_value = "127.0.0.1:4390")]
        listen: SocketAddr,
        /// 固定的配對碼。未指定時，非本機位址每次啟動都會產生新的
        #[arg(long)]
        pairing_code: Option<String>,
    },
    /// 檢查 bundle
    Validate { dir: Option<PathBuf> },
    /// 內容有變時把 revision 加一，並寫入版本號
    Stamp {
        dir: Option<PathBuf>,
        /// 介面版本，與桌面版相同
        #[arg(long)]
        version: semver::Version,
    },
    /// 輸出 JSON Schema
    Schema {
        #[arg(long, default_value = "schema")]
        out: PathBuf,
        /// 只檢查 out 裡的檔案是否最新
        #[arg(long)]
        check: bool,
    },
    /// 產生簽章金鑰，私鑰寫入檔案，只顯示公鑰
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// 只簽章，結果寫到 bundle 資料夾旁的 bundle.signed.json，供沒有私鑰的電腦打包
    Sign {
        dir: Option<PathBuf>,
        #[arg(long)]
        key: PathBuf,
    },
    /// 核對 bundle.signed.json，輸出和 pack 相同的檔案，不需要私鑰
    Assemble {
        dir: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// 簽章並輸出可放上靜態網站的檔案
    Pack {
        dir: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        /// 私鑰檔案。輪替金鑰時可重複指定
        #[arg(long)]
        key: Vec<PathBuf>,
        /// 從環境變數讀取私鑰，多把以空白分隔
        #[arg(long)]
        key_env: Option<String>,
    },
    /// 模擬一台裝置連上開發伺服器，並顯示收到的更新
    Watch {
        #[arg(default_value = "ws://127.0.0.1:4390")]
        url: String,
        #[arg(long)]
        pairing_code: Option<String>,
    },
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Dev { dir, listen, pairing_code } => dev(dir, ServerOptions { address: listen, pairing_code }),
        Command::Validate { dir } => validate(dir),
        Command::Stamp { dir, version } => stamp(dir, version),
        Command::Schema { out, check } => schema(&out, check),
        Command::Keygen { out } => keygen(&out),
        Command::Sign { dir, key } => sign_bundle(dir, &key),
        Command::Assemble { dir, out } => assemble_bundle(dir, &out),
        Command::Pack { dir, out, key, key_env } => pack_bundle(dir, &out, &key, key_env.as_deref()),
        Command::Watch { url, pairing_code } => watch(url, pairing_code),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn bundle_dir(dir: Option<PathBuf>) -> Result<PathBuf, UiError> {
    let known = [PathBuf::from("native/ui-bundle/bundle"), PathBuf::from("bundle")];
    dir.or_else(|| known.into_iter().find(|d| d.join("bundle.json").is_file()))
        .ok_or_else(|| UiError::Config("找不到 bundle 資料夾，請指定路徑".into()))
}

/// The content each revision stands for, next to the bundle folder.
fn stamp_file(dir: &Path) -> PathBuf {
    dir.with_extension("lock")
}

fn stamp(dir: Option<PathBuf>, version: semver::Version) -> Result<(), UiError> {
    let dir = bundle_dir(dir)?;
    let files = BundleFiles::read_dir(&dir)?;
    UiSnapshot::from_files(&files)?;
    let content = files.content_hash();
    let lock = stamp_file(&dir);
    if files.meta.bundle_version == version && std::fs::read_to_string(&lock).is_ok_and(|old| old.trim() == content) {
        println!("介面沒有變動：{version} revision {}", files.meta.revision);
        return Ok(());
    }
    let path = dir.join("bundle.json");
    let mut meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?).expect("read_dir checked it");
    let revision = files.meta.revision + 1;
    meta["bundleVersion"] = version.to_string().into();
    meta["revision"] = revision.into();
    std::fs::write(&path, format!("{meta:#}\n"))?;
    std::fs::write(&lock, format!("{content}\n"))?;
    println!("介面已更新為 {version} revision {revision}，請一併提交 bundle.json 與 bundle.lock");
    Ok(())
}

fn validate(dir: Option<PathBuf>) -> Result<(), UiError> {
    let dir = bundle_dir(dir)?;
    let files = BundleFiles::read_dir(&dir)?;
    let snapshot = UiSnapshot::from_files(&files)?;
    // Devices refuse other content under a revision they already have.
    if let Ok(stamped) = std::fs::read_to_string(stamp_file(&dir))
        && stamped.trim() != files.content_hash()
    {
        return Err(UiError::Config("內容已變動但 revision 沒有增加，請執行 tavcode-ui stamp".into()));
    }
    println!("沒有問題：{} revision {}，{} 個頁面", snapshot.version, snapshot.revision, snapshot.pages.len());
    Ok(())
}

fn schema(out: &Path, check: bool) -> Result<(), UiError> {
    let mut stale = Vec::new();
    std::fs::create_dir_all(out)?;
    for (name, schema) in schemas() {
        let path = out.join(format!("{name}.schema.json"));
        let text = format!("{schema:#}\n");
        if check && std::fs::read_to_string(&path).ok().as_ref() != Some(&text) {
            stale.push(path.display().to_string());
        } else if !check {
            std::fs::write(path, text)?;
        }
    }
    if !stale.is_empty() {
        return Err(UiError::Config(format!("以下 schema 已過期，請執行 tavcode-ui schema：{}", stale.join("、"))));
    }
    Ok(())
}

fn keygen(out: &Path) -> Result<(), UiError> {
    let key = ReleaseKey::generate()?;
    let mut options = std::fs::OpenOptions::new();
    // An existing key is never overwritten.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(out)?, "{}", key.to_secret_hex())?;
    println!("私鑰已寫入 {}，不要放進版控", out.display());
    println!("公鑰：{}", key.public().to_hex());
    println!("把公鑰加進 native/ui-bundle/src/lib.rs 的 RELEASE_KEYS");
    Ok(())
}

/// The signed manifest, next to the bundle folder.
fn signed_file(dir: &Path) -> PathBuf {
    dir.with_extension("signed.json")
}

fn sign_bundle(dir: Option<PathBuf>, key: &Path) -> Result<(), UiError> {
    let dir = bundle_dir(dir)?;
    validate(Some(dir.clone()))?;
    let key = ReleaseKey::from_hex(&std::fs::read_to_string(key)?)?;
    if !release_keys().contains(&key.public()) {
        return Err(UiError::Config("簽章金鑰不在 RELEASE_KEYS".into()));
    }
    let path = signed_file(&dir);
    std::fs::write(&path, sign(&BundleFiles::read_dir(&dir)?, &[key])?)?;
    println!("已簽章 {}，請一併提交", path.display());
    Ok(())
}

fn assemble_bundle(dir: Option<PathBuf>, out: &Path) -> Result<(), UiError> {
    let dir = bundle_dir(dir)?;
    let signed = std::fs::read(signed_file(&dir))?;
    let manifest = assemble(&BundleFiles::read_dir(&dir)?, &signed, &release_keys(), out)?;
    println!("已輸出 {} revision {} 到 {}", manifest.bundle_version, manifest.revision, out.display());
    Ok(())
}

fn pack_bundle(dir: Option<PathBuf>, out: &Path, files: &[PathBuf], env: Option<&str>) -> Result<(), UiError> {
    let mut keys = Vec::new();
    for file in files {
        keys.push(ReleaseKey::from_hex(&std::fs::read_to_string(file)?)?);
    }
    if let Some(name) = env {
        let value = std::env::var(name).unwrap_or_default();
        if value.trim().is_empty() {
            return Err(UiError::Config(format!("環境變數 {name} 沒有簽章金鑰")));
        }
        for key in value.split_whitespace() {
            keys.push(ReleaseKey::from_hex(key)?);
        }
    }
    let manifest = pack(&BundleFiles::read_dir(&bundle_dir(dir)?)?, &keys, out)?;
    println!("已輸出 {} revision {} 到 {}", manifest.bundle_version, manifest.revision, out.display());
    let trusted = release_keys();
    if !keys.iter().any(|key| trusted.contains(&key.public())) {
        eprintln!("注意：簽章金鑰不在 RELEASE_KEYS，目前的 App 不會接受這份更新");
    }
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime, UiError> {
    Ok(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?)
}

fn print_problems(problems: &[Diagnostic]) {
    for problem in problems {
        println!("  {problem}");
    }
}

fn dev(dir: Option<PathBuf>, options: ServerOptions) -> Result<(), UiError> {
    let dir = bundle_dir(dir)?;
    runtime()?.block_on(async {
        let mut server = DevServer::start(&dir, options).await?;
        println!("監看 {}", dir.display());
        println!("裝置連線位址 ws://{}", server.address);
        if let Some(code) = &server.pairing_code {
            println!("配對碼 {code}");
        }
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => return Ok(()),
                event = server.events.recv() => match event {
                    Some(event) => report(event),
                    None => return Ok(()),
                },
            }
        }
    })
}

fn report(event: DevEvent) {
    match event {
        DevEvent::Published { revision: 1, changed } => println!("revision 1：載入 {} 個檔案", changed.len()),
        DevEvent::Published { revision, changed } => println!("revision {revision}：{}", changed.join("、")),
        DevEvent::Broken { revision, problems } => {
            println!("有錯誤，裝置維持 revision {revision}");
            print_problems(&problems);
        }
        DevEvent::Fixed { revision } => println!("錯誤已修正，內容與 revision {revision} 相同"),
        DevEvent::Connected { device } => println!("{device} 已連線"),
        DevEvent::Disconnected { device } => println!("{device} 已離線"),
        DevEvent::Refused { address, reason } => println!("拒絕 {address}：{reason}"),
        DevEvent::Applied { device, revision } => println!("{device} 已套用 revision {revision}"),
        DevEvent::Failed { device, revision, problems } => {
            println!("{device} 無法套用 revision {revision}");
            print_problems(&problems);
        }
    }
}

fn watch(url: String, pairing_code: Option<String>) -> Result<(), UiError> {
    runtime()?.block_on(async {
        // Nothing is installed here, so the folder is never created.
        let data_dir = std::env::temp_dir().join("tavcode-ui-watch");
        let ui = UiRuntime::start(UiConfig { data_dir, trusted_keys: Vec::new(), runtime: RuntimeInfo::current() });
        let mut changes = ui.subscribe();
        let printer = tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let state = changes.borrow_and_update().clone();
                let shown = if state.source == UiSource::Dev { "開發版" } else { "內建版" };
                println!("{:?}，顯示{shown} {}", state.dev, &state.snapshot.digest[..12]);
                print_problems(&state.problems);
            }
        });
        let target = DevTarget { url, pairing_code, device_name: "tavcode-ui watch".into() };
        let result = tokio::select! {
            _ = tokio::signal::ctrl_c() => Ok(()),
            refused = ui.follow_dev(target) => Err(refused),
        };
        printer.abort();
        result
    })
}
