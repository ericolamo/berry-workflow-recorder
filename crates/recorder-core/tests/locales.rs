//! The English and Traditional Chinese catalogs stay in lockstep.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn locales() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/locales")
}

#[test]
fn english_and_traditional_chinese_have_the_same_keys() {
    let dir = locales();
    let english: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("en.json")).unwrap()).unwrap();
    let chinese: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("zh-TW.json")).unwrap()).unwrap();
    let english = english.as_object().unwrap();
    let chinese = chinese.as_object().unwrap();
    let left: BTreeSet<_> = english.keys().collect();
    let right: BTreeSet<_> = chinese.keys().collect();
    assert_eq!(left, right);
    assert!(english["privacy.2"]
        .as_str()
        .unwrap()
        .contains("check for updates"));
    assert_eq!(chinese["tab.record"].as_str(), Some("錄製"));
    assert_eq!(chinese["tab.settings"].as_str(), Some("設定"));
    assert_eq!(chinese["desk.title"].as_str(), Some("螢幕"));
    assert_eq!(chinese["update.available"].as_str(), Some("有可用更新"));
    assert!(chinese["privacy.2"]
        .as_str()
        .unwrap()
        .contains("檢查更新"));
    let catalog = fs::read_to_string(dir.join("catalog.js")).unwrap();
    assert!(catalog.contains("有可用更新"));
    assert!(catalog.contains("check for updates"));
}
