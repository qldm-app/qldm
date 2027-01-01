use std::time::Duration;

use qldm_video::{Looker, Programs, programs};
use testkit::folder;

#[test]
#[ignore = "needs the network and the real programs"]
fn the_real_programs() {
    let data = folder("video-real", "data");
    let programs = Programs::new(&programs::folder(), &data);
    assert!(programs.are_there(), "{programs:?}");
    let page = qldm_ipc::video::Page {
        url: "https://archive.org/details/BigBuckBunny_124".into(),
        ..Default::default()
    };
    let video = Looker::new(programs)
        .look(&page, Duration::ZERO, &[], &|| false)
        .unwrap();
    assert!(
        video.title.contains("Big Buck Bunny") && !video.formats.is_empty(),
        "{video:?}"
    );
}

/// Not part of the continuous integration, because the site often refuses servers and frequent requests.
#[test]
#[ignore = "needs the network and the real programs"]
fn the_prepared_player_script_is_kept() {
    let data = folder("video-real", "scripts");
    let looker = Looker::new(Programs::new(&programs::folder(), &data));
    let page = qldm_ipc::video::Page {
        url: "https://www.youtube.com/watch?v=aqz-KE-bpKQ".into(),
        ..Default::default()
    };
    let times = [(); 2].map(|_| {
        let began = std::time::Instant::now();
        let video = looker.look(&page, Duration::ZERO, &[], &|| false).unwrap();
        assert!(!video.partial && !video.formats.is_empty());
        began.elapsed()
    });
    let kept = std::fs::read_dir(looker.programs.cache.join("challenge-solver")).unwrap();
    assert_eq!(kept.count(), 1);
    println!("first {:?}, then {:?}", times[0], times[1]);
}
