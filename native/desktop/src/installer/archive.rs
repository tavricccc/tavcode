//! The program files carried at the end of the installer.
//!
//! Layout: installer program, one zstd frame per file, index (JSON in zstd), footer. The footer is
//! the SHA-256 of the index, its length, the length of the frames and [`MAGIC`]. Separate frames
//! let several threads unpack at once, and let an update skip the files it already has.

use super::parallel;
use anyhow::{Context as _, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

const MAGIC: &[u8; 8] = b"TAVSET02";
const FOOTER: u64 = 32 + 8 + 8 + 8;
const BROKEN: &str = "安裝檔不完整，請重新下載。";
/// Names of everything the installer put at the top of the installation, one per line.
pub const OWNED: &str = ".tavcode-files";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Relative, with `/` between folders.
    pub path: String,
    pub size: u64,
    pub sha256: String,
    offset: u64,
    packed: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Index {
    version: String,
    files: Vec<Entry>,
}

pub struct Archive {
    source: PathBuf,
    start: u64,
    pub version: String,
    pub files: Vec<Entry>,
}

impl Archive {
    pub fn open(source: &Path) -> Result<Self> {
        let mut file = File::open(source)?;
        let end = file.metadata()?.len().checked_sub(FOOTER).context(BROKEN)?;
        file.seek(SeekFrom::Start(end))?;
        let mut footer = [0; FOOTER as usize];
        file.read_exact(&mut footer)?;
        ensure!(&footer[48..] == MAGIC, BROKEN);
        let number = |at: usize| u64::from_le_bytes(footer[at..at + 8].try_into().unwrap());
        let (index_len, data_len) = (number(32), number(40));
        let index_at = end.checked_sub(index_len).context(BROKEN)?;
        let start = index_at.checked_sub(data_len).context(BROKEN)?;
        file.seek(SeekFrom::Start(index_at))?;
        let mut packed = Vec::new();
        file.take(index_len).read_to_end(&mut packed)?;
        ensure!(Sha256::digest(&packed)[..] == footer[..32], BROKEN);
        let index: Index = serde_json::from_slice(&zstd::decode_all(&packed[..])?)?;
        for entry in &index.files {
            let plain = Path::new(&entry.path).components().all(|c| matches!(c, Component::Normal(_)));
            let inside = entry.offset.checked_add(entry.packed).is_some_and(|end| end <= data_len);
            ensure!(plain && !entry.path.is_empty() && inside, BROKEN);
        }
        Ok(Self { source: source.into(), start, version: index.version, files: index.files })
    }

    /// Unpacks one file and checks it on the way.
    pub fn extract(&self, entry: &Entry, out: &mut impl Write, mut on_bytes: impl FnMut(u64)) -> Result<()> {
        let mut file = File::open(&self.source)?;
        file.seek(SeekFrom::Start(self.start + entry.offset))?;
        let mut input = zstd::Decoder::new(file.take(entry.packed))?.take(entry.size + 1);
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut buf = vec![0; 256 * 1024];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
            size += n as u64;
            on_bytes(n as u64);
        }
        ensure!(size == entry.size && hex::encode(hash.finalize()) == entry.sha256, BROKEN);
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        parallel(&self.files, |entry| self.extract(entry, &mut std::io::sink(), |_| ()))
    }
}

/// The first folder or the file name of a path in the archive.
pub fn top(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

fn list(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name().into_string().ok().context("檔名不是有效的文字")?;
        let path = format!("{prefix}{name}");
        let kind = item.file_type()?;
        if kind.is_dir() {
            list(&item.path(), &format!("{path}/"), out)?;
        } else if kind.is_file() {
            out.push((path, item.path()));
        } else {
            bail!("不能打包連結：{path}");
        }
    }
    Ok(())
}

/// Writes `out`: the installer program `stub` followed by everything in `bundle`.
pub fn pack(stub: &Path, bundle: &Path, version: &str, out: &Path) -> Result<()> {
    ensure!(Archive::open(stub).is_err(), "這個安裝程式已經含有檔案");
    let mut files = Vec::new();
    list(bundle, "", &mut files)?;
    files.retain(|(path, _)| path != OWNED);
    // Largest first, so no thread is left alone with a big file at the end.
    files.sort_by_cached_key(|(path, source)| {
        (std::cmp::Reverse(std::fs::metadata(source).map_or(0, |file| file.len())), path.clone())
    });
    let mut owned: BTreeSet<&str> = files.iter().map(|(path, _)| top(path)).collect();
    owned.insert(OWNED);
    let owned = owned.into_iter().collect::<Vec<_>>().join("\n");

    let mut target = File::create(out)?;
    std::io::copy(&mut File::open(stub)?, &mut target)?;
    let output = Mutex::new((target, 0, Vec::new()));
    let add = |path: &str, data: &[u8]| -> Result<()> {
        let frame = zstd::bulk::compress(data, 22)?;
        let (file, offset, entries) = &mut *output.lock().unwrap();
        file.write_all(&frame)?;
        entries.push(Entry {
            path: path.into(),
            size: data.len() as u64,
            sha256: hex::encode(Sha256::digest(data)),
            offset: *offset,
            packed: frame.len() as u64,
        });
        *offset += frame.len() as u64;
        Ok(())
    };
    add(OWNED, owned.as_bytes())?;
    parallel(&files, |(path, source)| add(path, &std::fs::read(source)?))?;

    let (mut target, data_len, mut files) = output.into_inner().unwrap();
    // The same order again for unpacking, whichever was finished first.
    files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    let index = serde_json::to_vec(&Index { version: version.into(), files })?;
    let index = zstd::bulk::compress(&index, 19)?;
    target.write_all(&index)?;
    target.write_all(&Sha256::digest(&index))?;
    target.write_all(&(index.len() as u64).to_le_bytes())?;
    target.write_all(&data_len.to_le_bytes())?;
    target.write_all(MAGIC)?;
    target.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_damaged_and_incomplete_installers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bundle = dir.path().join("bundle");
        std::fs::create_dir_all(bundle.join("web"))?;
        std::fs::write(bundle.join("app.exe"), b"program")?;
        std::fs::write(bundle.join("web/page.html"), b"page")?;
        let (stub, setup) = (dir.path().join("stub"), dir.path().join("setup"));
        std::fs::write(&stub, b"launcher")?;
        assert!(Archive::open(&stub).is_err());
        pack(&stub, &bundle, "1.2.3", &setup)?;

        let archive = Archive::open(&setup)?;
        assert_eq!(archive.version, "1.2.3");
        archive.verify()?;
        let owned = archive.files.iter().find(|f| f.path == OWNED).unwrap();
        let mut names = Vec::new();
        archive.extract(owned, &mut names, |_| ())?;
        assert_eq!(names, b".tavcode-files\napp.exe\nweb");
        assert!(pack(&setup, &bundle, "1.2.3", &dir.path().join("twice")).is_err());

        let whole = std::fs::read(&setup)?;
        let mut damaged = whole.clone();
        damaged[archive.start as usize + 8] ^= 1;
        std::fs::write(&setup, &damaged)?;
        assert!(Archive::open(&setup).and_then(|a| a.verify()).is_err());
        std::fs::write(&setup, &whole[..whole.len() - 1])?;
        assert!(Archive::open(&setup).is_err());
        Ok(())
    }
}
