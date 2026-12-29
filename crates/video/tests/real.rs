#![cfg(windows)]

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
