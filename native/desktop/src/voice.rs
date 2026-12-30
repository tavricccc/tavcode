//! Native Windows microphone recording (WinMM MCI waveaudio).
//! Never auto-starts recording; only records when the user explicitly clicks the mic button.

use anyhow::{Result, anyhow};
use std::path::PathBuf;
use tavcode_client_ui::platform::Recorder;

/// Active native microphone recorder handle.
pub struct NativeVoiceRecorder {
    alias: String,
    temp_wav: PathBuf,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn mciSendStringW(
        lpsz_command: *const u16,
        lpsz_return_string: *mut u16,
        cch_return: u32,
        hwnd_callback: isize,
    ) -> u32;
}

fn mci_cmd(cmd: &str) -> Result<()> {
    let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
    let code = unsafe { mciSendStringW(wide.as_ptr(), std::ptr::null_mut(), 0, 0) };
    if code == 0 {
        Ok(())
    } else {
        Err(anyhow!("WinMM MCI 錯誤碼 {code}（請確認系統有可用的麥克風輸入裝置）"))
    }
}

impl NativeVoiceRecorder {
    /// Start recording from the default OS microphone into a temporary WAV file.
    pub fn start(temp_dir: &std::path::Path, limit: Option<u64>) -> Result<Self> {
        let _ = std::fs::create_dir_all(temp_dir);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let temp_wav = temp_dir.join(format!("tavcode_voice_{ts}.wav"));

        let alias = format!("tavrec_{}", ts % 100_000);
        mci_cmd(&format!("open new type waveaudio alias {alias}"))?;
        let _ = mci_cmd(&format!(
            "set {alias} time format ms bitspersample 16 channels 1 samplespersec 16000"
        ));
        let end = limit.map(|seconds| format!(" to {}", seconds * 1000)).unwrap_or_default();
        if let Err(e) = mci_cmd(&format!("record {alias}{end}")) {
            let _ = mci_cmd(&format!("close {alias}"));
            return Err(e);
        }
        Ok(Self { alias, temp_wav })
    }
}

impl Recorder for NativeVoiceRecorder {
    /// Also removes the temporary WAV file.
    fn finish(self: Box<Self>) -> Result<Vec<u8>> {
        let _ = mci_cmd(&format!("stop {}", self.alias));
        let path_str = self.temp_wav.to_string_lossy().replace('"', "");
        let save_res = mci_cmd(&format!("save {} \"{}\"", self.alias, path_str));
        let _ = mci_cmd(&format!("close {}", self.alias));
        save_res?;
        let bytes = std::fs::read(&self.temp_wav)?;
        let _ = std::fs::remove_file(&self.temp_wav);
        Ok(bytes)
    }

    fn cancel(self: Box<Self>) {
        let _ = mci_cmd(&format!("stop {}", self.alias));
        let _ = mci_cmd(&format!("close {}", self.alias));
        let _ = std::fs::remove_file(&self.temp_wav);
    }
}
