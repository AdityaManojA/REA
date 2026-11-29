use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

fn temp_dir() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("rf-snapshots-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

#[test]
fn civil_dates_and_stamps() {
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(59), (1970, 3, 1));
    assert_eq!(civil_from_days(11_016), (2000, 2, 29), "leap day of a century leap year");
    assert_eq!(civil_from_days(20_786), (2026, 11, 29));
    // 2026-11-29 12:34:56 UTC
    assert_eq!(stamp(at(1_795_955_696)), "20261129-123456");
    assert_eq!(display_time("20261129-123456"), "2026-11-29 12:34:56");
    assert_eq!(stamp(UNIX_EPOCH - Duration::from_secs(5)), "19700101-000000");
}

#[test]
fn names_are_sanitised_and_parsed() {
    assert_eq!(sanitize("  a/b\\c:d*e?f\"g<h>i|j\u{7} "), "a b c d e f g h i j");
    assert_eq!(sanitize("..."), "version");
    assert_eq!(sanitize("../../etc/passwd"), "etc passwd");
    assert_eq!(sanitize(&"x".repeat(200)).chars().count(), MAX_NAME_CHARS);
    assert_eq!(file_name("20261129-123456", "Before: v2"), "20261129-123456 Before v2.rf");
    assert_eq!(parse_file_name("20261129-123456 Before v2.rf"), Some(("20261129-123456".into(), "Before v2".into())));
    for bad in ["20261129-123456.rf", "2026112-123456 x.rf", "20261129-123456 x.png", "notes.rf", "20261129x123456 x.rf"] {
        assert_eq!(parse_file_name(bad), None, "{bad}");
    }
    assert_eq!(versions_dir(Path::new("/a/b/card.rf")), Some(PathBuf::from("/a/b/card.rf-versions")));
}

#[test]
fn save_list_delete_and_invalid_files_are_ignored() {
    let dir = temp_dir();
    let doc_path = dir.join("card.rf");
    let doc = crate::files::new_document();
    let a = save(&doc, &doc_path, "first", at(1_000)).unwrap();
    let b = save(&doc, &doc_path, "first", at(1_000)).unwrap();
    assert_ne!(a, b, "same second and name: numbered");
    save(&doc, &doc_path, "later", at(2_000)).unwrap();
    let vdir = versions_dir(&doc_path).unwrap();
    std::fs::write(vdir.join("19700101-000100 broken.rf"), "{not json").unwrap();
    std::fs::write(vdir.join("readme.txt"), "x").unwrap();
    let mut names: Vec<String> = list(&doc_path).into_iter().map(|e| e.name).collect();
    assert_eq!(names.remove(0), "later", "newest first");
    names.sort();
    assert_eq!(names, ["first", "first 2"], "the broken file and other files are ignored");
    assert!(list(&doc_path)[0].bytes > 0);
    assert!(delete(&doc_path, &dir.join("card.rf")).is_err(), "only files in the versions folder");
    assert!(delete(&doc_path, &vdir.join("readme.txt")).is_err(), "only snapshot files");
    delete(&doc_path, &a).unwrap();
    assert_eq!(list(&doc_path).len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn autos_are_pruned_to_the_newest_twenty() {
    let dir = temp_dir();
    let doc_path = dir.join("p.rf");
    let doc = crate::files::new_document();
    save(&doc, &doc_path, "keep me", at(10)).unwrap();
    for i in 0..23 {
        save(&doc, &doc_path, AUTO_NAME, at(100 + i * 60)).unwrap();
    }
    assert_eq!(prune_autos(&doc_path, MAX_AUTO), 3);
    let all = list(&doc_path);
    assert_eq!(all.iter().filter(|e| e.name == AUTO_NAME).count(), MAX_AUTO);
    assert!(all.iter().any(|e| e.name == "keep me"), "named versions are never pruned");
    assert_eq!(all[0].stamp, stamp(at(100 + 22 * 60)), "the newest auto is kept");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn auto_snapshots_wait_ten_minutes_of_dirtiness() {
    let t0 = Instant::now();
    assert!(!auto_due(t0, t0 + Duration::from_secs(599), true));
    assert!(auto_due(t0, t0 + AUTO_EVERY, true));
    assert!(!auto_due(t0, t0 + AUTO_EVERY * 2, false), "clean documents are not snapshotted");
    assert_eq!(size_text(512), "512 B");
    assert_eq!(size_text(2048), "2.0 KB");
}
