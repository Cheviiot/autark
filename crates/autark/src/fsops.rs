//! Local filesystem helpers for the Files tool (listing, copy/move/delete,
//! archive create/extract).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<u64>,
}

pub fn list_local(dir: &Path, show_hidden: bool) -> io::Result<Vec<FileEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let (meta, is_symlink) = match fs::symlink_metadata(&path) {
            Ok(m) => {
                let link = m.file_type().is_symlink();
                if link {
                    match fs::metadata(&path) {
                        Ok(target) => (target, true),
                        Err(_) => (m, true),
                    }
                } else {
                    (m, false)
                }
            }
            Err(_) => continue,
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        out.push(FileEntry {
            name,
            path,
            is_dir: meta.is_dir(),
            is_symlink,
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified,
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

pub fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut idx = 0;
    while value >= 1024.0 && idx + 1 < units.len() {
        value /= 1024.0;
        idx += 1;
    }
    format!("{value:.1} {}", units[idx])
}

/// Pick a destination path that does not overwrite an existing sibling.
pub fn unique_destination(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 1..10_000 {
        let new_name = match ext {
            Some(ext) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
            _ => format!("{name} ({n})"),
        };
        let candidate = dir.join(new_name);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    dir.join(format!("{name}.copy"))
}

pub fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        #[cfg(unix)]
        {
            let _ = fs::remove_file(dst);
            std::os::unix::fs::symlink(target, dst)?;
        }
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        let _ = fs::set_permissions(dst, meta.permissions());
        Ok(())
    }
}

pub fn remove_any(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Create an archive from a file or directory.  `.zip` creates a ZIP archive,
/// anything else creates a deterministic `.tar.zst`.
pub fn create_archive(src: &Path, archive: &Path) -> io::Result<()> {
    if let Some(parent) = archive.parent() {
        fs::create_dir_all(parent)?;
    }
    if archive.extension().and_then(|e| e.to_str()) == Some("zip") {
        create_zip(src, archive)
    } else {
        create_tar_zst(src, archive)
    }
}

fn create_zip(src: &Path, archive: &Path) -> io::Result<()> {
    let file = File::create(archive)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let base = src
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("archive"));
    if src.is_dir() {
        add_zip_dir(&mut zip, src, &base, options)?;
    } else {
        zip.start_file(base.to_string_lossy(), options)?;
        let mut f = File::open(src)?;
        io::copy(&mut f, &mut zip)?;
    }
    zip.finish()?;
    Ok(())
}

fn add_zip_dir(
    zip: &mut zip::ZipWriter<File>,
    dir: &Path,
    prefix: &Path,
    options: zip::write::SimpleFileOptions,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = prefix.join(entry.file_name());
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            zip.add_directory(rel.to_string_lossy(), options)?;
            add_zip_dir(zip, &path, &rel, options)?;
        } else if meta.is_file() {
            zip.start_file(rel.to_string_lossy(), options)?;
            let mut f = File::open(&path)?;
            io::copy(&mut f, zip)?;
        }
    }
    Ok(())
}

fn create_tar_zst(src: &Path, archive: &Path) -> io::Result<()> {
    let parent = src.parent().unwrap_or(Path::new("."));
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "нет имени файла"))?;
    let file = File::create(archive)?;
    let enc = zstd::stream::write::Encoder::new(file, 9)?;
    let mut builder = tar::Builder::new(enc);
    builder.follow_symlinks(false);
    if src.is_dir() {
        builder.append_dir_all(name, src)?;
    } else {
        builder.append_path_with_name(src, name)?;
    }
    let enc = builder.into_inner()?;
    enc.finish()?;
    let _ = parent;
    Ok(())
}

/// Extract a `.zip` or `.tar.zst` archive into `dest` (created if needed).
pub fn extract_archive(archive: &Path, dest: &Path) -> io::Result<()> {
    let name = archive.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else if name.ends_with(".tar.zst") || name.ends_with(".tzst") {
        let bytes = fs::read(archive)?;
        autark_pkg::archive::extract_bytes(&bytes, dest)
            .map(|_| ())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "поддерживаются архивы .zip и .tar.zst",
        ))
    }
}

fn extract_zip(archive: &Path, dest: &Path) -> io::Result<()> {
    let file = File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)?;
    fs::create_dir_all(dest)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "небезопасный путь в zip-архиве",
            ));
        };
        let out_path = dest.join(enclosed);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o777));
            }
        }
    }
    Ok(())
}

/// Read a UTF-8 text preview (bounded) for the Files tool.
pub fn preview_text(path: &Path, max_bytes: usize) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Write bytes to a file, creating parents.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = File::create(path)?;
    f.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("autark-fsops-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn lists_hidden_and_sorts_dirs_first() {
        let root = temp("list");
        fs::create_dir(root.join("zdir")).unwrap();
        fs::write(root.join("afile"), b"hello").unwrap();
        fs::write(root.join(".hidden"), b"x").unwrap();
        let entries = list_local(&root, false).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["zdir", "afile"]
        );
        let all = list_local(&root, true).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].name, "zdir");
        assert!(all[0].is_dir);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copies_and_removes_recursively() {
        let root = temp("copy");
        let src = root.join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/file.txt"), b"data").unwrap();
        let dst = root.join("dst");
        copy_recursive(&src, &dst).unwrap();
        assert_eq!(fs::read(dst.join("sub/file.txt")).unwrap(), b"data");
        let unique = unique_destination(&root, "src");
        assert_eq!(unique.file_name().unwrap(), "src (1)");
        remove_any(&src).unwrap();
        assert!(!src.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn creates_and_extracts_zip_and_tar_zst() {
        let root = temp("arch");
        let src = root.join("project");
        fs::create_dir_all(src.join("dir")).unwrap();
        fs::write(src.join("dir/a.txt"), b"alpha").unwrap();
        fs::write(src.join("b.txt"), b"beta").unwrap();
        for (archive_name, out_dir) in [("out.zip", "unzip"), ("out.tar.zst", "untar")] {
            let archive = root.join(archive_name);
            create_archive(&src, &archive).unwrap();
            let dest = root.join(out_dir);
            extract_archive(&archive, &dest).unwrap();
            // zip/tar preserve the top-level directory name.
            assert_eq!(fs::read(dest.join("project/dir/a.txt")).unwrap(), b"alpha");
            assert_eq!(fs::read(dest.join("project/b.txt")).unwrap(), b"beta");
        }
        assert!(extract_archive(&root.join("nope.rar"), &root.join("x")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
