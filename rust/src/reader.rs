use crate::chat::{Chat, Filter};
use crate::storage::invalid;
use serde_json::Value;
use std::{
    fs::{File, Metadata},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Version {
    pub identity: (u64, u64),
    pub size: u64,
    pub modified: (i64, i64),
    changed: (i64, i64),
}
impl From<&Metadata> for Version {
    fn from(m: &Metadata) -> Self {
        Self {
            identity: (m.dev(), m.ino()),
            size: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}
impl Version {
    pub fn wall(self) -> f64 {
        self.modified.0 as f64 + self.modified.1 as f64 * 1e-9
    }
}

#[derive(Default)]
pub struct Reader {
    pub chat: Chat,
    pub version: Option<Version>,
    pending: Vec<u8>,
    tail: Vec<u8>,
    pub records: usize,
}

impl Reader {
    pub fn complete_bytes(&self) -> u64 {
        self.version.unwrap_or_default().size - self.pending.len() as u64
    }

    pub fn read(&mut self, path: &Path, filter: &Filter) -> io::Result<bool> {
        self.records = 0;
        let mut file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let m = file.metadata()?;
        if !m.is_file() {
            return Err(invalid("日志必须是普通文件"));
        }
        let v = Version::from(&m);
        if Some(v) == self.version {
            return Ok(false);
        }
        if path.extension().is_some_and(|ext| ext == "json") {
            // A snapshot has no newline or byte cursor. Commit only a complete version.
            let row: Value = serde_json::from_reader(BufReader::new((&mut file).take(v.size)))
                .map_err(|_| invalid("快照不完整，等待重试"))?;
            if !row["messages"].is_array() || Version::from(&file.metadata()?) != v {
                return Err(invalid("无效或正在变化的 Gemini 快照"));
            }
            let mut chat = Chat::default();
            chat.feed(path, &row, 0, filter).map_err(invalid)?;
            if chat.agent != "gemini" {
                return Err(invalid("无法识别快照"));
            }
            *self = Self {
                chat,
                version: Some(v),
                records: 1,
                ..Self::default()
            };
            return Ok(true);
        }
        let old = self.version.unwrap_or_default();
        let mut probe = [0; 128];
        let k = self.tail.len();
        let append = old.identity == v.identity && v.size > old.size && {
            file.seek(SeekFrom::Start(old.size - k as u64))?;
            file.read_exact(&mut probe[..k])?;
            self.tail == probe[..k]
        };
        if !append {
            file.rewind()?;
            let mut fresh = Self::default();
            fresh.consume(path, file, 0, v, filter)?;
            *self = fresh;
            return Ok(true);
        }
        if self.chat.agent == "agy" {
            self.chat.recheck_agy(path, filter).map_err(invalid)?;
        }
        let revision = self.chat.revision;
        self.consume(path, file, old.size, v, filter)?;
        Ok(self.chat.revision != revision)
    }

    fn consume(
        &mut self,
        path: &Path,
        file: File,
        mut offset: u64,
        v: Version,
        f: &Filter,
    ) -> io::Result<()> {
        let mut input = BufReader::new(file.take(v.size - offset));
        let mut line = std::mem::take(&mut self.pending);
        while offset < v.size {
            let start = offset - line.len() as u64;
            let n = input.read_until(b'\n', &mut line)?;
            if n == 0 {
                return Err(io::Error::other("读取期间日志被截断"));
            }
            offset += n as u64;
            let end = &line[line.len() - n.min(128)..];
            self.tail
                .drain(..(self.tail.len() + end.len()).saturating_sub(128));
            self.tail.extend_from_slice(end);
            if !line.ends_with(b"\n") {
                self.pending = line;
                break;
            }
            self.records += 1;
            match serde_json::from_slice::<Value>(&line) {
                Ok(row) if row.is_object() => {
                    self.chat.feed(path, &row, start, f).map_err(invalid)?
                }
                _ => self.chat.bad(start, "无效 JSON"),
            }
            line.clear();
        }
        if !self.chat.identified() && self.records > 0 {
            return Err(invalid("无法识别日志格式"));
        }
        self.version = Some(v);
        Ok(())
    }
}
