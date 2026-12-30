use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::thread;
use std::time::{Duration, Instant};

use qldm_engine::{Download, Phase, Request, Saved, part_of, state_of};
use testkit::{MB, Serve, Server, folder, noise, redirect, send_file, send_page, send_status};

fn request(url: String, dir: &Path) -> Request {
    Request {
        url,
        dir: dir.to_path_buf(),
        connections: 2,
        ..Default::default()
    }
}

fn until(d: &Download, bytes: usize) {
    let began = Instant::now();
    while d.status().done < bytes as u64 {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "no progress: {:?}",
            d.status()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[track_caller]
fn finished_as(d: &Download, body: &[u8]) {
    match d.wait().phase {
        Phase::Done(p) => assert!(
            std::fs::read(p).unwrap() == body,
            "the finished file is not the one on the server"
        ),
        other => panic!("not finished: {other:?}"),
    }
}

fn pause(d: &Download) {
    d.pause();
    assert_eq!(d.wait().phase, Phase::Paused);
}

fn signed(body: Arc<Vec<u8>>, generation: Arc<AtomicUsize>, rate: usize) -> Server {
    Server::start(move |asked, out| {
        let now = format!("/signed/{}/file.bin", generation.load(SeqCst));
        match asked.path.as_str() {
            "/file" => redirect(out, &now),
            p if p == now => send_file(
                asked,
                out,
                &body,
                Serve {
                    headers: "",
                    etag: Some("\"v\""),
                    rate,
                    cut_after: Some(MB),
                },
            ),
            _ => send_status(out, 403),
        }
    })
}

#[test]
fn a_signed_link_that_ran_out_is_looked_up_again_on_resume() {
    let (body, generation) = (Arc::new(noise(6 * MB, 1)), Arc::new(AtomicUsize::new(1)));
    let s = signed(body.clone(), generation.clone(), 4 * MB);
    let dir = folder("recovery", "signed-resume");
    let d = Download::start(request(s.url("/file"), &dir));
    until(&d, MB);
    pause(&d);
    generation.store(2, SeqCst);
    let kept = Saved::read(&state_of(&dir.join("file.bin"))).unwrap();
    assert_eq!(kept.url, s.url("/file"));
    assert!(kept.done() >= MB as u64);
    finished_as(
        &Download::continue_from(&state_of(&dir.join("file.bin")), Request::default()).unwrap(),
        &body,
    );
}

#[test]
fn a_signed_link_that_runs_out_meanwhile_is_looked_up_again() {
    let (body, generation) = (Arc::new(noise(8 * MB, 2)), Arc::new(AtomicUsize::new(1)));
    let s = signed(body.clone(), generation.clone(), 4 * MB);
    let dir = folder("recovery", "signed-running");
    let d = Download::start(request(s.url("/file"), &dir));
    until(&d, MB / 2);
    generation.store(2, SeqCst);
    finished_as(&d, &body);
}

#[test]
fn a_file_replaced_during_a_pause_is_not_mixed_when_the_server_names_no_versions() {
    let (old, new) = (noise(6 * MB, 3), Arc::new(noise(6 * MB, 4)));
    let replaced = Arc::new(AtomicBool::new(false));
    let (r, n) = (replaced.clone(), new.clone());
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            if r.load(SeqCst) { &n } else { &old },
            Serve {
                rate: 4 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "replaced");
    let d = Download::start(request(s.url("/a.bin"), &dir));
    until(&d, MB);
    pause(&d);
    replaced.store(true, SeqCst);
    d.resume();
    finished_as(&d, &new);
    assert_eq!(
        std::fs::read_dir(&*dir).unwrap().count(),
        1,
        "one file, and nothing left of the first try"
    );
}

#[test]
fn a_file_replaced_between_two_connections_is_not_mixed() {
    let (old, new) = (noise(6 * MB, 5), Arc::new(noise(6 * MB, 6)));
    let n = new.clone();
    let s = Server::start(move |asked, out| {
        let (body, etag) = if asked.n == 0 {
            (&old, "\"v1\"")
        } else {
            (&*n, "\"v2\"")
        };
        send_file(
            asked,
            out,
            body,
            Serve {
                etag: Some(etag),
                rate: 8 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "between");
    finished_as(&Download::start(request(s.url("/a.bin"), &dir)), &new);
}

#[test]
fn cookies_follow_a_redirect_on_their_site_and_nowhere_else() {
    let body = Arc::new(noise(MB, 7));
    let b = body.clone();
    let elsewhere = Server::start(move |asked, out| {
        if asked.headers.contains_key("cookie") {
            send_status(out, 400)
        } else {
            send_file(asked, out, &b, Serve::default())
        }
    });
    let (b, away) = (body.clone(), elsewhere.url("/away.bin"));
    let s =
        Server::start(
            move |asked, out| match (asked.path.as_str(), asked.headers.get("cookie").map(String::as_str)) {
                ("/get", Some("s=1")) => redirect(out, "/real.bin"),
                ("/leave", Some("s=1")) => redirect(out, &away),
                ("/real.bin", Some("s=1")) => send_file(asked, out, &b, Serve::default()),
                _ => send_status(out, 403),
            },
        );
    let dir = folder("recovery", "cookies");
    for path in ["/get", "/leave"] {
        finished_as(
            &Download::start(Request {
                cookie: Some("s=1".into()),
                ..request(s.url(path), &dir)
            }),
            &body,
        );
    }
}

#[test]
fn a_journal_without_its_part_file_starts_again() {
    let body = Arc::new(noise(6 * MB, 8));
    let b = body.clone();
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &b,
            Serve {
                etag: Some("\"v\""),
                rate: 4 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "no-part");
    let d = Download::start(request(s.url("/a.bin"), &dir));
    until(&d, 2 * MB);
    pause(&d);
    let target = dir.join("a.bin");
    std::fs::remove_file(part_of(&target)).unwrap();
    finished_as(
        &Download::continue_from(&state_of(&target), Request::default()).unwrap(),
        &body,
    );
}

#[test]
fn the_journal_is_there_from_the_start_and_keeps_no_secrets() {
    let body = noise(6 * MB, 9);
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &body,
            Serve {
                rate: MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "early");
    let d = Download::start(Request {
        cookie: Some("session=secret".into()),
        ..request(s.url("/a.bin"), &dir)
    });
    until(&d, 1);
    let journal = std::fs::read_to_string(state_of(&dir.join("a.bin"))).unwrap();
    assert!(!journal.contains("secret"));
    d.cancel();
    assert_eq!(d.wait().phase, Phase::Cancelled);
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
}

#[test]
fn a_sign_in_page_does_not_replace_what_was_fetched() {
    let body = Arc::new(noise(6 * MB, 10));
    let signed_out = Arc::new(AtomicBool::new(false));
    let (b, o) = (body.clone(), signed_out.clone());
    let s = Server::start(move |asked, out| {
        if o.load(SeqCst) {
            send_page(out, "<h1>Sign in</h1>")
        } else {
            send_file(
                asked,
                out,
                &b,
                Serve {
                    etag: Some("\"v\""),
                    rate: 4 * MB,
                    ..Default::default()
                },
            )
        }
    });
    let dir = folder("recovery", "sign-in");
    let d = Download::start(request(s.url("/a.bin"), &dir));
    until(&d, 2 * MB);
    pause(&d);
    let kept = d.status().done;
    signed_out.store(true, SeqCst);
    d.resume();
    assert!(matches!(d.wait().phase, Phase::Failed(e) if e.contains("web page")));
    assert_eq!(d.status().done, kept);
    signed_out.store(false, SeqCst);
    d.resume();
    finished_as(&d, &body);
}

#[test]
fn a_server_farm_that_disagrees_about_the_version_gets_one_connection() {
    let body = Arc::new(noise(6 * MB, 11));
    let b = body.clone();
    let s = Server::start(move |asked, out| {
        let etag = format!("\"node-{}\"", asked.n);
        send_file(
            asked,
            out,
            &b,
            Serve {
                etag: Some(&etag),
                rate: 16 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "farm");
    let d = Download::start(Request {
        connections: 4,
        ..request(s.url("/a.bin"), &dir)
    });
    finished_as(&d, &body);
}

#[test]
fn a_server_that_always_hangs_up_is_not_hammered() {
    let s = Server::start(|asked, out| {
        let cut_after = Some(if asked.n == 0 { 1000 } else { 0 });
        send_file(
            asked,
            out,
            &[1; 4 * MB],
            Serve {
                cut_after,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "hang-up");
    let d = Download::start(request(s.url("/a.bin"), &dir));
    thread::sleep(Duration::from_secs(2));
    d.cancel();
    d.wait();
    assert!(s.asked() < 12, "{} requests in two seconds", s.asked());
}

#[test]
fn a_journal_cannot_lead_out_of_its_folder() {
    let body = Arc::new(noise(3 * MB, 12));
    let b = body.clone();
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &b,
            Serve {
                rate: 2 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "outside");
    let inner = dir.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let d = Download::start(request(s.url("/a.bin"), &inner));
    until(&d, MB);
    pause(&d);
    let state = state_of(&inner.join("a.bin"));
    let mut journal = Saved::read(&state).unwrap();
    journal.name = "../../evil.bin".into();
    std::fs::write(&state, serde_json::to_vec(&journal).unwrap()).unwrap();
    let d = Download::continue_from(&state, Request::default()).unwrap();
    finished_as(&d, &body);
    assert_eq!(d.target().unwrap().parent(), Some(&*inner));
}

#[cfg(windows)]
#[test]
fn nobody_else_writes_to_the_part_file_and_a_second_copy_says_so() {
    let body = Arc::new(noise(4 * MB, 13));
    let b = body.clone();
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &b,
            Serve {
                rate: MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("recovery", "exclusive");
    let d = Download::start(request(s.url("/a.bin"), &dir));
    until(&d, MB / 2);
    let target = dir.join("a.bin");
    let second = Download::continue_from(&state_of(&target), Request::default()).unwrap();
    assert!(matches!(second.wait().phase, Phase::Failed(_)));
    finished_as(&d, &body);
}

#[test]
fn pieces_of_two_versions_are_not_joined_when_the_server_names_none() {
    let (old, new) = (noise(8 * MB, 1), noise(8 * MB, 2));
    let served = (old, new.clone());
    let replaced = AtomicUsize::new(0);
    let s = Server::start(move |asked, out| {
        let first = replaced.fetch_add(1, SeqCst) == 0;
        send_file(
            asked,
            out,
            if first { &served.0 } else { &served.1 },
            Serve {
                rate: 8 * MB,
                ..Default::default()
            },
        );
    });
    let dir = folder("recovery", "two-versions");
    let d = Download::start(Request {
        connections: 2,
        ..request(s.url("/f.bin"), &dir)
    });
    finished_as(&d, &new);
}

#[test]
fn a_connection_that_dies_silently_does_not_hold_up_the_others() {
    let body = noise(16 * MB, 3);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        if asked.n == 1 {
            send_file(
                asked,
                out,
                &served,
                Serve {
                    etag: Some("\"v\""),
                    cut_after: Some(300_000),
                    ..Default::default()
                },
            );
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        send_file(
            asked,
            out,
            &served,
            Serve {
                etag: Some("\"v\""),
                rate: 8 * MB,
                ..Default::default()
            },
        );
    });
    let dir = folder("recovery", "dead");
    let began = Instant::now();
    let d = Download::start(Request {
        connections: 4,
        ..request(s.url("/f.bin"), &dir)
    });
    finished_as(&d, &body);
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "{:?}: a read gives up only after 30 s",
        began.elapsed()
    );
    let Phase::Done(file) = d.phase() else { panic!() };
    std::fs::OpenOptions::new().append(true).open(&file).unwrap();
}

#[test]
fn a_slow_connection_gets_help() {
    let body = noise(8 * MB, 4);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        let rate = if asked.n == 1 { 100_000 } else { 4 * MB };
        send_file(
            asked,
            out,
            &served,
            Serve {
                etag: Some("\"v\""),
                rate,
                ..Default::default()
            },
        );
    });
    let dir = folder("recovery", "slow");
    let began = Instant::now();
    let d = Download::start(Request {
        connections: 4,
        ..request(s.url("/f.bin"), &dir)
    });
    finished_as(&d, &body);
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}: alone it would take 20 s",
        began.elapsed()
    );
}

#[test]
fn a_dead_address_of_the_server_does_not_slow_each_connection() {
    let body = noise(6 * MB, 31);
    let served = body.clone();
    let s = Server::start(move |a, out| {
        let how = Serve {
            rate: 4 * MB,
            ..Default::default()
        };
        send_file(a, out, &served, how);
    });
    let dir = folder("recovery", "dead-address");
    let began = std::time::Instant::now();
    let d = qldm_engine::Download::start(qldm_engine::Request {
        url: s.url("/a.bin").replace("127.0.0.1", "localhost"),
        dir: dir.to_path_buf(),
        connections: 4,
        ..Default::default()
    });
    let qldm_engine::Phase::Done(file) = d.wait().phase else {
        panic!("{:?}", d.status())
    };
    assert!(std::fs::read(file).unwrap() == body);
    assert!(began.elapsed().as_secs_f64() < 3.5, "{:?}", began.elapsed());
}

#[test]
fn a_new_address_keeps_what_was_fetched_only_for_the_same_file() {
    let (body, other) = (Arc::new(noise(6 * MB, 21)), noise(6 * MB, 22));
    let has_run_out = Arc::new(AtomicBool::new(false));
    let first_bytes = Arc::new(AtomicUsize::new(0));
    let (b, r, f) = (body.clone(), has_run_out.clone(), first_bytes.clone());
    let s = Server::start(move |asked, out| {
        let how = |etag| Serve {
            etag,
            rate: 4 * MB,
            ..Default::default()
        };
        match asked.path.as_str() {
            "/old/file.bin" if !r.load(SeqCst) => send_file(asked, out, &b, how(Some("\"v\""))),
            "/new/file.bin" => {
                f.fetch_add(1, SeqCst);
                send_file(asked, out, &b, how(Some("\"v\"")));
            }
            "/other/file.bin" => send_file(asked, out, &other, how(Some("\"w\""))),
            "/nameless/file.bin" => send_file(asked, out, &other, how(None)),
            _ => send_status(out, 403),
        }
    });
    let dir = folder("recovery", "new-address");
    let target = dir.join("file.bin");
    let d = Download::start(request(s.url("/old/file.bin"), &dir));
    until(&d, 2 * MB);
    pause(&d);
    has_run_out.store(true, SeqCst);
    d.resume();
    assert!(matches!(d.wait().phase, Phase::Failed(_)), "{:?}", d.status());
    drop(d);
    let kept = Saved::read(&state_of(&target)).unwrap().done();
    assert!(kept >= 2 * MB as u64);

    let mut from = s.url("/old/file.bin");
    let mut go_on = |path: &str| {
        let to = s.url(path);
        qldm_engine::readdress(&target, &from, &to).unwrap();
        from = to.clone();
        let d = Download::restore(&target, request(to, &dir)).unwrap();
        assert_eq!(d.status().done, kept, "{path}");
        d.resume();
        d
    };
    for wrong in ["/other/file.bin", "/nameless/file.bin", "/nowhere/file.bin"] {
        let d = go_on(wrong);
        assert!(matches!(d.wait().phase, Phase::Failed(_)), "{wrong}: {:?}", d.status());
    }
    let d = go_on("/new/file.bin");
    finished_as(&d, &body);
    assert!(first_bytes.load(SeqCst) > 0);
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 1);
}

#[test]
fn a_new_address_that_only_the_journal_knows() {
    let body = Arc::new(noise(4 * MB, 23));
    let b = body.clone();
    let s = Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"v\""),
            rate: 4 * MB,
            ..Default::default()
        };
        send_file(asked, out, &b, how);
    });
    let dir = folder("recovery", "half-new-address");
    let target = dir.join("file.bin");
    let old = s.url("/old/file.bin");
    let d = Download::start(request(old.clone(), &dir));
    until(&d, MB);
    pause(&d);
    drop(d);
    qldm_engine::readdress(&target, &old, "http://127.0.0.1:9/gone").unwrap();
    let d = Download::restore(&target, request(old, &dir)).unwrap();
    assert!(d.status().done >= MB as u64);
    d.resume();
    finished_as(&d, &body);
    qldm_engine::readdress(&target, "http://a/", "http://b/").unwrap();
}
