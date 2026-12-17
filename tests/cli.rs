use std::{fs, process::Command};

#[test]
fn cli_preserves_files_and_requires_exactly_one_stream() {
    let dir = std::env::temp_dir().join(format!("kompak-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kompak"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    let original = dir.join("photo");
    fs::write(&original, b"original").unwrap();
    assert!(!run(&["c", "photo", "-o", "photo"]));
    assert!(run(&["c", "photo"]));
    assert!(!run(&["d", "photo.kpk"]));
    assert!(run(&["d", "photo.kpk", "-o", "copy"]));
    assert_eq!(fs::read(dir.join("copy")).unwrap(), b"original");
    let packed = dir.join("photo.kpk");
    let mut bytes = fs::read(&packed).unwrap();
    bytes.push(1);
    fs::write(&packed, bytes).unwrap();
    assert!(!run(&["info", "photo.kpk"]));
    assert!(!run(&["d", "photo.kpk", "-o", "invalid"]));
    assert!(!run(&["d", "photo", "-o", "copy"]));
    assert_eq!(fs::read(original).unwrap(), b"original");
    assert_eq!(fs::read(dir.join("copy")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    fs::remove_dir_all(dir).unwrap();
}
