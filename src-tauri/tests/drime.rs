//! Drime, end to end, against a stand-in service that gives the sync engine
//! what Drime gives it: sizes and upload times, nothing else. Every case
//! here is one the engine alone gets wrong or misses with such a service.

mod common;
use common::standin::Standin;
use common::*;
use std::path::PathBuf;
use std::sync::Arc;
use synchopper_lib::app::{App, Hub, SetupChoices, SignIn};
use synchopper_lib::engine::Phase;
use synchopper_lib::sizesonly;

struct DrimeRig {
    service: Standin,
    dir: tempfile::TempDir,
    hub: Arc<Hub>,
    host: Arc<TestHost>,
    app: Arc<App>,
}

impl DrimeRig {
    /// The app with one Drime account, signed in, nothing synced yet.
    async fn new() -> DrimeRig {
        let service = Standin::start();
        let dir = tempfile::tempdir().unwrap();
        let host = Arc::new(TestHost::default());
        let hub = Hub::new(dir.path().join("data"), Some(service.remote("cloud")), host.clone());
        hub.shared.set_engine(|e| {
            e.state = "ready".into();
            e.version = "test".into();
            e.exe = Some(PathBuf::from("rclone"));
        });
        hub.shared.change(|s| s.general.notify_level = "all".into());
        let (id, _) = hub.add_account("drime", SignIn { password: "a-token".into(), ..Default::default() }).await.unwrap();
        let app = hub.app(&id).unwrap();
        assert!(app.core.provider.sizes_only);
        DrimeRig { service, dir, hub, host, app }
    }

    /// Finishes setup with the folder "Docs" synced. Returns the folder's id.
    async fn start(&self) -> String {
        std::fs::create_dir_all(self.cloud("Docs")).unwrap();
        self.app
            .finish_setup(SetupChoices {
                feature_sync: true,
                feature_drive: false,
                autostart: true,
                base_folder: self.dir.path().join("pc").to_string_lossy().to_string(),
                folders: vec!["Docs".into()],
                listed: vec!["Docs".into()],
            })
            .await
            .unwrap();
        self.settle().await;
        self.app.engine.pair_views()[0].id.clone()
    }

    fn pc(&self, rel: &str) -> PathBuf {
        self.dir.path().join("pc").join(rel)
    }

    fn cloud(&self, rel: &str) -> PathBuf {
        self.service.cloud(&self.app.core.remote("")).join(rel)
    }

    /// Waits until the folder has synced and nothing is running.
    async fn settle(&self) {
        let a = self.app.clone();
        wait_for("the folder to finish syncing", 90, move || {
            let views = a.engine.pair_views();
            !a.engine.busy() && !views.is_empty() && views.iter().all(|p| p.phase == Phase::Ok && p.last_sync > 0)
        })
        .await;
    }

    /// Runs one check of the folder and waits for it to end, however it ends.
    /// The app runs its own syncs here, as it does for real.
    async fn sync(&self, id: &str) {
        self.app.engine.sync_now(Some(id));
        let a = self.app.clone();
        wait_for("the sync to end", 90, move || !a.engine.busy()).await;
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.app.core.log_path()).unwrap_or_default()
    }

    /// Everything about the folder, for a failure message.
    fn state(&self) -> String {
        let v = &self.app.engine.pair_views()[0];
        let log = self.log();
        let tail: Vec<&str> = log.lines().rev().take(40).collect();
        format!(
            "phase={:?} error={:?} details={:?}\npc: {:?}\ncloud: {:?}\nlog tail:\n{}",
            v.phase,
            v.error,
            v.details,
            names(&self.pc("Docs")),
            names(&self.cloud("Docs")),
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        )
    }

    fn record(&self, id: &str) -> sizesonly::Record {
        sizesonly::load(&self.app.core.pair_dir(id)).expect("the record of the cloud side is kept")
    }

    /// How many times the engine has said it copied this file.
    fn copies_of(&self, name: &str) -> usize {
        self.log().lines().filter(|l| l.contains(&format!("{name}: Copied"))).count()
    }
}

/// Six files that are never touched, so a change to one or two others is
/// never "every file changed".
fn fill(dir: &std::path::Path) {
    for n in 1..=6 {
        write(&dir.join(format!("keep{n}.txt")), &format!("keep{n}"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn same_size_edits_sync_in_both_directions() {
    let rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    write(&rig.cloud("Docs/a.txt"), "aaa");
    write(&rig.cloud("Docs/b.txt"), "bbb");
    let id = rig.start().await;
    assert_eq!(read(&rig.pc("Docs/a.txt")), "aaa", "{}", rig.state());
    assert_eq!(rig.record(&id).files.len(), 8);

    // On this PC, same size. The engine alone would call the two files the
    // same and send nothing.
    tick().await;
    write(&rig.pc("Docs/a.txt"), "AAA");
    rig.sync(&id).await;
    assert_eq!(read(&rig.cloud("Docs/a.txt")), "AAA", "a same-size edit on the PC goes up\n{}", rig.state());

    // In the cloud, same size. The engine alone would never see it.
    tick().await;
    write(&rig.cloud("Docs/b.txt"), "BBB");
    rig.sync(&id).await;
    assert_eq!(read(&rig.pc("Docs/b.txt")), "BBB", "a same-size edit in the cloud comes down\n{}", rig.state());
    assert_eq!(read(&rig.cloud("Docs/b.txt")), "BBB");
    assert!(rig.app.engine.pair_views()[0].conflicts.is_empty(), "one side changed, so nothing is a conflict");

    // And then it is quiet: a check with nothing changed moves nothing.
    let (a, b) = (rig.copies_of("a.txt"), rig.copies_of("b.txt"));
    tick().await;
    rig.sync(&id).await;
    rig.sync(&id).await;
    assert_eq!((rig.copies_of("a.txt"), rig.copies_of("b.txt")), (a, b), "nothing is sent when nothing changed\n{}", rig.state());
    assert_eq!(rig.copies_of("keep1.txt"), 1, "an untouched file was copied once, on the first sync");
    assert_eq!(names(&rig.pc("Docs")), names(&rig.cloud("Docs")));
    assert_eq!(names(&rig.pc("Docs")).len(), 8, "{}", rig.state());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_in_both_places_is_kept_twice_whatever_the_setting() {
    let rig = DrimeRig::new().await;
    // Newest wins is on. It cannot apply here and must not delete anything.
    rig.hub.shared.change(|s| s.general.conflict_policy = "newest".into());
    fill(&rig.cloud("Docs"));
    write(&rig.cloud("Docs/same.txt"), "start");
    write(&rig.cloud("Docs/sub/grew.txt"), "start");
    let id = rig.start().await;

    tick().await;
    // Same size on both sides: the engine alone would send the PC's version
    // over the cloud's without a word.
    write(&rig.pc("Docs/same.txt"), "PC!!!");
    write(&rig.cloud("Docs/same.txt"), "CLOUD");
    // Different sizes: the engine sees this one itself.
    write(&rig.pc("Docs/sub/grew.txt"), "from the PC");
    write(&rig.cloud("Docs/sub/grew.txt"), "from the cloud, longer");
    rig.sync(&id).await;

    // On both sides: this PC's version under the plain name, and the
    // cloud's next to it. The same rule whether or not the size changed.
    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("same.txt")), "PC!!!", "{}", rig.state());
        assert_eq!(read(&side.join("same.conflict1.txt")), "CLOUD", "{}", rig.state());
        assert_eq!(read(&side.join("sub/grew.txt")), "from the PC", "{}", rig.state());
        assert_eq!(read(&side.join("sub/grew.conflict1.txt")), "from the cloud, longer", "{}", rig.state());
    }
    let mut listed = rig.app.engine.pair_views()[0].conflicts.clone();
    listed.sort();
    assert_eq!(listed, vec!["same.txt".to_string(), "sub/grew.txt".to_string()], "{}", rig.state());
    let notes = rig.host.notes.lock().unwrap().clone();
    assert!(notes.iter().any(|(t, b)| t.contains("changed in both places") && b.as_str() == format!("Both versions were kept. {}'s kept its name, and the one from Drime has \"conflict\" in its name.", synchopper_lib::wording::THIS_PC_CAP)), "{notes:?}");
    assert!(rig.app.engine.pair_views()[0].approval.is_none(), "keeping both versions never looks like deleting a file");

    // Settled: the next checks change nothing more.
    tick().await;
    rig.sync(&id).await;
    assert_eq!(names(&rig.pc("Docs")), names(&rig.cloud("Docs")));
    assert_eq!(names(&rig.pc("Docs")).iter().filter(|n| n.contains("conflict")).count(), 1, "{}", rig.state());
    assert_eq!(names(&rig.pc("Docs/sub")), vec!["grew.conflict1.txt".to_string(), "grew.txt".to_string()], "{}", rig.state());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_uploaded_again_unchanged_is_left_alone_and_a_deleted_one_comes_back() {
    let rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    write(&rig.cloud("Docs/again.txt"), "same bytes");
    write(&rig.cloud("Docs/gone.txt"), "old!");
    write(&rig.cloud("Docs/edited.txt"), "v1");
    let id = rig.start().await;
    let pc_time = std::fs::metadata(rig.pc("Docs/again.txt")).unwrap().modified().unwrap();

    tick().await;
    // Uploaded again with the very same contents: a new upload time, but
    // nothing to do.
    write(&rig.cloud("Docs/again.txt"), "same bytes");
    // The same, while the PC's copy was saved again unchanged too. Both
    // sides look changed, and only a look inside shows there is no conflict.
    write(&rig.cloud("Docs/edited.txt"), "v1");
    write(&rig.pc("Docs/edited.txt"), "v1");
    // Deleted on this PC while the cloud's copy was replaced: the new
    // version must not be deleted along with the old one.
    std::fs::remove_file(rig.pc("Docs/gone.txt")).unwrap();
    write(&rig.cloud("Docs/gone.txt"), "new!");
    rig.sync(&id).await;

    assert_eq!(std::fs::metadata(rig.pc("Docs/again.txt")).unwrap().modified().unwrap(), pc_time, "the PC's copy was not touched\n{}", rig.state());
    assert_eq!(rig.copies_of("again.txt"), 1, "and nothing was sent");
    assert_eq!(read(&rig.pc("Docs/gone.txt")), "new!", "{}", rig.state());
    assert_eq!(read(&rig.cloud("Docs/gone.txt")), "new!");
    assert!(rig.app.engine.pair_views()[0].conflicts.is_empty(), "{}", rig.state());
    assert!(!names(&rig.pc("Docs")).iter().any(|n| n.contains("conflict")), "the same file on both sides is not a conflict\n{}", rig.state());
    assert_eq!((read(&rig.pc("Docs/edited.txt")), read(&rig.cloud("Docs/edited.txt"))), ("v1".to_string(), "v1".to_string()));

    // The record took the new upload in, so it is not fetched a second time.
    let fetches = rig.log().matches("fetched.tmp").count();
    tick().await;
    rig.sync(&id).await;
    assert_eq!(rig.log().matches("fetched.tmp").count(), fetches);
    assert_eq!(names(&rig.pc("Docs")), names(&rig.cloud("Docs")));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_sync_of_two_full_folders_keeps_both_versions_of_what_differs() {
    let rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    fill(&rig.pc("Docs"));
    // Older on the PC and newer in the cloud, as after working somewhere
    // else for a while. The engine alone lets the PC's copy win.
    write(&rig.pc("Docs/report.txt"), "old draft");
    write(&rig.cloud("Docs/report.txt"), "finished report, much longer");
    write(&rig.pc("Docs/only-here.txt"), "pc");
    write(&rig.cloud("Docs/only-there.txt"), "cloud");
    // Same name and size, different inside: taken as the same file. This is
    // the limit the sign-in screen tells people about.
    write(&rig.pc("Docs/twin.txt"), "AAAA");
    write(&rig.cloud("Docs/twin.txt"), "BBBB");
    let _id = rig.start().await;

    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("report.txt")), "old draft", "{}", rig.state());
        assert_eq!(read(&side.join("report.conflict1.txt")), "finished report, much longer", "{}", rig.state());
        assert_eq!(read(&side.join("only-here.txt")), "pc");
        assert_eq!(read(&side.join("only-there.txt")), "cloud");
    }
    assert_eq!(read(&rig.pc("Docs/twin.txt")), "AAAA");
    assert_eq!(read(&rig.cloud("Docs/twin.txt")), "BBBB");
    assert_eq!(rig.app.engine.pair_views()[0].conflicts, vec!["report.txt".to_string()], "{}", rig.state());
}

#[tokio::test(flavor = "multi_thread")]
async fn rebuilding_the_sync_record_passes_on_each_sides_changes_instead_of_trusting_the_pc() {
    let rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    for name in ["cloud-grew", "cloud-same", "pc-grew", "pc-same", "both"] {
        write(&rig.cloud(&format!("Docs/{name}.txt")), "start");
    }
    let id = rig.start().await;

    // Changes made while SyncHopper was not looking, then a rebuild (what
    // Repair does, and what a changed ignore list causes).
    tick().await;
    write(&rig.cloud("Docs/cloud-grew.txt"), "the cloud's longer version");
    write(&rig.cloud("Docs/cloud-same.txt"), "CLOUD");
    write(&rig.pc("Docs/pc-grew.txt"), "the PC's longer version");
    write(&rig.pc("Docs/pc-same.txt"), "PC!!!");
    write(&rig.pc("Docs/both.txt"), "PC side");
    write(&rig.cloud("Docs/both.txt"), "cloud side, longer");
    rig.app.engine.repair(&id);
    rig.settle().await;

    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("cloud-grew.txt")), "the cloud's longer version", "the cloud's change wins, not the PC's old copy\n{}", rig.state());
        assert_eq!(read(&side.join("cloud-same.txt")), "CLOUD", "{}", rig.state());
        assert_eq!(read(&side.join("pc-grew.txt")), "the PC's longer version", "{}", rig.state());
        assert_eq!(read(&side.join("pc-same.txt")), "PC!!!", "{}", rig.state());
        assert_eq!(read(&side.join("both.txt")), "PC side", "{}", rig.state());
        assert_eq!(read(&side.join("both.conflict1.txt")), "cloud side, longer", "{}", rig.state());
    }
    assert_eq!(rig.app.engine.pair_views()[0].conflicts, vec!["both.txt".to_string()]);
    // A rebuild sends only what changed, not the folder all over again.
    assert_eq!(rig.copies_of("keep1.txt"), 1, "{}", rig.state());

    // Afterwards it is an ordinary folder again.
    tick().await;
    write(&rig.cloud("Docs/keep2.txt"), "KEEP2");
    rig.sync(&id).await;
    assert_eq!(read(&rig.pc("Docs/keep2.txt")), "KEEP2", "{}", rig.state());
    assert_eq!(names(&rig.pc("Docs")), names(&rig.cloud("Docs")));
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_service_is_away_nothing_is_guessed() {
    let mut rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    write(&rig.cloud("Docs/a.txt"), "aaa");
    let id = rig.start().await;
    let before = rig.record(&id);

    tick().await;
    write(&rig.pc("Docs/a.txt"), "AAA");
    rig.service.stop();
    rig.sync(&id).await;
    let v = rig.app.engine.pair_views().remove(0);
    assert_ne!(v.phase, Phase::Ok, "{}", rig.state());
    assert_eq!(rig.record(&id), before, "the record is only replaced after a sync that went through");
    assert_eq!(read(&rig.pc("Docs/a.txt")), "AAA");
    assert!(!names(&rig.pc("Docs")).iter().any(|n| n.contains("conflict")), "{}", rig.state());
}

/// What version 0.4.93 got wrong on a real PC: in a folder holding a single
/// file, keeping both versions renamed the PC's copy away, the engine took
/// that for "1 of 1 files deleted", and the check before deleting came up in
/// place of the conflict. Nothing is renamed away any more.
#[tokio::test(flavor = "multi_thread")]
async fn a_conflict_in_a_folder_with_one_file_never_asks_about_deleting() {
    let rig = DrimeRig::new().await;
    write(&rig.cloud("Docs/test.txt"), "bbbb");
    let id = rig.start().await;

    // The same size on both sides.
    tick().await;
    write(&rig.cloud("Docs/test.txt"), "dddd");
    write(&rig.pc("Docs/test.txt"), "cccc");
    rig.sync(&id).await;
    let v = rig.app.engine.pair_views().remove(0);
    assert!(v.approval.is_none() && v.phase == Phase::Ok, "{:?} {}", v.phase, rig.state());
    assert_eq!(v.conflicts, vec!["test.txt".to_string()], "{}", rig.state());
    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(names(&side), vec!["test.conflict1.txt".to_string(), "test.txt".to_string()], "{}", rig.state());
        assert_eq!((read(&side.join("test.txt")), read(&side.join("test.conflict1.txt"))), ("cccc".to_string(), "dddd".to_string()), "{}", rig.state());
    }

    // Again on the same file, this time at different sizes, which the
    // engine settles itself. The first copy is not written over.
    tick().await;
    write(&rig.cloud("Docs/test.txt"), "the cloud once more");
    write(&rig.pc("Docs/test.txt"), "the PC");
    rig.sync(&id).await;
    let v = rig.app.engine.pair_views().remove(0);
    assert!(v.approval.is_none() && v.phase == Phase::Ok, "{:?} {}", v.phase, rig.state());
    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("test.txt")), "the PC", "{}", rig.state());
        assert_eq!(read(&side.join("test.conflict1.txt")), "dddd", "{}", rig.state());
        assert_eq!(read(&side.join("test.conflict2.txt")), "the cloud once more", "{}", rig.state());
        assert_eq!(names(&side).len(), 3, "{}", rig.state());
    }

    // And a third time at the same size again.
    tick().await;
    write(&rig.cloud("Docs/test.txt"), "CLOUD!");
    write(&rig.pc("Docs/test.txt"), "the Pc");
    rig.sync(&id).await;
    assert!(rig.app.engine.pair_views()[0].approval.is_none(), "{}", rig.state());
    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("test.txt")), "the Pc", "{}", rig.state());
        assert_eq!(read(&side.join("test.conflict3.txt")), "CLOUD!", "{}", rig.state());
        assert_eq!(names(&side).len(), 4, "{}", rig.state());
    }
    // Then quiet.
    let copies = rig.log().matches(": Copied").count();
    tick().await;
    rig.sync(&id).await;
    assert_eq!(rig.log().matches(": Copied").count(), copies, "{}", rig.state());
}

/// A sync that was cut short after the cloud's version had been saved next
/// to the PC's does not save it a second time when it runs again.
#[tokio::test(flavor = "multi_thread")]
async fn a_conflict_already_put_side_by_side_is_not_copied_again() {
    let rig = DrimeRig::new().await;
    fill(&rig.cloud("Docs"));
    write(&rig.cloud("Docs/plan.txt"), "start");
    let id = rig.start().await;

    tick().await;
    write(&rig.cloud("Docs/plan.txt"), "CLOUD");
    write(&rig.pc("Docs/plan.txt"), "PC!!!");
    // As the cut-short run left it.
    write(&rig.pc("Docs/plan.conflict1.txt"), "CLOUD");
    rig.sync(&id).await;

    for side in [rig.pc("Docs"), rig.cloud("Docs")] {
        assert_eq!(read(&side.join("plan.txt")), "PC!!!", "{}", rig.state());
        assert_eq!(read(&side.join("plan.conflict1.txt")), "CLOUD", "{}", rig.state());
        assert!(!side.join("plan.conflict2.txt").exists(), "{}", rig.state());
    }
    assert_eq!(rig.app.engine.pair_views()[0].conflicts, vec!["plan.txt".to_string()], "the conflict is still announced\n{}", rig.state());
}
