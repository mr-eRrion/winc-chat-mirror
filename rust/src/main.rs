mod chat;
mod events;
mod reader;
mod render;
mod storage;
mod watch;
#[cfg(test)]
include!("tests.rs");

use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Error, ErrorKind, Read, Write},
    os::unix::{
        io::AsRawFd,
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};
use storage::{Publisher, invalid, load, lock, save, target};
use watch::Watch;

#[derive(Parser)]
#[command(
    version,
    about = "只读 Codex、Claude Code、Antigravity 和 Gemini 会话，生成 Markdown 预览"
)]
struct Cli {
    #[arg(long, global = true, default_value = ".")]
    cwd: PathBuf,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    Watch(Options),
    Status,
    Stop,
    Mode {
        #[arg(value_parser=["reverse","chronological","latest","next"])]
        order: String,
    },
    Archive {
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args)]
struct Options {
    /// 锁定指定日志，不自动切换
    #[arg(long)]
    session: Option<PathBuf>,
    /// 启动时先读指定工作区日志，随后仍自动跟随新提问
    #[arg(long, conflicts_with = "session")]
    initial_session: Option<PathBuf>,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long,default_value="workspace",value_parser=["workspace","global"])]
    scope: String,
    #[arg(long,default_value="reverse",value_parser=["reverse","chronological","latest"])]
    order: String,
    #[arg(long,default_value="hide",value_parser=["hide","summary"])]
    tools: String,
    #[arg(long,default_value="event",value_parser=["poll","event"])]
    schedule: String,
    /// 事件模式连续发布的最小间隔（100、200、400 ms）
    #[arg(long,default_value_t=200,value_parser=parse_interval)]
    interval: u64,
    #[arg(long)]
    background: bool,
    #[arg(skip)]
    cwd: PathBuf,
}
fn parse_interval(s: &str) -> Result<u64, String> {
    match s {
        "100" => Ok(100),
        "200" => Ok(200),
        "400" => Ok(400),
        _ => Err("仅支持 100、200、400".into()),
    }
}
impl Options {
    fn filter(&self) -> chat::Filter<'_> {
        chat::Filter {
            cwd: &self.cwd,
            locked: self.session.is_some(),
            global: self.scope == "global",
            summary: self.tools == "summary",
        }
    }
    fn config(&self) -> Value {
        json!({"out":self.out,"scope":self.scope,"order":self.order,"session":self.session,
          "tools":self.tools,"schedule":self.schedule,"interval":self.interval})
    }
}

const SOCKET: &str = "control.sock";
const INSTANCE: &str = "instance.lock";
const STATE: &str = "state.json";
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn terminate(_: i32) {
    STOP.store(true, Ordering::Relaxed)
}

fn describe(info: &Value) -> String {
    let mut s = info["status"].as_str().unwrap_or("").to_owned();
    for (key, label) in [
        ("pid", "PID"),
        ("scope", "范围"),
        ("source", "来源"),
        ("out", "输出"),
        ("order", "顺序"),
        ("schedule", "调度"),
        ("published", "最近发布"),
        ("skipped", "跳过记录"),
        ("diagnostic", "诊断"),
        ("error", "错误"),
    ] {
        let v = &info[key];
        if v.is_null() || v == "" {
            continue;
        }
        s += &format!(
            "\n{label}  {}",
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        );
    }
    s
}

fn control(verb: &str, config: Option<Value>) -> io::Result<String> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if lock(Path::new(INSTANCE))?.is_some() {
            if config.is_some() || !matches!(verb, "status" | "stop") {
                return Err(Error::other("实例未运行"));
            }
            let mut last = load(Path::new(STATE));
            last["status"] = json!("已停止");
            return Ok(describe(&last));
        }
        if let Ok(mut s) = UnixStream::connect(SOCKET) {
            s.set_read_timeout(Some(Duration::from_secs(5)))?;
            s.write_all(verb.as_bytes())?;
            s.shutdown(std::net::Shutdown::Write)?;
            let info: Value =
                serde_json::from_reader(s).map_err(|_| Error::other("控制请求未完成"))?;
            if let Some(config) = config
                && info["config"] != config
            {
                let diff = config
                    .as_object()
                    .unwrap()
                    .keys()
                    .filter(|k| config[*k] != info["config"][*k])
                    .cloned()
                    .collect::<Vec<_>>();
                return Err(Error::other(format!(
                    "启动配置冲突 {}，请先 stop",
                    diff.join(", ")
                )));
            }
            if verb != "status" && info["write_failed"] == true {
                return Err(Error::other(info["error"].to_string()));
            }
            return Ok(describe(&info));
        }
        sleep(Duration::from_millis(20))
    }
    Err(Error::other("实例锁仍占用，控制超时"))
}

fn background() -> io::Result<()> {
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(env::args_os().skip(1).filter(|a| a != "--background"))
        .env("WINC_RS_CHILD", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = cmd.spawn()?;
    let mut data = String::new();
    child.stdout.take().unwrap().read_to_string(&mut data)?;
    if data.is_empty() {
        let result = child.wait_with_output()?;
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
        std::process::exit(result.status.code().unwrap_or(1))
    }
    print!("{data}");
    Ok(())
}

fn serve(mut watch: Watch, home: &Path) -> io::Result<()> {
    let Some(instance) = lock(Path::new(INSTANCE))? else {
        println!("{}", control("status", Some(watch.opts.config()))?);
        return Ok(());
    };
    let Some(output) = lock(&watch.publisher.receipt.with_extension("lock"))? else {
        return Err(Error::other("其他工作区正在使用此输出"));
    };
    // Guard against a still-running legacy writer during cutover. New installs
    // never create a Python cache.
    let legacy = home.join(".cache/winc-chat-mirror");
    let python_lock = if legacy.exists()
        && !watch
            .publisher
            .path
            .starts_with(watch.publisher.receipt.parent().unwrap())
    {
        if !legacy.symlink_metadata()?.is_dir() {
            return Err(invalid("缓存目录不安全"));
        }
        Some(
            lock(&legacy.join(format!("out-{}.lock", storage::key(&watch.publisher.path))))?
                .ok_or_else(|| Error::other("Python 正在使用此输出"))?,
        )
    } else {
        None
    };
    watch.publisher.check()?;
    if Path::new(SOCKET).try_exists()? {
        fs::remove_file(SOCKET)?
    }
    let socket = UnixListener::bind(SOCKET)?;
    unsafe {
        libc::signal(libc::SIGINT, terminate as *const () as usize);
        libc::signal(libc::SIGTERM, terminate as *const () as usize);
    }
    watch.update(true)?;
    let targets = watch.scan(true)?;
    let mut queue = None;
    if watch.events() {
        match events::Queue::new().and_then(|mut q| {
            q.sync(targets)?;
            Ok(q)
        }) {
            Ok(q) => queue = Some(q),
            Err(e) => watch.fallback = format!("文件事件不可用，已回退 · {e}"),
        }
    }
    watch.flush(false);
    if !watch.failure.is_empty() {
        return Err(Error::other(watch.failure));
    }
    let mut last = watch.status();
    save(Path::new(STATE), &last)?;
    println!("{}", describe(&last));
    io::stdout().flush()?;
    if env::var_os("WINC_RS_CHILD").is_some() {
        unsafe {
            libc::dup2(0, 1);
            libc::dup2(0, 2);
        }
    }

    let mut tick = Instant::now() + Duration::from_millis(200);
    let mut scan = Instant::now() + Duration::from_secs(2);
    let mut reply = None;
    while !STOP.load(Ordering::Relaxed) {
        let until = if watch.events() {
            watch.due.unwrap_or(scan).min(scan)
        } else {
            tick.min(scan)
        };
        let wake = match events::wait(
            socket.as_raw_fd(),
            queue.as_ref(),
            watch.current.as_deref(),
            until.saturating_duration_since(Instant::now()),
        ) {
            Ok(w) => w,
            Err(e) if queue.is_some() => {
                queue = None;
                watch.fallback = format!("文件事件失败，已回退 · {e}");
                continue;
            }
            Err(e) => return Err(e),
        };
        let now = Instant::now();
        let mut request = None;
        let mut mode = None;
        if wake.control {
            let (mut client, _) = socket.accept()?;
            client.set_read_timeout(Some(Duration::from_millis(250)))?;
            client.set_write_timeout(Some(Duration::from_secs(1)))?;
            let mut verb = String::new();
            if (&mut client).take(32).read_to_string(&mut verb).is_ok() {
                match verb.as_str() {
                    "stop" => {
                        reply = Some(client);
                        break;
                    }
                    "status" => request = Some(client),
                    "next" | "reverse" | "chronological" | "latest" => {
                        mode = Some(verb);
                        request = Some(client)
                    }
                    _ => (),
                }
            }
        }
        let poll = !watch.events() && now >= tick;
        if poll {
            tick = now + Duration::from_millis(200)
        }
        let rescan = wake.scan || now >= scan;
        if wake.file || poll || rescan || mode.is_some() {
            watch.update(false)?
        }
        if rescan {
            if now >= scan {
                scan = now + Duration::from_secs(2)
            }
            let targets = watch.scan(false)?;
            if let Some(q) = &mut queue
                && let Err(e) = q.sync(targets)
            {
                queue = None;
                watch.fallback = format!("文件事件失败，已回退 · {e}");
            }
        }
        if let Some(next) = mode {
            watch.order = if next == "next" {
                match watch.order.as_str() {
                    "reverse" => "chronological",
                    "chronological" => "latest",
                    _ => "reverse",
                }
                .into()
            } else {
                next
            };
            watch.flush(true)
        } else if wake.file || poll || watch.events() || rescan {
            watch.flush(false)
        }
        let state = watch.status();
        if state != last {
            save(Path::new(STATE), &state)?;
            last = state;
        }
        if let Some(client) = request {
            let _ = serde_json::to_writer(client, &last);
        }
    }
    watch.update(false)?;
    watch.flush(true);
    let mut info = watch.status();
    info["status"] = json!("已停止");
    save(Path::new(STATE), &info)?;
    fs::remove_file(SOCKET)?;
    drop((socket, output, python_lock, instance));
    if let Some(client) = reply {
        let _ = serde_json::to_writer(client, &info);
    }
    if !watch.failure.is_empty() {
        return Err(Error::other(watch.failure));
    }
    Ok(())
}

fn run(cli: Cli) -> io::Result<()> {
    if matches!(&cli.command,Action::Watch(o) if o.background) {
        return background();
    }
    let cwd = cli
        .cwd
        .canonicalize()
        .map_err(|_| invalid("工作区不存在"))?;
    if !cwd.is_dir() {
        return Err(invalid("工作区不存在"));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("缺少 HOME"))?
        .canonicalize()?;
    let roots = watch::roots(&home)?;
    let cache = home.join(".cache/winc-chat-mirror-rs");
    storage::private(&cache)?;
    let dir = cache.join(storage::key(&cwd));
    storage::private(&dir)?;
    // Relative socket name avoids the short sockaddr_un path limit on macOS.
    env::set_current_dir(&dir)?;
    let output = |name: &Path| -> io::Result<PathBuf> {
        let path = target(&cwd, name)?;
        if path.starts_with(home.join(".cache/winc-chat-mirror"))
            || path.starts_with(&cache)
                && (path.parent() != Some(&dir) || path.extension().is_none_or(|s| s != "md"))
        {
            return Err(invalid("缓存内仅可写本工作区的 Markdown 文件"));
        }
        Ok(path)
    };
    match cli.command {
        Action::Watch(mut opts) => {
            let path = output(&opts.out.unwrap_or_else(|| dir.join("live-chat.md")))?;
            if let Some(input) = opts.session.as_mut().or(opts.initial_session.as_mut()) {
                let log = target(&cwd, input)?;
                if !log.is_file() || log == path {
                    return Err(invalid("请指定存在且与输出不同的日志文件"));
                }
                *input = log
            }
            opts.out = Some(path.clone());
            opts.cwd = cwd;
            serve(Watch::new(opts, Publisher::new(path, &cache), roots), &home)?
        }
        Action::Archive { out } => {
            let name = out
                .or_else(|| load(Path::new(STATE))["out"].as_str().map(PathBuf::from))
                .ok_or_else(|| invalid("尚无登记的镜像"))?;
            println!(
                "{}",
                Publisher::new(output(&name)?, &cache).archive()?.display()
            );
        }
        Action::Mode { order } => println!("{}", control(&order, None)?),
        Action::Stop => println!("{}", control("stop", None)?),
        Action::Status => println!("{}", control("status", None)?),
    }
    Ok(())
}
fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("{e}");
        std::process::exit(if e.kind() == ErrorKind::InvalidInput {
            2
        } else {
            1
        })
    }
}
