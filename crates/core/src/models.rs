//! Downloadable assets (PDFium library, voices): a pinned catalog, resumable
//! downloads, SHA-256 verification and safe archive extraction.
//!
//! Everything is downloaded once into the data directory; after that Paper
//! Radio never touches the network.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Archive {
    TarBz2,
    TarGz,
    /// Not an archive: the file is used as-is.
    PlainFile,
}

macro_rules! pdfium_url {
    ($file:literal) => {
        concat!(
            "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/",
            $file
        )
    };
}

/// A pinned, verifiable download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asset {
    /// Folder name under `<data>/models/`.
    pub id: &'static str,
    pub description: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub archive: Archive,
    /// Folder inside the archive that holds the files, if any.
    pub inner_dir: Option<&'static str>,
}

/// Kokoro v1.0, multi-language (English voices used here), full precision.
/// Apache-2.0. Source: sherpa-onnx `tts-models` release.
///
/// The fp32 model is chosen over the int8 one (132 MB) because int8 runs
/// ~2.5× slower on Apple Silicon CPUs: measured on an M2 with 4 threads,
/// fp32 0.54× real time vs int8 1.38×.
pub const KOKORO: Asset = Asset {
    id: "kokoro",
    description: "Kokoro voice (v1.0)",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_0.tar.bz2",
    sha256: "60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4",
    size: 349_886_476,
    archive: Archive::TarBz2,
    inner_dir: Some("kokoro-multi-lang-v1_0"),
};

/// Piper "lessac" medium, int8 — smaller and faster, less natural.
pub const PIPER_LESSAC: Asset = Asset {
    id: "piper-lessac",
    description: "Piper voice (en_US lessac, medium, int8)",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-en_US-lessac-medium-int8.tar.bz2",
    sha256: "f1c6d0295cf16087b05f80fdca5b44daca5cd78e2c425d419a42ba34929805f9",
    size: 20_969_179,
    archive: Archive::TarBz2,
    inner_dir: Some("vits-piper-en_US-lessac-medium-int8"),
};

macro_rules! parakeet_url {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/",
            "ed5d745623472f97cfc2e6c2916ee248798fc5a8/",
            $file
        )
    };
}

/// Parakeet TDT 0.6b v3, int8 (NVIDIA, CC-BY-4.0), for dictated notes:
/// English and 24 other European languages. Four files, pinned to one
/// commit, each installed in its own folder under `models/`.
pub const PARAKEET_V3: [Asset; 4] = [
    Asset {
        id: "parakeet-v3-encoder",
        description: "Dictation model, part 1 of 4 (Parakeet v3 encoder)",
        url: parakeet_url!("encoder.int8.onnx"),
        sha256: "1afbe69c1ffdabee94755f42e4daf1d93549131a3da11356bda84fcef0f2c479",
        size: 652_282_294,
        archive: Archive::PlainFile,
        inner_dir: None,
    },
    Asset {
        id: "parakeet-v3-decoder",
        description: "Dictation model, part 2 of 4 (Parakeet v3 decoder)",
        url: parakeet_url!("decoder.int8.onnx"),
        sha256: "0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5",
        size: 11_845_274,
        archive: Archive::PlainFile,
        inner_dir: None,
    },
    Asset {
        id: "parakeet-v3-joiner",
        description: "Dictation model, part 3 of 4 (Parakeet v3 joiner)",
        url: parakeet_url!("joiner.int8.onnx"),
        sha256: "cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98",
        size: 6_355_277,
        archive: Archive::PlainFile,
        inner_dir: None,
    },
    Asset {
        id: "parakeet-v3-tokens",
        description: "Dictation model, part 4 of 4 (Parakeet v3 tokens)",
        url: parakeet_url!("tokens.txt"),
        sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
        size: 93_939,
        archive: Archive::PlainFile,
        inner_dir: None,
    },
];

/// Qwen3.5 4B instruct, Q4_K_M (Alibaba Qwen, Apache-2.0; GGUF by unsloth),
/// for AI briefings. Chosen to fit in 8 GB of memory next to the voice.
pub const QWEN35_4B: Asset = Asset {
    id: "qwen3.5-4b",
    description: "Briefing model (Qwen3.5 4B, Q4_K_M)",
    url: concat!(
        "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/",
        "720bb031aae5488eae5d6a78768e6d826662b2ae/Qwen3.5-4B-Q4_K_M.gguf"
    ),
    sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
    size: 2_740_937_888,
    archive: Archive::PlainFile,
    inner_dir: None,
};

/// Path of a single-file asset once installed.
pub fn installed_file(models_dir: &Path, asset: &Asset) -> PathBuf {
    install_dir(models_dir, asset).join(file_name(asset))
}

/// PDFium chromium/8125, matching pdfium-render's `pdfium_8125` feature.
pub const PDFIUM_MAC_ARM64: Asset = Asset {
    id: "pdfium",
    description: "PDFium library (macOS arm64)",
    url: pdfium_url!("pdfium-mac-arm64.tgz"),
    sha256: "4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d",
    size: 3_540_999,
    archive: Archive::TarGz,
    inner_dir: None,
};

pub const PDFIUM_WIN_X64: Asset = Asset {
    id: "pdfium",
    description: "PDFium library (Windows x64)",
    url: pdfium_url!("pdfium-win-x64.tgz"),
    sha256: "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b",
    size: 3_904_987,
    archive: Archive::TarGz,
    inner_dir: None,
};

/// The PDFium build for this machine.
pub fn pdfium_asset() -> Result<Asset> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok(PDFIUM_MAC_ARM64),
        ("windows", "x86_64") => Ok(PDFIUM_WIN_X64),
        (os, arch) => bail!("No pinned PDFium build for {os}/{arch} yet"),
    }
}

fn file_name(asset: &Asset) -> &str {
    asset.url.rsplit('/').next().unwrap_or(asset.id)
}

/// Where an asset's files live once installed.
pub fn install_dir(models_dir: &Path, asset: &Asset) -> PathBuf {
    let base = models_dir.join(asset.id);
    match asset.inner_dir {
        Some(inner) => base.join(inner),
        None => base,
    }
}

const MARKER: &str = ".installed";

pub fn is_installed(models_dir: &Path, asset: &Asset) -> bool {
    fs::read_to_string(models_dir.join(asset.id).join(MARKER))
        .map(|s| s.trim() == asset.sha256)
        .unwrap_or(false)
}

/// SHA-256 of a file, as lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        BufReader::new(File::open(path).with_context(|| format!("open {}", path.display()))?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Checks size, then SHA-256.
pub fn verify(path: &Path, size: u64, sha256: &str) -> Result<()> {
    let actual_size = fs::metadata(path)?.len();
    if actual_size != size {
        bail!(
            "{}: expected {size} bytes, got {actual_size}",
            path.display()
        );
    }
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(sha256) {
        bail!(
            "{}: SHA-256 mismatch (expected {sha256}, got {actual})",
            path.display()
        );
    }
    Ok(())
}

/// Downloads `url` to `dest`, resuming a partial `dest` with an HTTP range
/// request. `progress(done, total)` is called as bytes arrive.
pub fn download_resumable(
    url: &str,
    dest: &Path,
    total: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut have = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if have > total {
        fs::remove_file(dest)?;
        have = 0;
    }
    if have == total {
        progress(have, total);
        return Ok(());
    }
    let mut request = ureq::get(url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let response = request.call().with_context(|| format!("download {url}"))?;
    let resumed = response.status().as_u16() == 206;
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dest)?;
    if resumed {
        file.seek(io::SeekFrom::End(0))?;
    } else {
        // Server ignored the range: start over.
        file.set_len(0)?;
        have = 0;
    }
    let mut reader = response.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf).context("reading download")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        have += n as u64;
        progress(have, total);
        if have > total {
            bail!("download is larger than expected");
        }
    }
    file.flush()?;
    Ok(())
}

/// Rejects absolute paths and `..` so an archive can't write outside `dest`.
pub fn safe_relative_path(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => bail!("unsafe path in archive: {}", path.display()),
        }
    }
    if out.as_os_str().is_empty() {
        bail!("empty path in archive");
    }
    Ok(out)
}

/// Extracts a tar stream into `dest`. Only regular files and directories are
/// written; links and special files are skipped; unsafe paths are an error.
pub fn extract_tar<R: Read>(reader: R, dest: &Path) -> Result<usize> {
    let mut archive = tar::Archive::new(reader);
    let mut written = 0;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let rel = safe_relative_path(&entry.path()?)?;
        let target = dest.join(&rel);
        match entry.header().entry_type() {
            tar::EntryType::Directory => fs::create_dir_all(&target)?,
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&target)?;
                io::copy(&mut entry, &mut out)?;
                written += 1;
            }
            _ => {}
        }
    }
    Ok(written)
}

/// Downloads, verifies and installs `asset` under `models_dir` (no-op when
/// already installed). Returns the folder holding the asset's files.
pub fn install(
    models_dir: &Path,
    asset: &Asset,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf> {
    let root = models_dir.join(asset.id);
    if is_installed(models_dir, asset) {
        return Ok(install_dir(models_dir, asset));
    }
    let downloads = models_dir.join(".downloads");
    fs::create_dir_all(&downloads)?;
    let part = downloads.join(format!("{}.part", file_name(asset)));

    download_resumable(asset.url, &part, asset.size, progress)?;
    if let Err(e) = verify(&part, asset.size, asset.sha256) {
        let _ = fs::remove_file(&part);
        return Err(e.context(format!(
            "{} failed verification; deleted, please retry",
            asset.description
        )));
    }

    let staging = models_dir.join(format!(".{}.staging", asset.id));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let file = BufReader::new(File::open(&part)?);
    let count = match asset.archive {
        Archive::TarBz2 => extract_tar(bzip2::read::BzDecoder::new(file), &staging)?,
        Archive::TarGz => extract_tar(flate2::read::GzDecoder::new(file), &staging)?,
        Archive::PlainFile => {
            fs::copy(&part, staging.join(file_name(asset)))?;
            1
        }
    };
    if count == 0 {
        bail!("{}: archive was empty", asset.description);
    }
    fs::write(staging.join(MARKER), asset.sha256)?;
    let _ = fs::remove_dir_all(&root);
    fs::rename(&staging, &root).with_context(|| format!("install {}", root.display()))?;
    let _ = fs::remove_file(&part);

    let dir = install_dir(models_dir, asset);
    if !dir.is_dir() {
        return Err(anyhow!(
            "{}: expected folder {} after extraction",
            asset.description,
            dir.display()
        ));
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Asset; 9] = [
        QWEN35_4B,
        KOKORO,
        PIPER_LESSAC,
        PDFIUM_MAC_ARM64,
        PDFIUM_WIN_X64,
        PARAKEET_V3[0],
        PARAKEET_V3[1],
        PARAKEET_V3[2],
        PARAKEET_V3[3],
    ];

    #[test]
    fn catalog_is_well_formed() {
        for a in ALL {
            assert!(
                a.url.starts_with("https://github.com/")
                    || a.url.starts_with("https://huggingface.co/csukuangfj/")
                    || a.url.starts_with("https://huggingface.co/unsloth/"),
                "{}",
                a.url
            );
            assert_eq!(a.sha256.len(), 64, "{}", a.id);
            assert!(
                a.sha256
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            );
            assert!(a.size > 0);
        }
        assert!(PDFIUM_MAC_ARM64.url.contains("chromium%2F8125"));
        // Each asset has its own folder (the PDFium builds share one: only
        // one is installed per platform).
        let ids: std::collections::HashSet<&str> = ALL.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), ALL.len() - 1);
        let total: u64 = PARAKEET_V3.iter().map(|a| a.size).sum();
        assert_eq!(total, 670_576_784);
    }

    #[test]
    fn verify_checks_size_and_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, b"hello").unwrap();
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert_eq!(sha256_file(&path).unwrap(), good);
        verify(&path, 5, good).unwrap();
        assert!(
            verify(&path, 4, good)
                .unwrap_err()
                .to_string()
                .contains("expected 4 bytes")
        );
        let bad = "0".repeat(64);
        assert!(
            verify(&path, 5, &bad)
                .unwrap_err()
                .to_string()
                .contains("mismatch")
        );
    }

    #[test]
    fn rejects_unsafe_archive_paths() {
        assert!(safe_relative_path(Path::new("../evil")).is_err());
        assert!(safe_relative_path(Path::new("/etc/passwd")).is_err());
        assert!(safe_relative_path(Path::new("a/../../b")).is_err());
        assert_eq!(
            safe_relative_path(Path::new("./a/b.txt")).unwrap(),
            PathBuf::from("a/b.txt")
        );
    }

    fn tar_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            // Write the raw name so tests can include "..", which the
            // builder's safe setters refuse.
            let bytes = name.as_bytes();
            header.as_old_mut().name[..bytes.len()].copy_from_slice(bytes);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn extracts_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let data = tar_with(&[("pkg/a.txt", b"A"), ("pkg/sub/b.txt", b"BB")]);
        assert_eq!(extract_tar(&data[..], dir.path()).unwrap(), 2);
        assert_eq!(fs::read(dir.path().join("pkg/sub/b.txt")).unwrap(), b"BB");
    }

    #[test]
    fn extraction_refuses_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let data = tar_with(&[("../escape.txt", b"x")]);
        assert!(extract_tar(&data[..], dir.path()).is_err());
        assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
    }

    #[test]
    fn resumes_partial_download_when_already_complete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.part");
        fs::write(&path, b"12345").unwrap();
        let mut calls = 0;
        // Complete file: no network request is made.
        download_resumable("http://invalid.invalid/", &path, 5, &mut |_, _| calls += 1).unwrap();
        assert_eq!(calls, 1);
    }

    #[test]
    fn install_marker_controls_is_installed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_installed(dir.path(), &KOKORO));
        fs::create_dir_all(dir.path().join("kokoro")).unwrap();
        fs::write(dir.path().join("kokoro").join(MARKER), KOKORO.sha256).unwrap();
        assert!(is_installed(dir.path(), &KOKORO));
        assert_eq!(
            install_dir(dir.path(), &KOKORO),
            dir.path().join("kokoro/kokoro-multi-lang-v1_0")
        );
    }
}
