//! Deterministic `.tar.zst` package archives with safe extraction.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use tar::{Builder, EntryType, Header};

pub const MAX_EXTRACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 200_000;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] io::Error),
    #[error("небезопасный путь в архиве {0:?}")]
    UnsafePath(String),
    #[error("небезопасная ссылка в архиве {0:?} -> {1:?}")]
    UnsafeLink(String, String),
    #[error("архив превышает допустимый размер")]
    TooLarge,
    #[error("неподдерживаемый тип записи архива для {0:?}")]
    Unsupported(String),
    #[error("несовпадение контрольной суммы: ожидалось {expected}, получено {actual}")]
    ChecksumMismatch { expected: String, actual: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    /// Files and symlinks relative to the destination, sorted.
    pub files: Vec<String>,
    /// Total bytes written for regular files.
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackResult {
    pub sha256: String,
    pub size: u64,
    pub download_size: u64,
    pub files: Vec<String>,
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn verify_file_sha256(path: &Path, expected: &str) -> Result<(), ArchiveError> {
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(ArchiveError::ChecksumMismatch {
            expected: expected.to_string(),
            actual,
        });
    }
    Ok(())
}

/// Collect files recursively in a stable sorted order.
fn walk_files(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(root.join(rel))?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let child_rel = rel.join(&name);
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            out.push(child_rel.clone());
            walk_files(root, &child_rel, out)?;
        } else {
            out.push(child_rel);
        }
    }
    Ok(())
}

/// Pack `src_dir` into a deterministic zstd-compressed tar archive.
pub fn pack_dir(src_dir: &Path, out_path: &Path) -> Result<PackResult, ArchiveError> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut rels = Vec::new();
    walk_files(src_dir, Path::new(""), &mut rels)?;
    let file = File::create(out_path)?;
    let enc = zstd::stream::write::Encoder::new(file, 12)?;
    let mut builder = Builder::new(enc);
    builder.mode(tar::HeaderMode::Deterministic);
    let mut files = Vec::new();
    let mut installed_size: u64 = 0;

    for rel in &rels {
        let full = src_dir.join(rel);
        let meta = fs::symlink_metadata(&full)?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let mut header = Header::new_gnu();
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_mode(meta.permissions().mode() & 0o777);
        if meta.is_dir() {
            header.set_entry_type(EntryType::Directory);
            header.set_size(0);
            header.set_cksum();
            builder.append_data(&mut header, format!("{rel_str}/"), io::empty())?;
        } else if meta.is_symlink() {
            let target = fs::read_link(&full)?;
            let target_str = target.to_string_lossy().replace('\\', "/");
            validate_relative(&rel_str)?;
            validate_link_target(&rel_str, &target_str)?;
            header.set_entry_type(EntryType::Symlink);
            header.set_size(0);
            header.set_link_name(&target)?;
            header.set_cksum();
            builder.append_data(&mut header, &rel_str, io::empty())?;
            files.push(rel_str);
        } else if meta.is_file() {
            header.set_entry_type(EntryType::Regular);
            header.set_size(meta.len());
            header.set_cksum();
            let mut f = File::open(&full)?;
            builder.append_data(&mut header, &rel_str, &mut f)?;
            files.push(rel_str);
            installed_size += meta.len();
        } else {
            return Err(ArchiveError::Unsupported(rel_str));
        }
    }
    let enc = builder.into_inner()?;
    enc.finish()?;
    let download_size = fs::metadata(out_path)?.len();
    let sha256 = sha256_file(out_path)?;
    Ok(PackResult { sha256, size: installed_size, download_size, files })
}

fn validate_relative(name: &str) -> Result<(), ArchiveError> {
    let path = Path::new(name);
    if path.is_absolute() {
        return Err(ArchiveError::UnsafePath(name.to_string()));
    }
    let mut depth = 0i32;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return Err(ArchiveError::UnsafePath(name.to_string()));
                }
            }
            _ => return Err(ArchiveError::UnsafePath(name.to_string())),
        }
    }
    Ok(())
}

fn validate_link_target(entry: &str, target: &str) -> Result<(), ArchiveError> {
    if target.is_empty() || target.starts_with('/') {
        return Err(ArchiveError::UnsafeLink(entry.to_string(), target.to_string()));
    }
    let parent = Path::new(entry).parent().unwrap_or(Path::new(""));
    let combined = parent.join(target);
    validate_relative(&combined.to_string_lossy())
        .map_err(|_| ArchiveError::UnsafeLink(entry.to_string(), target.to_string()))
}

/// Extract a `.tar.zst` archive into an empty directory, rejecting traversal,
/// absolute paths and escaping symlinks.
pub fn extract_tar_zst<R: Read>(reader: R, dest: &Path) -> Result<Extracted, ArchiveError> {
    fs::create_dir_all(dest)?;
    let decoder = zstd::stream::read::Decoder::new(reader)?;
    let mut archive = tar::Archive::new(decoder);
    let mut files = Vec::new();
    let mut total: u64 = 0;
    let mut count = 0usize;

    for entry in archive.entries()? {
        let mut entry = entry?;
        count += 1;
        if count > MAX_ENTRIES {
            return Err(ArchiveError::TooLarge);
        }
        let path = entry.path()?.to_path_buf();
        let name = path.to_string_lossy().replace('\\', "/");
        let name = name.trim_end_matches('/').to_string();
        if name.is_empty() {
            continue;
        }
        validate_relative(&name)?;
        let out_path = dest.join(&name);
        let entry_type = entry.header().entry_type();
        let mode = entry.header().mode().unwrap_or(0o644) & 0o777;

        match entry_type {
            EntryType::Directory => {
                fs::create_dir_all(&out_path)?;
            }
            EntryType::Regular | EntryType::Continuous => {
                let size = entry.header().size()?;
                total = total.saturating_add(size);
                if total > MAX_EXTRACT_BYTES {
                    return Err(ArchiveError::TooLarge);
                }
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                if fs::symlink_metadata(&out_path).is_ok() {
                    // Do not overwrite through a pre-existing symlink.
                    let _ = fs::remove_file(&out_path);
                }
                let mut out = File::create(&out_path)?;
                io::copy(&mut entry, &mut out)?;
                out.flush()?;
                fs::set_permissions(&out_path, fs::Permissions::from_mode(mode))?;
                files.push(name);
            }
            EntryType::Symlink => {
                let link = entry.link_name()?.ok_or_else(|| {
                    ArchiveError::UnsafeLink(name.clone(), "<missing>".into())
                })?;
                let link_str = link.to_string_lossy().replace('\\', "/");
                validate_link_target(&name, &link_str)?;
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                if fs::symlink_metadata(&out_path).is_ok() {
                    let _ = fs::remove_file(&out_path);
                }
                symlink(&link_str, &out_path)?;
                files.push(name);
            }
            EntryType::Link => {
                // Hard links: create a copy of the already-extracted target.
                let link = entry.link_name()?.ok_or_else(|| {
                    ArchiveError::UnsafeLink(name.clone(), "<missing>".into())
                })?;
                let link_str = link.to_string_lossy().replace('\\', "/");
                validate_relative(&link_str)?;
                let src = dest.join(&link_str);
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src, &out_path)?;
                files.push(name);
            }
            other => {
                return Err(ArchiveError::Unsupported(format!("{name} ({other:?})")));
            }
        }
    }
    files.sort();
    files.dedup();
    Ok(Extracted { files, size: total })
}

pub fn extract_file(archive_path: &Path, dest: &Path) -> Result<Extracted, ArchiveError> {
    let f = File::open(archive_path)?;
    extract_tar_zst(f, dest)
}

/// Extract from in-memory bytes (used by tests and small local mirrors).
pub fn extract_bytes(bytes: &[u8], dest: &Path) -> Result<Extracted, ArchiveError> {
    extract_tar_zst(io::Cursor::new(bytes), dest)
}

/// Useful for building archives from a map in tests.
pub fn files_map(files: &[(&str, Vec<u8>)]) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_and_extract_roundtrip() {
        let root = std::env::temp_dir().join(format!("autark-archive-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir_all(src.join("bin")).unwrap();
        fs::create_dir_all(src.join("lib")).unwrap();
        fs::write(src.join("bin/tool"), b"#!/bin/sh\necho hi\n").unwrap();
        fs::set_permissions(src.join("bin/tool"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(src.join("lib/data.txt"), b"data").unwrap();
        symlink("tool", src.join("bin/alias")).unwrap();
        let archive = root.join("pkg.tar.zst");
        let packed = pack_dir(&src, &archive).unwrap();
        assert_eq!(packed.files, vec!["bin/alias", "bin/tool", "lib/data.txt"]);
        assert_eq!(packed.size, 22);
        let extracted = extract_file(&archive, &dst).unwrap();
        assert_eq!(extracted.files, packed.files);
        assert_eq!(fs::read(dst.join("bin/tool")).unwrap(), b"#!/bin/sh\necho hi\n");
        let mode = fs::metadata(dst.join("bin/tool")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert_eq!(fs::read_link(dst.join("bin/alias")).unwrap(), Path::new("tool"));
        // Deterministic repack produces identical checksum.
        let archive2 = root.join("pkg2.tar.zst");
        let packed2 = pack_dir(&src, &archive2).unwrap();
        assert_eq!(packed.sha256, packed2.sha256);
        assert!(verify_file_sha256(&archive, &packed.sha256).is_ok());
        assert!(verify_file_sha256(&archive, &"0".repeat(64)).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_path_traversal_and_escaping_symlinks() {
        let root = std::env::temp_dir().join(format!("autark-archive-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fn make_tar_zst(path: &Path, name: &str, data: &[u8], link: Option<&str>) {
            // Write a raw tar header so malicious names bypass tar::Builder's
            // own safety checks, then compress it with zstd.
            let mut h = Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            if let Some(target) = link {
                h.set_entry_type(EntryType::Symlink);
                h.set_size(0);
                let raw = &mut h.as_old_mut().linkname;
                raw.fill(0);
                raw[..target.len()].copy_from_slice(target.as_bytes());
            } else {
                h.set_entry_type(EntryType::Regular);
            }
            {
                let raw = &mut h.as_old_mut().name;
                raw.fill(0);
                raw[..name.len()].copy_from_slice(name.as_bytes());
            }
            h.set_cksum();
            let mut tar_bytes = Vec::new();
            tar_bytes.extend_from_slice(h.as_bytes());
            tar_bytes.extend_from_slice(data);
            while tar_bytes.len() % 512 != 0 {
                tar_bytes.push(0);
            }
            tar_bytes.extend_from_slice(&[0u8; 1024]);
            let compressed = zstd::encode_all(&tar_bytes[..], 1).unwrap();
            fs::write(path, compressed).unwrap();
        }

        let bad = root.join("bad.tar.zst");
        make_tar_zst(&bad, "../escape", b"x", None);
        assert!(matches!(extract_file(&bad, &root.join("out1")), Err(ArchiveError::UnsafePath(_))));
        make_tar_zst(&bad, "/abs", b"x", None);
        assert!(matches!(extract_file(&bad, &root.join("out2")), Err(ArchiveError::UnsafePath(_))));
        make_tar_zst(&bad, "bin/link", b"", Some("../../etc/passwd"));
        assert!(matches!(extract_file(&bad, &root.join("out3")), Err(ArchiveError::UnsafeLink(..))));
        make_tar_zst(&bad, "bin/abslink", b"", Some("/system/bin/sh"));
        assert!(matches!(extract_file(&bad, &root.join("out4")), Err(ArchiveError::UnsafeLink(..))));
        fs::remove_dir_all(&root).unwrap();
    }
}
