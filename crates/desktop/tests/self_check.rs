use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Pc {
    root: TempDir,
}

impl Pc {
    fn new() -> Pc {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("temp")).unwrap();
        std::fs::create_dir(root.path().join("data")).unwrap();
        std::fs::write(root.path().join("data/prefs.json"), "mine").unwrap();
        Pc { root }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gridflow"));
        command.env("GRIDFLOW_DATA_DIR", self.root.path().join("data"));
        self.temp(&mut command, "temp");
        command
    }

    fn temp(&self, command: &mut Command, name: &str) {
        for key in ["TMP", "TEMP", "TMPDIR"] {
            command.env(key, self.root.path().join(name));
        }
    }

    fn assert_untouched(&self) {
        assert_eq!(names(&self.root.path().join("data")), ["prefs.json"]);
        assert_eq!(
            std::fs::read_to_string(self.root.path().join("data/prefs.json")).unwrap(),
            "mine"
        );
        assert!(names(&self.root.path().join("temp")).is_empty());
    }
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn report(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn self_check_writes_its_report() {
    let pc = Pc::new();
    let file = pc.root.path().join("report.json");
    let output = pc
        .command()
        .arg("--self-check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let report = report(&file);
    let schema = report["schema_version"].as_i64().unwrap();
    assert!(schema >= 13);
    assert_eq!(
        report,
        json!({"version": env!("CARGO_PKG_VERSION"), "schema_version": schema, "ok": true})
    );
}

#[test]
fn self_check_leaves_the_data_folder_alone() {
    let pc = Pc::new();
    let file = pc.root.path().join("report.json");
    let output = pc
        .command()
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .arg("--self-check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    pc.assert_untouched();
}

#[test]
fn a_failed_self_check_says_so() {
    let pc = Pc::new();
    let file = pc.root.path().join("report.json");
    std::fs::write(&file, r#"{"ok":true}"#).unwrap();
    let mut command = pc.command();
    pc.temp(&mut command, "missing");
    let output = command.arg("--self-check").arg(&file).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        report(&file),
        json!({"version": env!("CARGO_PKG_VERSION"), "schema_version": null, "ok": false})
    );
    pc.assert_untouched();
}

#[test]
fn self_check_needs_a_file_it_can_write() {
    let pc = Pc::new();
    let no_file = pc.command().arg("--self-check").output().unwrap();
    assert_eq!(no_file.status.code(), Some(1));
    assert!(stderr(&no_file).contains("--self-check"));

    let nowhere = pc.root.path().join("missing").join("report.json");
    let output = pc
        .command()
        .arg("--self-check")
        .arg(nowhere)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    pc.assert_untouched();
}

#[test]
fn only_a_test_build_updates_from_the_command_line() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_gridflow")).unwrap();
    let has = |text: &[u8]| program.windows(text.len()).any(|part| part == text);
    assert!(has(b"GRIDFLOW_UPDATE_URL"));
    assert_eq!(
        has(b"gridflow-update-test-user"),
        cfg!(gridflow_update_test_build)
    );
    if cfg!(gridflow_update_test_build) {
        return;
    }

    let pc = Pc::new();
    let file = pc.root.path().join("report.json");
    std::fs::write(&file, r#"{"ok":true}"#).unwrap();
    let output = pc
        .command()
        .arg("--self-check")
        .arg(&file)
        .arg("--update")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("--update"), "{}", stderr(&output));
    assert!(!file.exists());
    pc.assert_untouched();
}

#[test]
fn updater_arguments_end_the_app_before_anything_else() {
    let pc = Pc::new();
    for argument in ["install", "updated", "obsolete", "uninstall"] {
        let output = pc
            .command()
            .args([&format!("--veloapp-{argument}"), "0.3.1"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{argument}");
        assert_eq!(stderr(&output), "");
        pc.assert_untouched();
    }
}
