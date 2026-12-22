#[test]
fn fixture() {
    let path = std::path::Path::new("../tests/fixtures/codex.jsonl");
    let f = chat::Filter {
        cwd: path,
        locked: true,
        global: true,
        summary: false,
    };
    let mut r = reader::Reader::default();
    r.read(path, &f).unwrap();
    render::prepare(&mut r.chat, "reverse", std::time::Instant::now());
    assert_eq!(
        render::page(&r.chat, "reverse"),
        include_str!("../../tests/fixtures/reverse.md")
    );
}

#[test]
fn agy_prefers_full_transcript_even_when_it_arrives_late() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("agy test #1");
    let logs = home.join(".gemini/antigravity-cli/brain/main/.system_generated/logs");
    fs::create_dir_all(&logs).unwrap();
    let short = logs.join("transcript.jsonl");
    let full = logs.join("transcript_full.jsonl");
    let db = home.join(".gemini/antigravity-cli/conversation_summaries.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE conversation_summaries (
             conversation_id TEXT, workspace_uris TEXT, parent_conversation_id TEXT, nesting_depth INTEGER
         );
         INSERT INTO conversation_summaries VALUES ('main', '[\"file:///work/project\"]', '', 0);",
    )
    .unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let question = json!({"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT",
        "created_at":now-1,"content":"<USER_REQUEST>问题</USER_REQUEST>隐藏元数据"});
    let log = |text: &str| {
        let answer = json!({"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL",
            "created_at":now,"status":"DONE","content":text,"thinking":"隐藏推理"});
        format!("{question}\n{answer}\n")
    };
    let out = home.join("live.md");
    let start = || {
        let Action::Watch(mut opts) = Cli::parse_from(["mirror", "watch"]).command else {
            unreachable!()
        };
        opts.cwd = PathBuf::from("/work/project");
        let mut w = Watch::new(
            opts,
            Publisher::new(out.clone(), &home),
            vec![watch::agy_root(&home)],
        );
        w.scan(true).unwrap();
        w.flush(true);
        w
    };
    fs::write(&short, log("开头<truncated 6697 bytes>末尾")).unwrap();
    let mut w = start();
    assert_eq!(w.current.as_ref(), Some(&short));
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    drop(conn);
    for ext in ["db-wal", "db-shm"] {
        let sidecar = db.with_extension(ext);
        if sidecar.exists() {
            fs::remove_file(sidecar).unwrap();
        }
    }
    fs::write(&full, format!("{question}\n")).unwrap();
    w.scan(false).unwrap();
    assert_eq!(w.current.as_ref(), Some(&short));
    let body = format!("开头{}!末尾", "中".repeat(2232));
    fs::write(&full, log(&body)).unwrap();
    w.scan(false).unwrap();
    w.flush(true);
    let check = |watcher: &Watch| {
        assert_eq!(watcher.current.as_ref(), Some(&full));
        let page = fs::read_to_string(&out).unwrap();
        assert_eq!(page.matches(&body).count(), 1);
        assert!(!page.contains("truncated") && !page.contains("隐藏"));
    };
    check(&w);
    check(&start());
    fs::remove_file(&short).unwrap();
    check(&start());
}

#[test]
fn incremental_replay() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let filter = chat::Filter {
        cwd: Path::new("/"),
        locked: true,
        global: false,
        summary: false,
    };
    let mut r = reader::Reader::default();
    writeln!(
        file,
        "{}",
        json!({"type":"session_meta","payload":{"cwd":"/"}})
    )
    .unwrap();
    for i in 0..5001 {
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"user_message","message":i.to_string()}})
        )
        .unwrap();
    }
    assert!(r.read(file.path(), &filter).unwrap());
    assert_eq!(r.records, 5002);
    writeln!(
        file,
        "{}",
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"答"}})
    )
    .unwrap();
    assert!(r.read(file.path(), &filter).unwrap());
    assert_eq!(r.records, 1);
    assert_eq!(r.chat.turns[5000].answers[0].text, "答");
    assert!(!r.read(file.path(), &filter).unwrap());
    assert_eq!(r.records, 0);
}

#[test]
fn late_correction_does_not_steal_stream() {
    let mut chat = chat::Chat::default();
    let filter = chat::Filter {
        cwd: Path::new("/"),
        locked: true,
        global: false,
        summary: false,
    };
    chat.feed(Path::new("fixture"),
        &json!({"type":"session_meta","payload":{"cwd":"/"}}),
        0,
        &filter,
    )
    .unwrap();
    let rows = [
        json!({"type":"user_message","message":"问一"}),
        json!({"type":"agent_message","message_id":"a","message":"旧答"}),
        json!({"type":"user_message","message":"问二"}),
        json!({"type":"agent_message_delta","message_id":"b","delta":"片段"}),
        json!({"type":"agent_message","message_id":"a","message":"修订"}),
        json!({"type":"agent_message_delta","message_id":"a","delta":"迟到"}),
        json!({"type":"agent_message","message_id":"final-b","message":"完整"}),
        json!({"type":"agent_message","message_id":"final-b","message":"定稿"}),
    ];
    for (i, payload) in rows.iter().enumerate() {
        chat.feed(Path::new("fixture"),
            &json!({"type":"event_msg","payload":payload}),
            i as u64 + 1,
            &filter,
        )
        .unwrap();
    }
    assert_eq!(chat.turns.len(), 2);
    for (t, text) in chat.turns.iter().zip(["修订", "定稿"]) {
        assert_eq!(t.answers.len(), 1);
        assert_eq!(t.answers[0].text, text);
    }
}

#[test]
fn interrupted_publish_accepts_only_the_two_registered_versions() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("test.md");
    let mut writer = Publisher::new(path.clone(), &root);
    let old = format!("{}旧", render::MARKER);
    let new = format!("{}新", render::MARKER);
    writer.publish(&old).unwrap();
    let mut receipt = load(&writer.receipt);
    receipt["pending"] = json!(format!("{:x}", Sha256::digest(new.as_bytes())));
    save(&writer.receipt, &receipt).unwrap();
    for valid in [old, new] {
        fs::write(&path, valid).unwrap();
        assert!(
            Publisher::new(path.clone(), &root)
                .check()
                .unwrap()
                .is_some()
        );
    }
    fs::write(&path, format!("{}手改", render::MARKER)).unwrap();
    assert!(writer.publish("替换").is_err());
    assert!(fs::read_to_string(&path).unwrap().ends_with("手改"));
}
