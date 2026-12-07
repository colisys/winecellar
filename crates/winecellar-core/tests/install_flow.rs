use std::fs;

use winecellar_core::{
    AdoptBottleOptions, BottleStore, Context, CreateBottleOptions, InstallOptions, Installer,
    NoopReporter, Paths, WinArch,
};

fn setup() -> (tempfile::TempDir, Context) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::rooted(dir.path());
    let context = Context::load_at(paths).unwrap();
    (dir, context)
}

#[test]
fn install_patch_receipt_and_uninstall_roundtrip() {
    let (_dir, context) = setup();
    let bottles = BottleStore::new(context.paths.clone());
    let bottle = bottles
        .create(
            CreateBottleOptions {
                name: "test".into(),
                arch: WinArch::Win32,
                windows_version: "win10".into(),
                init_prefix: false,
                runtime: None,
            },
            None,
        )
        .unwrap();

    let installer = Installer::new(context.paths.clone(), context.settings.clone());
    let reporter = NoopReporter;
    let report = installer
        .install(
            InstallOptions {
                formula: "hello-wine".into(),
                bottle: bottle.slug.clone(),
                dry_run: false,
                force: false,
                allow_shell: false,
            },
            &reporter,
        )
        .unwrap();
    assert_eq!(report.formulas.len(), 1);
    assert_eq!(report.formulas[0].files, 1);

    let installed = bottle.drive_c().join("winecellar-hello/hello.txt");
    assert_eq!(
        fs::read_to_string(&installed).unwrap(),
        "hello winecellar\n"
    );

    let desktop = context
        .paths
        .applications()
        .join("winecellar-test-hello.desktop");
    assert!(desktop.is_file());
    let text = fs::read_to_string(&desktop).unwrap();
    assert!(text.contains("Name[zh_CN]=你好 Wine"));
    assert!(text.contains("run --bottle test --app hello"));

    let receipts = installer.installed(&bottle.slug).unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].formula, "hello-wine");

    installer
        .uninstall(&bottle.slug, "hello-wine", &reporter)
        .unwrap();
    assert!(!installed.exists());
    assert!(!desktop.exists());
    assert!(installer.installed(&bottle.slug).unwrap().is_empty());
}

#[test]
fn adopting_an_external_prefix_keeps_it_on_remove() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::rooted(dir.path().join("wc"));
    let context = Context::load_at(paths).unwrap();
    let external = dir.path().join("external");
    fs::create_dir_all(external.join("drive_c")).unwrap();
    let bottles = BottleStore::new(context.paths.clone());
    bottles
        .adopt(
            AdoptBottleOptions {
                name: "external".into(),
                prefix_path: external.clone(),
                arch: WinArch::Win32,
                windows_version: "win10".into(),
                runtime: None,
            },
            None,
        )
        .unwrap();
    bottles.remove("external", true).unwrap();
    assert!(external.join("drive_c").is_dir());
}
