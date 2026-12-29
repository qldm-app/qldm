mod common;

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use common::{connect, start};
use qldm_ipc::{MAX_ANSWER, MAX_CALL, NewDownload, Reply, Request, pipe, pipe_name};
use serde_json::{Value, json};
use testkit::folder;

fn raw(data: &Path) -> File {
    pipe::connect(&pipe_name(data).unwrap(), Duration::from_secs(5)).unwrap()
}

fn say(pipe: &mut File, message: Value) {
    qldm_ipc::write(pipe, &message, MAX_ANSWER).unwrap();
}

fn hear(pipe: &mut File) -> Value {
    qldm_ipc::read(pipe, MAX_ANSWER).unwrap().expect("an answer")
}

fn greeted(data: &Path) -> File {
    let mut p = raw(data);
    say(
        &mut p,
        json!({ "protocol": { "major": 1, "minor": 99 }, "client": "newer", "extra": true }),
    );
    assert_eq!(hear(&mut p)["welcome"]["protocol"]["major"], 1);
    p
}

fn assert_dropped(pipe: &mut File, what: &str) {
    let mut b = [0];
    assert!(!matches!(pipe.read(&mut b), Ok(1..)), "{what}");
}

#[test]
fn versions_and_unknown_calls() {
    let data = folder("protocol", "calls");
    let _d = start(&data, None);
    let mut p = raw(&data);
    say(
        &mut p,
        json!({ "protocol": { "major": 2, "minor": 0 }, "client": "other" }),
    );
    assert_eq!(hear(&mut p)["error"]["code"], "version");
    assert_dropped(&mut p, "nothing follows");

    let mut p = greeted(&data);
    let cases = [
        (json!({ "id": 1, "method": "fly" }), "unknown_method"),
        (json!({ "id": 2, "method": "get", "params": { "id": "x" } }), "invalid"),
        (json!({ "id": 3, "method": "get" }), "invalid"),
        (json!({ "id": 4, "method": "get", "params": { "id": 77 } }), "not_found"),
        (
            json!({ "id": 5, "method": "move", "params": { "id": 1, "to": "sideways" } }),
            "invalid",
        ),
    ];
    for (call, code) in cases {
        say(&mut p, call.clone());
        let answer = hear(&mut p);
        assert_eq!(
            (&answer["id"], &answer["error"]["code"]),
            (&call["id"], &json!(code)),
            "{answer}"
        );
    }
    say(&mut p, json!({ "id": 6, "method": "status" }));
    assert_eq!(hear(&mut p)["ok"]["kind"], "status", "the connection still serves");
}

#[test]
fn a_client_that_talks_nonsense_is_dropped_alone() {
    let data = folder("protocol", "nonsense");
    let mut d = start(&data, None);
    let too_long = ((MAX_CALL + 1) as u32).to_le_bytes();
    let bad: [(&str, &[u8]); 4] = [
        ("too long", &too_long),
        ("as long as can be", &[0xff; 4]),
        ("not JSON", &[3, 0, 0, 0, b'{', b'{', 0xff]),
        ("not a call", &[2, 0, 0, 0, b'[', b']']),
    ];
    for (what, bytes) in bad {
        for mut p in [raw(&data), greeted(&data)] {
            p.write_all(bytes).unwrap();
            assert_dropped(&mut p, what);
        }
    }
    greeted(&data).write_all(&[9, 0, 0, 0, b'{']).unwrap();
    let _silent = [raw(&data), raw(&data), raw(&data)];
    let Reply::Status(s) = d.call(Request::Status) else {
        panic!()
    };
    assert_eq!(s.pid, d.process.id());
}

#[test]
fn many_clients_at_once_lose_nothing() {
    let data = folder("protocol", "many");
    let mut d = start(&data, None);
    let began = Instant::now();
    std::thread::scope(|scope| {
        for t in 0..24 {
            let data = &data;
            scope.spawn(move || {
                let mut c = connect(data).unwrap();
                for i in 0..5 {
                    let url = format!("http://127.0.0.1:9/{t}/{i}");
                    let new = NewDownload {
                        url: url.clone(),
                        dir: Some(data.to_path_buf()),
                        paused: true,
                        ..Default::default()
                    };
                    let Reply::Download(x) = c.call(Request::Add(Box::new(new))).unwrap() else {
                        panic!()
                    };
                    let Reply::Download(y) = c.call(Request::Get { id: x.id }).unwrap() else {
                        panic!()
                    };
                    assert_eq!((x.url, y.url), (url.clone(), url));
                }
            });
        }
    });
    println!("120 entries from 24 clients in {:?}", began.elapsed());
    d.kill();
    d = start(&data, None);
    let mut urls: Vec<String> = d.list().into_iter().map(|x| x.url).collect();
    urls.sort();
    urls.dedup();
    assert_eq!(urls.len(), 120);
}
