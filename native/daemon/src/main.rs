use tavcode_daemon::bash_script::run_bash_hook_stdin;
use tavcode_daemon::db::DaemonStore;
use tavcode_daemon::paths::resolve_daemon_paths;
use tavcode_daemon::server::{start_daemon, DaemonServerOptions};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--bash-hook") {
        run_bash_hook_stdin();
        return;
    }

    if args.iter().any(|a| a == "--migrate-only") {
        let paths = resolve_daemon_paths(None);
        if !paths.db_path.exists() {
            println!("[tavcode-migrate] no existing database found, skipping");
            return;
        }
        match DaemonStore::open(&paths.db_path) {
            Ok(store) => {
                let (ran, report) = store.run_version_migration_if_needed();
                if ran {
                    if let Some(r) = report {
                        let mb = |b: u64| format!("{:.2} MB", b as f64 / (1024.0 * 1024.0));
                        println!(
                            "[tavcode-migrate] compacted DB: {} -> {} (reclaimed {:.2} MB, removed {} events, compacted {}, stripped {} inline images)",
                            mb(r.before_db_bytes),
                            mb(r.after_db_bytes),
                            r.reclaimed_bytes as f64 / (1024.0 * 1024.0),
                            r.events_removed,
                            r.events_compacted,
                            r.images_stripped
                        );
                    }
                } else {
                    println!("[tavcode-migrate] database already up to date");
                }
            }
            Err(e) => {
                eprintln!("[tavcode-migrate] failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    let options = DaemonServerOptions::default();
    let running = match start_daemon(options).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[tavcode-daemon] fatal startup error: {e}");
            std::process::exit(1);
        }
    };

    println!(
        "[tavcode-daemon] listening on {} (env={})",
        running.url,
        running.state.store.get_environment_id()
    );

    let shutdown_state = running.state.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        println!("[tavcode-daemon] received SIGINT, shutting down...");
        shutdown_state.stopping.store(true, std::sync::atomic::Ordering::SeqCst);
        shutdown_state.shutdown_notify.notify_waiters();
    });

    running.wait_for_shutdown().await;
}
