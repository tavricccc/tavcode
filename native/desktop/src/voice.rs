//! Native Windows microphone recording (WinMM MCI waveaudio) + synthetic WAV generator for tests.
//! Never auto-starts recording; only records when the user explicitly clicks the mic button.

use anyhow::{Result, anyhow};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceState {
    Idle,
    Recording,
    Transcribing,
    Failed(String),
}

/// Active native microphone recorder handle.
pub struct NativeVoiceRecorder {
    #[cfg(windows)]
    alias: String,
    temp_wav: PathBuf,
}

#[cfg(windows)]
#[link(name = "winmm")]
unsafe extern "system" {
    fn mciSendStringW(
        lpsz_command: *const u16,
        lpsz_return_string: *mut u16,
        cch_return: u32,
        hwnd_callback: isize,
    ) -> u32;
}

#[cfg(windows)]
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

        #[cfg(windows)]
        {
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
        #[cfg(not(windows))]
        {
            let _ = temp_wav;
            Err(anyhow!("目前僅於 Windows 支援原生麥克風錄音"))
        }
    }

    /// Stop recording, read captured WAV bytes, and remove the temporary WAV file.
    pub fn stop_and_read(self) -> Result<Vec<u8>> {
        #[cfg(windows)]
        {
            let _ = mci_cmd(&format!("stop {}", self.alias));
            let path_str = self.temp_wav.to_string_lossy().replace('"', "");
            let save_res = mci_cmd(&format!("save {} \"{}\"", self.alias, path_str));
            let _ = mci_cmd(&format!("close {}", self.alias));
            save_res?;
            let bytes = std::fs::read(&self.temp_wav)?;
            let _ = std::fs::remove_file(&self.temp_wav);
            Ok(bytes)
        }
        #[cfg(not(windows))]
        {
            Err(anyhow!("目前僅於 Windows 支援原生麥克風錄音"))
        }
    }

    pub fn cancel(self) {
        #[cfg(windows)]
        {
            let _ = mci_cmd(&format!("stop {}", self.alias));
            let _ = mci_cmd(&format!("close {}", self.alias));
        }
        let _ = std::fs::remove_file(&self.temp_wav);
    }
}

/// Build a valid 16kHz 16-bit mono PCM WAV buffer containing synthetic silence/tone
/// for automated unit and integration tests without touching a real microphone.
pub fn build_synthetic_wav(duration_ms: u32) -> Vec<u8> {
    let sample_rate: u32 = 16_000;
    let num_samples = (sample_rate * duration_ms / 1000) as usize;
    let data_bytes = (num_samples * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_samples {
        let sample = ((i as f32 * 0.05).sin() * 1200.0) as i16;
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    buf
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_wav_has_valid_riff_header() {
        let wav = build_synthetic_wav(100);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 3200);
    }
}
