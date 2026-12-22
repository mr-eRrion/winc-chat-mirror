use crate::{reader::Version, render::MARKER};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions, Permissions, TryLockError},
    io::{self, Error, ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn invalid(s: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, s.into())
}

pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    let mut base = PathBuf::new();
    for component in path.components() {
        use std::path::Component::*;
        match component {
            ParentDir => {
                base.pop();
            }
            CurDir => (),
            _ => {
                base.push(component);
                match base.symlink_metadata() {
                    Ok(m) if m.is_symlink() => base = base.canonicalize()?,
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                    _ => (),
                }
            }
        }
    }
    Ok(base)
}

pub fn target(cwd: &Path, name: &Path) -> io::Result<PathBuf> {
    let raw = cwd.join(name);
    let path = resolve(raw.parent().ok_or_else(|| invalid("请指定文件"))?)?
        .join(raw.file_name().ok_or_else(|| invalid("请指定文件"))?);
    match path.symlink_metadata() {
        Ok(m) if !m.is_file() => Err(invalid(format!("请选择普通文件 {}", path.display()))),
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(path),
    }
}

pub fn private(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::getuid() } {
        return Err(invalid("缓存目录不安全"));
    }
    if m.mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, Permissions::from_mode(0o700))?
    }
    Ok(())
}

pub fn lock(path: &Path) -> io::Result<Option<File>> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

pub fn key(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
pub fn load(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}
pub fn save(path: &Path, value: &Value) -> io::Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.persist(path)?;
    Ok(())
}

fn local_time() -> String {
    // localtime_r uses the system's local timezone including DST.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        )
    }
}

pub struct Publisher {
    pub path: PathBuf,
    pub receipt: PathBuf,
    pub last: Value,
}
impl Publisher {
    pub fn new(path: PathBuf, cache: &Path) -> Self {
        let receipt = cache.join(format!("out-{}.json", key(&path)));
        let last = load(&receipt)["published"].clone();
        Self {
            path,
            receipt,
            last,
        }
    }
    fn verified(&self, body: bool) -> io::Result<(String, Vec<u8>)> {
        let mut f = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)?;
        if !f.metadata()?.is_file() {
            return Err(invalid("镜像不是普通文件"));
        }
        let mut digest = Sha256::new();
        let mut prefix = vec![0; MARKER.len()];
        let marked = f.read_exact(&mut prefix).is_ok() && prefix == MARKER.as_bytes();
        digest.update(prefix);
        let mut data = Vec::new();
        if body {
            f.read_to_end(&mut data)?;
            digest.update(&data)
        } else {
            io::copy(&mut f, &mut digest)?;
        }
        let hash = format!("{:x}", digest.finalize());
        let r = load(&self.receipt);
        if !marked || r["path"] != json!(self.path) || (r["digest"] != hash && r["pending"] != hash)
        {
            return Err(invalid(format!(
                "镜像已修改或缺少登记，请另存或换路径 {}",
                self.path.display()
            )));
        }
        Ok((hash, data))
    }

    pub fn check(&self) -> io::Result<Option<(Version, String)>> {
        match self.path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
            Ok(m) if m.is_file() => self
                .verified(false)
                .map(|(hash, _)| Some((Version::from(&m), hash))),
            _ => Err(invalid("镜像不是普通文件，请另存或换路径")),
        }
    }
    pub fn publish(&mut self, text: &str) -> io::Result<bool> {
        let dir = self.path.parent().unwrap();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        if dir.canonicalize()? != dir {
            return Err(invalid("输出目录已改变"));
        }
        let (original, old) = self.check()?.unzip();
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        if old.as_ref() == Some(&hash) {
            return Ok(false);
        }
        let mut tmp = NamedTempFile::new_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        // A crash on either side of the rename leaves a verifiable document.
        save(
            &self.receipt,
            &json!({"path":self.path,"digest":old,"pending":hash,"published":self.last}),
        )?;
        if let Some(version) = original {
            // Don't replace an edit made while hashing or staging a large page.
            if Version::from(&self.path.symlink_metadata()?) != version {
                return Err(invalid("发布期间镜像已修改，请另存或换路径"));
            }
            tmp.persist(&self.path)?;
        } else {
            tmp.persist_noclobber(&self.path)?;
        }
        self.last = json!(local_time());
        save(
            &self.receipt,
            &json!({"path":self.path,"digest":hash,"published":self.last}),
        )?;
        Ok(true)
    }

    pub fn archive(&self) -> io::Result<PathBuf> {
        let (_, data) = self.verified(true)?;
        if !data.starts_with(b"## Q") {
            return Err(invalid("没有已发布的对话可归档"));
        }
        let dir = self.path.parent().unwrap().join("archive");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        if dir.symlink_metadata()?.is_symlink() {
            return Err(invalid("归档目录不能是符号链接"));
        }
        let mut tmp = NamedTempFile::new_in(&dir)?;
        tmp.write_all(&data)?;
        let name = format!("live-chat-{}", local_time());
        for i in 0.. {
            let suffix = if i == 0 {
                String::new()
            } else {
                format!("-{i:02}")
            };
            let path = dir.join(format!("{name}{suffix}.md"));
            match tmp.persist_noclobber(&path) {
                Ok(_) => return Ok(path),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => tmp = e.file,
                Err(e) => return Err(e.error),
            }
        }
        unreachable!()
    }
}
