// macOS vnode notifications are hints. Every wake rechecks the file on disk.
use crate::watch::Targets;
use std::{
    collections::HashMap,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    ptr,
    time::Duration,
};

pub struct Queue {
    fd: OwnedFd,
    files: HashMap<PathBuf, ((u64, u64), File)>,
}

fn check(n: i32) -> io::Result<i32> {
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n)
    }
}
impl Queue {
    pub fn new() -> io::Result<Self> {
        let fd = unsafe { OwnedFd::from_raw_fd(check(libc::kqueue())?) };
        Ok(Self {
            fd,
            files: HashMap::new(),
        })
    }
    pub fn sync(&mut self, targets: Targets) -> io::Result<()> {
        self.files
            .retain(|path, (id, _)| targets.get(path) == Some(id));
        for (path, id) in targets {
            if self.files.contains_key(&path) {
                continue;
            }
            let f = match File::options()
                .read(true)
                .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW)
                .open(&path)
            {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                other => other?,
            };
            let ev = libc::kevent {
                ident: f.as_raw_fd() as usize,
                filter: libc::EVFILT_VNODE,
                flags: libc::EV_ADD | libc::EV_CLEAR,
                fflags: libc::NOTE_WRITE
                    | libc::NOTE_DELETE
                    | libc::NOTE_RENAME
                    | libc::NOTE_REVOKE
                    | libc::NOTE_ATTRIB,
                data: 0,
                udata: ptr::null_mut(),
            };
            unsafe {
                check(libc::kevent(
                    self.fd.as_raw_fd(),
                    &ev,
                    1,
                    ptr::null_mut(),
                    0,
                    ptr::null(),
                ))?;
            }
            self.files.insert(path, (id, f));
        }
        Ok(())
    }
    fn drain(&self, active: Option<&Path>) -> io::Result<bool> {
        let current = active
            .and_then(|p| self.files.get(p))
            .map(|(_, f)| f.as_raw_fd());
        let mut events: [libc::kevent; 64] = unsafe { std::mem::zeroed() };
        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let n = unsafe {
            check(libc::kevent(
                self.fd.as_raw_fd(),
                ptr::null(),
                0,
                events.as_mut_ptr(),
                64,
                &timeout,
            ))?
        };
        Ok(events[..n as usize].iter().any(|e| {
            Some(e.ident as i32) != current
                || e.fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE) != 0
        }))
    }
}

#[derive(Default)]
pub struct Wake {
    pub control: bool,
    pub file: bool,
    pub scan: bool,
}

pub fn wait(
    control: RawFd,
    q: Option<&Queue>,
    active: Option<&Path>,
    duration: Duration,
) -> io::Result<Wake> {
    let mut fds = [
        libc::pollfd {
            fd: control,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: q.map_or(-1, |q| q.fd.as_raw_fd()),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let ms = duration.as_nanos().div_ceil(1_000_000) as i32;
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), if q.is_some() { 2 } else { 1 }, ms) };
    if rc < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
        return Ok(Wake::default());
    }
    check(rc)?;
    let file = fds[1].revents != 0;
    Ok(Wake {
        control: fds[0].revents != 0,
        file,
        scan: file && q.unwrap().drain(active)?,
    })
}
