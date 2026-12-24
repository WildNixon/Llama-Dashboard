//! `ini_cases.json` holds inputs and what launcher.py made of them, so both programs write the same files.
use dash_engine::ini::Ini;
use dash_types::{ModelSettings, ProfileModel};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

fn cases() -> Value {
    serde_json::from_str(include_str!("ini_cases.json")).unwrap()
}

fn base(cases: &Value, case: &Value) -> Ini {
    let i = case["base"].as_u64().unwrap() as usize;
    let text = cases["bases"][i].as_str().unwrap().to_string();
    Ini { text }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dash-engine-ini-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn slots(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| n as u32)
}

#[test]
fn settings_are_read_as_launcher_py_reads_them() {
    let cases = cases();
    for case in cases["settings"].as_array().unwrap() {
        let ini = base(&cases, case);
        let model = case["model"].as_str().unwrap();
        let got = if model == "*" {
            ini.defaults()
        } else {
            ini.models()
                .into_iter()
                .find(|m| m.id == model)
                .unwrap()
                .settings
        };
        let want = ModelSettings {
            ctx: case["want"][0].as_u64(),
            slots: slots(&case["want"][1]),
        };
        assert_eq!(got, want, "{case}");
    }
}

#[test]
fn settings_are_written_as_launcher_py_writes_them() {
    let cases = cases();
    for case in cases["set"].as_array().unwrap() {
        let mut ini = base(&cases, case);
        let model = case["model"].as_str().unwrap();
        ini.set(model, case["ctx"].as_u64().unwrap(), slots(&case["slots"]))
            .unwrap();
        assert_eq!(ini.text, case["want"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn presets_are_the_same_as_launcher_py_makes() {
    let cases = cases();
    for case in cases["preset"].as_array().unwrap() {
        let models: Vec<ProfileModel> = serde_json::from_value(case["models"].clone()).unwrap();
        let text = base(&cases, case)
            .preset(&models, &BTreeMap::new())
            .unwrap();
        // Python joins without a line break at the end.
        assert_eq!(
            text.trim_end(),
            case["want"].as_str().unwrap().trim_end(),
            "{case}"
        );
    }
}

#[test]
fn a_folder_is_scanned_as_launcher_py_does() {
    let case = &cases()["scan"];
    let dir = folder("scan");
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().into())
            .collect()
    };
    for file in strings(&case["files"]) {
        std::fs::write(dir.join(file), "").unwrap();
    }
    std::fs::create_dir_all(dir.join("folder.gguf")).unwrap();
    let shown = dir.display().to_string();
    // The recorded paths have Linux's separator.
    let text = |v: &Value| {
        v.as_str()
            .unwrap()
            .replace("DIR/", &format!("{shown}{}", std::path::MAIN_SEPARATOR))
    };

    let made = Ini::create(&dir, 8192, 99).unwrap();
    assert_eq!(made.text, text(&case["create"]));
    let mut ini = Ini {
        text: text(&case["before"]),
    };
    assert_eq!(ini.rescan(&dir).unwrap(), strings(&case["rescan_added"]));
    assert_eq!(ini.text, text(&case["after"]));
    assert_eq!(ini.rescan(&dir).unwrap(), Vec::<String>::new());
    std::fs::remove_dir_all(&dir).unwrap();
    let error = format!("{:#}", ini.rescan(&dir).unwrap_err());
    assert!(error.contains("models_dir"), "{error}");
}

#[test]
fn windows_line_ends_and_a_byte_order_mark_stay() {
    let text = "\u{feff}[*]\r\nc = 100\r\n\r\n; mine\r\n[a]\r\nmodel = C:\\a.gguf\r\n";
    let mut ini = Ini { text: text.into() };
    assert_eq!(ini.defaults().ctx, Some(100));
    ini.set("a", 2048, Some(2)).unwrap();
    assert_eq!(ini.text, format!("{text}c = 4096\r\nparallel = 2\r\n"));
    let dir = folder("crlf");
    std::fs::write(dir.join("new.gguf"), "").unwrap();
    ini.rescan(&dir).unwrap();
    assert_eq!(
        ini.text.matches('\n').count(),
        ini.text.matches("\r\n").count()
    );

    let file = dir.join("models.ini");
    ini.write(&file).unwrap();
    ini.write(&file).unwrap();
    assert_eq!(Ini::read(&file).unwrap().text, ini.text);
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        2,
        "no temporary file is left"
    );
    std::fs::write(&file, [0xff, 0xfe, 0x41]).unwrap();
    assert!(format!("{:#}", Ini::read(&file).unwrap_err()).contains("UTF-8"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn defaults_can_be_set_where_there_were_none() {
    let mut ini = Ini {
        text: "version = 1\n\n[a]\nmodel = x\n".into(),
    };
    ini.set("*", 1024, None).unwrap();
    assert_eq!(ini.text, "version = 1\n\n[*]\nc = 1024\n\n[a]\nmodel = x\n");
    assert_eq!(ini.models()[0].settings.ctx, Some(1024));
    assert!(
        ini.set("zzz", 1024, None)
            .unwrap_err()
            .to_string()
            .contains("[zzz]")
    );
}

#[test]
fn profile_flags_go_to_the_defaults_and_cannot_add_lines() {
    let ini = Ini {
        text: "version = 1\n[a]\nmodel = x\n".into(),
    };
    let flags = BTreeMap::from([("cache-ram".to_string(), "0\nmodel = y".to_string())]);
    let text = ini.preset(&[], &flags).unwrap();
    assert_eq!(
        text,
        "version = 1\n\n[*]\ncache-ram = 0 model = y\n\n[a]\nmodel = x\n\n"
    );
    let missing = ProfileModel {
        id: "b".into(),
        ..ProfileModel::default()
    };
    assert!(ini.preset(&[missing], &flags).is_err());
}
