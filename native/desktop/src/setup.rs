#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context as _, Result, bail, ensure};
use gpui::{
    Bounds, Context, FontWeight, Window, WindowBounds, WindowOptions, div, img, prelude::*, px,
    size,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tavcode_client_ui::{
    icons::{TavcodeAssets, brand_logo_image},
    theme::{ThemeTokens, font_sans},
    ui::parts::{icon, loader},
};
use tavcode_desktop::APP_VERSION;

const CLOSE_SCRIPT: &str = include_str!("../scripts/close-for-update.ps1");

fn unpack(mut file: File, out: &Path) -> Result<()> {
    // Layout written by installer.ps1: GPUI launcher, NSIS payload, SHA-256, length, magic.
    let end = file.seek(SeekFrom::End(-48))?;
    let mut footer = [0; 48];
    file.read_exact(&mut footer)?;
    ensure!(&footer[40..] == b"TAVSET01", "安裝檔不完整，請重新下載。");
    let len = u64::from_le_bytes(footer[32..40].try_into().unwrap());
    ensure!(len > 0 && len < end, "安裝檔長度不符。");
    file.seek(SeekFrom::Start(end - len))?;
    let mut target = File::create_new(out)?;
    let mut hash = Sha256::new();
    let mut input = file.take(len);
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        target.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    ensure!(
        input.limit() == 0 && hash.finalize()[..] == footer[..32],
        "安裝檔驗證失敗，請重新下載。"
    );
    target.sync_all()?;
    Ok(())
}

struct Package {
    dir: tempfile::TempDir,
    install: PathBuf,
}

impl Package {
    fn prepare() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        unpack(
            File::open(std::env::current_exe()?)?,
            &dir.path().join("setup.exe"),
        )?;
        Ok(Self {
            dir,
            install: tavcode_desktop::update::install_dir()?,
        })
    }

    fn close_when_idle(&self) -> Result<bool> {
        if !self.install.join("tavcode-daemon.exe").is_file() {
            return Ok(true);
        }
        let shell = std::env::var_os("SystemRoot").context("找不到 Windows 系統目錄")?;
        let mut cmd = Command::new(
            PathBuf::from(shell).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        );
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let response = cmd
            .env("TAVCODE_TARGET", &self.install)
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "& {{\n{CLOSE_SCRIPT}\n}} -InstallDir $env:TAVCODE_TARGET"
            ))
            .output()?;
        if !response.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&response.stderr));
            bail!("無法安全關閉 tavcode。請從系統匣結束程式與背景服務後重試。");
        }
        Ok(String::from_utf8_lossy(&response.stdout).trim() != "busy")
    }

    fn install(&self, updated: bool, launch: bool) -> Result<()> {
        let mut command = Command::new(self.dir.path().join("setup.exe"));
        command.arg("/S");
        if updated {
            command.arg("--updated");
        }
        if launch {
            command.arg("--force-run");
        }
        let status = command.status()?;
        ensure!(
            status.success(),
            "安裝未完成（{}）。請確認程式已關閉後重試。",
            status
        );
        Ok(())
    }
}

#[derive(PartialEq)]
enum Stage {
    Ready,
    Checking,
    Waiting,
    Installing,
    Done,
    Failed(String),
}

struct Setup {
    stage: Stage,
    update: bool,
    verify: bool,
}

impl Setup {
    fn start(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Ready | Stage::Failed(_)) {
            return;
        }
        let update = self.update;
        let verify = self.verify;
        self.stage = Stage::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let run = async {
                let package = executor.spawn(async { Package::prepare() }).await?;
                if verify {
                    return Ok(());
                }
                let mut package = package;
                loop {
                    let (p, ready) = executor
                        .spawn(async move {
                            let ready = package.close_when_idle();
                            (package, ready)
                        })
                        .await;
                    package = p;
                    if ready? {
                        break;
                    }
                    this.update(cx, |ui, cx| {
                        ui.stage = Stage::Waiting;
                        cx.notify();
                    })?;
                    executor.timer(Duration::from_secs(3)).await;
                    this.update(cx, |ui, cx| {
                        ui.stage = Stage::Checking;
                        cx.notify();
                    })?;
                }
                this.update(cx, |ui, cx| {
                    ui.stage = Stage::Installing;
                    cx.notify();
                })?;
                executor
                    .spawn(async move { package.install(update, true) })
                    .await
            }
            .await;
            let ok = run.is_ok();
            let _ = this.update(cx, |ui, cx| {
                ui.stage = match run {
                    Ok(()) => Stage::Done,
                    Err(err) => Stage::Failed(err.to_string()),
                };
                cx.notify();
            });
            if ok {
                executor.timer(Duration::from_millis(1500)).await;
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let t = ThemeTokens::builtin("default", dark);
        let (title, detail, action) = match &self.stage {
            Stage::Ready if self.update => (
                "更新 tavcode",
                "工作完成後，會自動關閉並重新開啟 tavcode。",
                "更新",
            ),
            Stage::Ready => (
                "安裝 tavcode",
                "安裝到目前的使用者帳戶，完成後自動開啟。",
                "安裝",
            ),
            Stage::Checking => ("正在準備", "驗證安裝檔並檢查背景服務。", ""),
            Stage::Waiting => (
                "等待工作完成",
                "對話或寫入作業仍在進行。閒置後會自動繼續。",
                "",
            ),
            Stage::Installing => (
                if self.update {
                    "正在更新"
                } else {
                    "正在安裝"
                },
                "正在安裝桌面程式與背景服務。",
                "",
            ),
            Stage::Done if self.verify => ("驗證成功", "安裝檔完整，未變更系統。", ""),
            Stage::Done => ("完成", "正在開啟 tavcode。", ""),
            Stage::Failed(err) => ("無法完成安裝", err.as_str(), "重試"),
        };
        let working = matches!(
            self.stage,
            Stage::Checking | Stage::Waiting | Stage::Installing
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(26.))
            .gap(px(20.))
            .bg(t.canvas)
            .font(font_sans())
            .text_color(t.text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(img(brand_logo_image()).size(px(38.)))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("tavcode"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .rounded_full()
                            .bg(t.secondary)
                            .text_color(t.secondary_foreground)
                            .px(px(13.))
                            .py(px(6.))
                            .text_size(px(13.))
                            .child(format!("v{APP_VERSION}")),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .rounded(px(t.panel_radius()))
                    .bg(t.accent_surface)
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .text_size(px(25.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.accent_surface_foreground)
                            .when(working, |el| el.child(loader("install", 29., t.accent)))
                            .when(self.stage == Stage::Done, |el| {
                                el.child(icon("circle-check", 29., t.success))
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(23.))
                            .text_color(t.accent_surface_foreground)
                            .child(detail.to_owned()),
                    ),
            )
            .child(
                div()
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(12.))
                    .when(!action.is_empty() || self.stage == Stage::Waiting, |el| {
                        el.child(
                            div()
                                .id("cancel")
                                .cursor_pointer()
                                .rounded_full()
                                .px(px(22.))
                                .py(px(11.))
                                .text_color(t.accent)
                                .hover(|s| s.bg(t.secondary))
                                .on_click(|_, _, cx| cx.quit())
                                .child("取消"),
                        )
                    })
                    .when(!action.is_empty(), |el| {
                        el.child(
                            div()
                                .id("begin")
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .rounded_full()
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .px(px(24.))
                                .py(px(11.))
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .active(|s| s.opacity(0.78))
                                .on_click(cx.listener(|ui, _, _, cx| ui.start(cx)))
                                .child(icon(
                                    if self.update {
                                        "rotate-cw"
                                    } else {
                                        "download"
                                    },
                                    18.,
                                    t.accent_foreground,
                                ))
                                .child(action),
                        )
                    }),
            )
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |arg: &str| args.iter().any(|a| a.eq_ignore_ascii_case(arg));
    if has("--verify") {
        return Package::prepare().map(drop);
    }
    let automatic = has("--native-update");
    let verify = has("--verify-ui");
    let update = automatic
        || has("--updated")
        || tavcode_desktop::update::install_dir()?
            .join("tavcode.exe")
            .exists();
    if has("/S") && !verify {
        let package = Package::prepare()?;
        for _ in 0..300 {
            if package.close_when_idle()? {
                return package.install(update, has("--force-run"));
            }
            std::thread::sleep(Duration::from_secs(3));
        }
        bail!("等待工作完成逾時");
    }
    gpui_platform::application()
        .with_assets(TavcodeAssets)
        .run(move |cx| {
            let bounds = Bounds::centered(None, size(px(504.), px(352.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    is_resizable: false,
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("tavcode");
                    let ui = cx.new(|_| Setup {
                        stage: Stage::Ready,
                        update,
                        verify,
                    });
                    let weak = ui.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        weak.read_with(cx, |ui, _| {
                            !matches!(ui.stage, Stage::Checking | Stage::Installing)
                        })
                        .unwrap_or(true)
                    });
                    if automatic || verify {
                        ui.update(cx, |ui, cx| ui.start(cx));
                    }
                    ui
                },
            )
            .detach();
            cx.activate(true);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_footer_limits_and_checks_the_extracted_bytes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("fixture");
        let payload = b"inner installer";
        let mut wrapper = b"launcher".to_vec();
        wrapper.extend(payload);
        wrapper.extend_from_slice(&Sha256::digest(payload));
        wrapper.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        wrapper.extend(b"TAVSET01");
        std::fs::write(&source, &wrapper)?;
        let dest = dir.path().join("extracted");
        unpack(File::open(&source)?, &dest)?;
        assert_eq!(std::fs::read(dest)?, payload);
        wrapper[9] ^= 1;
        std::fs::write(&source, &wrapper)?;
        assert!(unpack(File::open(&source)?, &dir.path().join("corrupt")).is_err());
        std::fs::write(&source, &wrapper[..18])?;
        assert!(unpack(File::open(&source)?, &dir.path().join("short")).is_err());
        Ok(())
    }
}
