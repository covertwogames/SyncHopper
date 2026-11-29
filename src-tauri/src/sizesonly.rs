//! Extra care for a service that only tells other apps a file's size and
//! when it was uploaded (Drime): no time the file was last changed, and no
//! checksum.
//!
//! The sync engine compares such a service by size alone. Left at that:
//!
//! * a file edited in the cloud that kept its size would never come down,
//! * a file edited in both places at the same size would lose its cloud
//!   version without a word (and one edited in both places at different
//!   sizes has no newer version to name the winner), and
//! * rebuilding a folder's sync record would let the PC's copy replace the
//!   cloud's wherever the two differ.
//!
//! So SyncHopper keeps its own record of each cloud file (size, upload time
//! and the service's id for it) and of the PC file it matched, written
//! after every sync that went through. Before the next sync it looks at
//! the cloud again and compares. This module holds the record and the
//! decisions; the engine carries them out.

use crate::config::FileState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::Path;

/// The record's file name, inside the folder pair's own folder.
pub const RECORD_FILE: &str = "cloud-record.json";

/// What the service says about one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudFile {
    pub size: u64,
    /// When it was uploaded, as the service words it.
    pub when: String,
    /// The service's own id for the file. A replaced file gets a new one.
    /// Empty when the service has none.
    pub id: String,
}

/// One file as it was when the two sides last agreed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub cloud: CloudFile,
    /// The file on this PC then. None when it was not there, or when its
    /// name is one this module leaves alone.
    pub pc: Option<FileState>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub format: u32,
    pub files: BTreeMap<String, Known>,
}

/// The cloud side of a folder: path with forward slashes, then the file.
pub type Listing = BTreeMap<String, CloudFile>;

/// Reads what `rclone lsjson -R --files-only` printed.
pub fn parse_listing(json: &str) -> Result<Listing, String> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(json.trim()).map_err(|e| format!("The list of files in the cloud could not be read: {e}"))?;
    let mut out = Listing::new();
    for row in rows {
        if row.get("IsDir").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(path) = row.get("Path").and_then(|v| v.as_str()) else { continue };
        // A file whose size the service does not give cannot be compared.
        let Some(size) = row.get("Size").and_then(|v| v.as_i64()).filter(|n| *n >= 0) else { continue };
        out.insert(
            path.to_string(),
            CloudFile {
                size: size as u64,
                when: row.get("ModTime").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                id: row.get("ID").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            },
        );
    }
    Ok(out)
}

pub fn load(dir: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(dir.join(RECORD_FILE)).ok()?;
    let record: Record = serde_json::from_str(&text).ok()?;
    (record.format == 1).then_some(record)
}

/// Saves the record whole: written next to the old one, then swapped in.
pub fn save(dir: &Path, record: &Record) -> Result<(), String> {
    let text = serde_json::to_string(record).map_err(|e| e.to_string())?;
    let fresh = dir.join(format!("{RECORD_FILE}.new"));
    std::fs::write(&fresh, text).map_err(|e| e.to_string())?;
    std::fs::rename(&fresh, dir.join(RECORD_FILE)).map_err(|e| e.to_string())
}

pub fn forget(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(RECORD_FILE));
}

/// Whether a cloud path is one whose file on this PC has the very same name.
/// The engine writes a few characters differently on disk (a "?" in a cloud
/// name, a name ending in a space or a dot), so the PC file for such a name
/// cannot be found by its cloud name. Those files are left to the normal
/// sync, without the extra care here.
pub fn plain_name(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(' ')
                && !part.ends_with('.')
                && !part.starts_with(' ')
                && !part.chars().any(|c| {
                    c.is_control()
                        || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\')
                        // What the engine writes in place of those on disk,
                        // and the mark it puts before a real one of these.
                        || matches!(c, '\u{FF1C}' | '\u{FF1E}' | '\u{FF1A}' | '\u{FF02}' | '\u{FF5C}' | '\u{FF1F}' | '\u{FF0A}' | '\u{FF3C}' | '\u{FF0F}' | '\u{201B}' | '\u{2400}'..='\u{2421}')
                })
        })
}

/// What has to happen to one file before the sync engine runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The cloud's file was replaced where the engine cannot see it. Get it
    /// and compare. If the PC's copy was left alone since the last sync, the
    /// cloud's version takes its place; if it changed too, both are kept.
    Fetch { path: String, pc_changed: bool },
    /// Both sides have the file, they differ, and nothing says which one is
    /// newer: the cloud's version gets a name of its own so both are kept.
    Apart { path: String },
    /// The PC's copy changed and kept its size, and the run ahead would not
    /// send it (a rebuild compares by size only): send it now.
    SendUp { path: String },
}

/// Decides what to do before a sync. `known` is the record from the last
/// sync that went through, `now` the cloud side as it is, `pc` looks a file
/// up on this PC. `rebuild` is true when the sync record is being rebuilt,
/// which trusts whatever is on the PC.
pub fn plan(known: Option<&Record>, now: &Listing, pc: impl Fn(&str) -> Option<FileState>, rebuild: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    for (path, cloud) in now {
        if !plain_name(path) {
            continue;
        }
        let here = pc(path);
        match known.and_then(|r| r.files.get(path)) {
            None => {
                // Never seen together before. Different sizes are different
                // files for certain; the same size is taken as the same file.
                if rebuild && here.map(|f| f.size != cloud.size).unwrap_or(false) {
                    steps.push(Step::Apart { path: path.clone() });
                }
            }
            Some(k) => {
                let cloud_changed = k.cloud != *cloud;
                let pc_changed = k.pc != here;
                if !rebuild {
                    // A changed size is something the engine sees for itself.
                    if cloud_changed && cloud.size == k.cloud.size {
                        steps.push(Step::Fetch { path: path.clone(), pc_changed });
                    }
                } else if cloud_changed {
                    // Missing on the PC: the rebuild brings it down anyway.
                    if here.is_some() {
                        steps.push(Step::Fetch { path: path.clone(), pc_changed });
                    }
                } else if pc_changed && here.map(|f| f.size == cloud.size).unwrap_or(false) {
                    steps.push(Step::SendUp { path: path.clone() });
                }
            }
        }
    }
    steps
}

/// The record to keep after a sync that went through.
///
/// `after` is the cloud side as it is now. `touched` are the files the
/// engine itself moved in this run (or that were sent just before it), and
/// `settled` the ones that were fetched and dealt with before it. Any other
/// file whose upload changed at the same size since the old record has not
/// been looked at yet: it was replaced while the run was under way, or the
/// cloud could not be looked at beforehand, or its step failed. Such a file
/// keeps its old entry, so the next sync still sees the difference.
pub fn next_record(old: Option<&Record>, after: &Listing, touched: &HashSet<String>, settled: &HashSet<String>, pc: impl Fn(&str) -> Option<FileState>) -> Record {
    let mut files = BTreeMap::new();
    for (path, cloud) in after {
        if let Some(was) = old.and_then(|r| r.files.get(path)) {
            let unseen = was.cloud.size == cloud.size && was.cloud != *cloud && !touched.contains(path) && !settled.contains(path);
            if unseen {
                files.insert(path.clone(), was.clone());
                continue;
            }
        }
        files.insert(path.clone(), Known { cloud: cloud.clone(), pc: if plain_name(path) { pc(path) } else { None } });
    }
    Record { format: 1, files }
}

/// `path` with ".conflictN" put in before its extension, the way the sync
/// engine names its own conflict copies.
pub fn with_conflict(path: &str, n: u32) -> String {
    let (dir, name) = match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    };
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{dir}{}.conflict{n}{}", &name[..i], &name[i..]),
        _ => format!("{dir}{name}.conflict{n}"),
    }
}

/// The name for the cloud's version of a file that is kept twice. The PC's
/// version keeps the plain name, as it does when the sync engine settles a
/// conflict itself. The lowest number that `taken` says is free, so an
/// earlier copy is never written over.
pub fn conflict_name(path: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..1000).map(|n| with_conflict(path, n)).find(|name| !taken(name)).unwrap_or_else(|| with_conflict(path, 1000))
}

/// Whether two files hold the same bytes.
pub fn same_contents(a: &Path, b: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let mut fa = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(a)?);
    let mut fb = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = read_full(&mut fa, &mut ba)?;
        let m = read_full(&mut fb, &mut bb)?;
        if n != m || ba[..n] != bb[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

/// Puts a fetched file where it belongs, replacing what is there. Moves it
/// when it can; copies when the two places are on different drives.
pub fn put_in_place(fetched: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(fetched, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(fetched, dest)?;
    let _ = std::fs::remove_file(fetched);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud(size: u64, when: &str, id: &str) -> CloudFile {
        CloudFile { size, when: when.into(), id: id.into() }
    }
    fn pc(size: u64, mtime_ns: i64) -> Option<FileState> {
        Some(FileState { size, mtime_ns })
    }
    fn record(rows: &[(&str, CloudFile, Option<FileState>)]) -> Record {
        Record { format: 1, files: rows.iter().map(|(p, c, f)| (p.to_string(), Known { cloud: c.clone(), pc: *f })).collect() }
    }
    fn listing(rows: &[(&str, CloudFile)]) -> Listing {
        rows.iter().map(|(p, c)| (p.to_string(), c.clone())).collect()
    }

    #[test]
    fn a_listing_is_read_the_way_drime_and_the_stand_in_give_it() {
        // Drime's own answer, from the check on a real account.
        let drime = r#"[
{"Path":"many","Name":"many","Size":272,"MimeType":"inode/directory","ModTime":"2026-11-29T16:17:38Z","IsDir":true,"ID":"1221859786"},
{"Path":"note.txt","Name":"note.txt","Size":33,"MimeType":"text/plain","ModTime":"2026-11-29T16:19:11Z","IsDir":false,"ID":"1221873862"},
{"Path":"many/f1.txt","Name":"f1.txt","Size":25,"ModTime":"2026-11-29T16:17:27Z","IsDir":false,"ID":"1221859800"}
]"#;
        let l = parse_listing(drime).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l["note.txt"], cloud(33, "2026-11-29T16:19:11Z", "1221873862"));
        assert_eq!(l["many/f1.txt"].id, "1221859800");
        // A service with no ids, and a file of unknown size, which is left out.
        let plain = r#"[{"Path":"a.txt","Size":4,"ModTime":"2026-11-29T15:51:47Z","IsDir":false},{"Path":"doc","Size":-1,"ModTime":"x","IsDir":false}]"#;
        assert_eq!(parse_listing(plain).unwrap(), listing(&[("a.txt", cloud(4, "2026-11-29T15:51:47Z", ""))]));
        assert_eq!(parse_listing("[]").unwrap().len(), 0);
        assert!(parse_listing("not a list").is_err());
    }

    #[test]
    fn a_normal_sync_only_steps_in_for_what_the_engine_cannot_see() {
        let known = record(&[
            ("same.txt", cloud(4, "t1", "1"), pc(4, 10)),
            ("cloud-edit.txt", cloud(4, "t1", "2"), pc(4, 10)),
            ("both-edit.txt", cloud(4, "t1", "3"), pc(4, 10)),
            ("pc-edit.txt", cloud(4, "t1", "4"), pc(4, 10)),
            ("cloud-bigger.txt", cloud(4, "t1", "5"), pc(4, 10)),
            ("gone-here.txt", cloud(4, "t1", "6"), pc(4, 10)),
            ("id-only.txt", cloud(4, "t1", "7"), pc(4, 10)),
        ]);
        let now = listing(&[
            ("same.txt", cloud(4, "t1", "1")),
            ("cloud-edit.txt", cloud(4, "t2", "22")),
            ("both-edit.txt", cloud(4, "t2", "33")),
            ("pc-edit.txt", cloud(4, "t1", "4")),
            ("cloud-bigger.txt", cloud(9, "t2", "55")),
            ("gone-here.txt", cloud(4, "t2", "66")),
            ("id-only.txt", cloud(4, "t1", "77")),
            ("new-in-cloud.txt", cloud(4, "t2", "8")),
        ]);
        let on_pc = |p: &str| match p {
            "both-edit.txt" | "pc-edit.txt" => pc(4, 99),
            "gone-here.txt" | "new-in-cloud.txt" => None,
            _ => pc(4, 10),
        };
        assert_eq!(
            plan(Some(&known), &now, on_pc, false),
            vec![
                Step::Fetch { path: "both-edit.txt".into(), pc_changed: true },
                Step::Fetch { path: "cloud-edit.txt".into(), pc_changed: false },
                Step::Fetch { path: "gone-here.txt".into(), pc_changed: true },
                Step::Fetch { path: "id-only.txt".into(), pc_changed: false },
            ]
        );
        // With no record yet there is nothing to compare with.
        assert_eq!(plan(None, &now, on_pc, false), vec![]);
    }

    #[test]
    fn a_rebuild_never_lets_the_pc_copy_win_by_default() {
        let known = record(&[
            ("cloud-edit.txt", cloud(4, "t1", "1"), pc(4, 10)),
            ("cloud-bigger.txt", cloud(4, "t1", "2"), pc(4, 10)),
            ("both.txt", cloud(4, "t1", "3"), pc(4, 10)),
            ("pc-same-size.txt", cloud(4, "t1", "4"), pc(4, 10)),
            ("pc-bigger.txt", cloud(4, "t1", "5"), pc(4, 10)),
            ("untouched.txt", cloud(4, "t1", "6"), pc(4, 10)),
            ("cloud-edit-gone-here.txt", cloud(4, "t1", "7"), pc(4, 10)),
        ]);
        let now = listing(&[
            ("cloud-edit.txt", cloud(4, "t2", "11")),
            ("cloud-bigger.txt", cloud(9, "t2", "22")),
            ("both.txt", cloud(7, "t2", "33")),
            ("pc-same-size.txt", cloud(4, "t1", "4")),
            ("pc-bigger.txt", cloud(4, "t1", "5")),
            ("untouched.txt", cloud(4, "t1", "6")),
            ("cloud-edit-gone-here.txt", cloud(4, "t2", "77")),
            ("first-time-same.txt", cloud(4, "t2", "8")),
            ("first-time-differs.txt", cloud(4, "t2", "9")),
            ("first-time-cloud-only.txt", cloud(4, "t2", "10")),
        ]);
        let on_pc = |p: &str| match p {
            "both.txt" => pc(5, 99),
            "pc-same-size.txt" => pc(4, 99),
            "pc-bigger.txt" => pc(8, 99),
            "cloud-edit-gone-here.txt" | "first-time-cloud-only.txt" => None,
            "first-time-differs.txt" => pc(6, 50),
            _ => pc(4, 10),
        };
        assert_eq!(
            plan(Some(&known), &now, on_pc, true),
            vec![
                Step::Fetch { path: "both.txt".into(), pc_changed: true },
                Step::Fetch { path: "cloud-bigger.txt".into(), pc_changed: false },
                Step::Fetch { path: "cloud-edit.txt".into(), pc_changed: false },
                Step::Apart { path: "first-time-differs.txt".into() },
                Step::SendUp { path: "pc-same-size.txt".into() },
            ]
        );
        // The very first sync of a folder with files on both sides.
        assert_eq!(plan(None, &now, on_pc, true).into_iter().filter(|s| matches!(s, Step::Apart { .. })).count(), 4);
    }

    #[test]
    fn names_the_pc_writes_differently_are_left_to_the_normal_sync() {
        for ok in ["a.txt", "Budget/2027 plan.xlsx", "ä/日本語.txt", "見積（最終）.xlsx", ".hidden", "a b/c.d.e", "x.conflict1.txt"] {
            assert!(plain_name(ok), "{ok:?}");
        }
        for odd in ["", "what?.txt", "a/b:c", "trailing /x", "dot./x", "x.", "a//b", "q\u{FF1F}.txt", "tab\there", "back\\slash", " lead/x", "a/../b"] {
            assert!(!plain_name(odd), "{odd:?}");
        }
        let known = record(&[("what?.txt", cloud(4, "t1", "1"), None)]);
        let now = listing(&[("what?.txt", cloud(4, "t2", "2"))]);
        assert_eq!(plan(Some(&known), &now, |_| None, false), vec![]);
        assert_eq!(plan(None, &now, |_| pc(9, 1), true), vec![]);
    }

    #[test]
    fn the_next_record_keeps_what_still_has_to_be_dealt_with() {
        let old = record(&[
            ("sent.txt", cloud(4, "t1", "1"), pc(4, 10)),
            ("slipped-in.txt", cloud(4, "t1", "2"), pc(4, 10)),
            ("failed.txt", cloud(4, "t1", "3"), pc(4, 10)),
            ("quiet.txt", cloud(4, "t1", "4"), pc(4, 10)),
            ("fetched-same.txt", cloud(4, "t1", "5"), pc(4, 10)),
            ("grew.txt", cloud(4, "t1", "6"), pc(4, 10)),
            ("deleted.txt", cloud(4, "t1", "7"), pc(4, 10)),
        ]);
        // After the run: the engine sent sent.txt, somebody replaced
        // slipped-in.txt in the cloud meanwhile, failed.txt could not be
        // fetched, fetched-same.txt was fetched and found to be the same
        // file, grew.txt came down at a new size, and new.txt is new.
        let after = listing(&[
            ("sent.txt", cloud(4, "t3", "11")),
            ("slipped-in.txt", cloud(4, "t3", "22")),
            ("failed.txt", cloud(4, "t2", "33")),
            ("quiet.txt", cloud(4, "t1", "4")),
            ("fetched-same.txt", cloud(4, "t2", "55")),
            ("grew.txt", cloud(9, "t2", "66")),
            ("new.txt", cloud(7, "t3", "8")),
            ("odd?.txt", cloud(1, "t3", "9")),
        ]);
        let touched: HashSet<String> = ["sent.txt".to_string(), "grew.txt".to_string()].into();
        let settled: HashSet<String> = ["fetched-same.txt".to_string()].into();
        let next = next_record(Some(&old), &after, &touched, &settled, |_| pc(4, 77));
        assert_eq!(next.format, 1);
        assert_eq!(next.files["sent.txt"], Known { cloud: cloud(4, "t3", "11"), pc: pc(4, 77) }, "what the engine sent is now the known file");
        assert_eq!(next.files["slipped-in.txt"], old.files["slipped-in.txt"], "a file replaced during the run is still seen as changed next time");
        assert_eq!(next.files["failed.txt"], old.files["failed.txt"], "a file that could not be fetched keeps its old entry");
        assert_eq!(next.files["quiet.txt"].cloud, cloud(4, "t1", "4"));
        assert_eq!(next.files["fetched-same.txt"].cloud, cloud(4, "t2", "55"), "a file fetched and found the same is not fetched again");
        assert_eq!(next.files["grew.txt"].cloud, cloud(9, "t2", "66"));
        assert_eq!(next.files["new.txt"].cloud, cloud(7, "t3", "8"));
        assert_eq!(next.files["odd?.txt"].pc, None);
        assert!(!next.files.contains_key("deleted.txt"));
        // The next sync then fetches exactly the two that still need it.
        let steps = plan(Some(&next), &after, |_| pc(4, 77), false);
        assert_eq!(steps, vec![Step::Fetch { path: "failed.txt".into(), pc_changed: true }, Step::Fetch { path: "slipped-in.txt".into(), pc_changed: true }]);
        // When the cloud could not be looked at before the run, nothing was
        // settled, and every unseen change is kept for next time.
        let blind = next_record(Some(&old), &after, &touched, &HashSet::new(), |_| pc(4, 77));
        assert_eq!(blind.files["fetched-same.txt"], old.files["fetched-same.txt"]);
        // With no record yet the cloud is taken as it is.
        let fresh = next_record(None, &after, &HashSet::new(), &HashSet::new(), |_| None);
        assert_eq!(fresh.files.len(), 8);
        assert_eq!(fresh.files["slipped-in.txt"].cloud, cloud(4, "t3", "22"));
    }

    #[test]
    fn conflict_copies_are_named_like_the_engines_own() {
        assert_eq!(with_conflict("k5.txt", 1), "k5.conflict1.txt");
        assert_eq!(with_conflict("Budget/2027 plan.xlsx", 2), "Budget/2027 plan.conflict2.xlsx");
        assert_eq!(with_conflict("a.b/README", 1), "a.b/README.conflict1");
        assert_eq!(with_conflict(".env", 1), ".env.conflict1");
        assert_eq!(with_conflict("x.tar.gz", 1), "x.tar.conflict1.gz");
        assert_eq!(conflict_name("d/a.txt", |_| false), "d/a.conflict1.txt");
        // Earlier copies are never written over.
        assert_eq!(conflict_name("d/a.txt", |p| p == "d/a.conflict1.txt"), "d/a.conflict2.txt");
        assert_eq!(conflict_name("d/a.txt", |p| p.ends_with("conflict1.txt") || p.ends_with("conflict2.txt")), "d/a.conflict3.txt");
    }

    #[test]
    fn the_record_is_saved_whole_and_files_are_compared_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).is_none());
        let r = record(&[("a.txt", cloud(4, "t1", "1"), pc(4, 10)), ("b/c.txt", cloud(9, "t2", ""), None)]);
        save(dir.path(), &r).unwrap();
        assert_eq!(load(dir.path()).unwrap(), r);
        assert!(!dir.path().join(format!("{RECORD_FILE}.new")).exists());
        // A record this version does not understand is not used.
        std::fs::write(dir.path().join(RECORD_FILE), r#"{"format":2,"files":{}}"#).unwrap();
        assert!(load(dir.path()).is_none());
        std::fs::write(dir.path().join(RECORD_FILE), "half a fi").unwrap();
        assert!(load(dir.path()).is_none());
        forget(dir.path());
        assert!(!dir.path().join(RECORD_FILE).exists());

        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut other = big.clone();
        other[150_000] ^= 1;
        let (a, b, c, d) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("c"), dir.path().join("d"));
        std::fs::write(&a, &big).unwrap();
        std::fs::write(&b, &big).unwrap();
        std::fs::write(&c, &other).unwrap();
        std::fs::write(&d, &big[..199_999]).unwrap();
        assert!(same_contents(&a, &b).unwrap());
        assert!(!same_contents(&a, &c).unwrap(), "one changed byte at the same size");
        assert!(!same_contents(&a, &d).unwrap());
        assert!(same_contents(&a, &dir.path().join("missing")).is_err());

        put_in_place(&c, &dir.path().join("deep/er/a")).unwrap();
        assert!(!c.exists());
        assert_eq!(std::fs::read(dir.path().join("deep/er/a")).unwrap(), other);
        put_in_place(&b, &a).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), big);
    }
}
