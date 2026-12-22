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
