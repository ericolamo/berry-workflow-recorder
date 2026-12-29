//! English and Traditional Chinese (Taiwan) strings.
//! The JSON files are the same ones the window asks for. Nothing is downloaded.

use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

const EN: &str = include_str!("../../ui/locales/en.json");
const ZH_TW: &str = include_str!("../../ui/locales/zh-TW.json");

static LANGUAGE: Mutex<String> = Mutex::new(String::new());

pub fn init() {
    let choice = crate::settings_file::load().language;
    apply(choice);
}

pub fn apply(choice: Option<String>) {
    let language = match choice.as_deref() {
        Some("zh-TW") => "zh-TW",
        Some("en") => "en",
        _ => system_language(),
    };
    *lock() = language.to_string();
}

pub fn language() -> String {
    let current = lock().clone();
    if current.is_empty() {
        system_language().to_string()
    } else {
        current
    }
}

pub fn t(key: &str) -> String {
    lookup(&language(), key).unwrap_or_else(|| lookup("en", key).unwrap_or_else(|| key.to_string()))
}

pub fn fill(key: &str, pairs: &[(&str, &str)]) -> String {
    let mut text = t(key);
    for (name, value) in pairs {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

pub fn bundle() -> BTreeMap<String, String> {
    map_for(&language())
}

fn map_for(language: &str) -> BTreeMap<String, String> {
    let raw = if language == "zh-TW" { ZH_TW } else { EN };
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return BTreeMap::new();
    };
    let Some(object) = value.as_object() else {
        return BTreeMap::new();
    };
    let mut map: BTreeMap<String, String> = object
        .iter()
        .filter_map(|(key, item)| item.as_str().map(|text| (key.clone(), text.to_string())))
        .collect();
    #[cfg(target_os = "macos")]
    {
        let zh = language == "zh-TW";
        map.insert(
            "dialog.already".into(),
            if zh {
                "Berry Workflow Recorder 已在執行。請使用選單列的圖示。".into()
            } else {
                "Berry Workflow Recorder is already running. Use the icon in the menu bar.".into()
            },
        );
        map.insert(
            "dialog.tray.body".into(),
            if zh {
                "Berry Workflow Recorder 仍在選單列執行。點 Berry 圖示可開啟視窗。在圖示上按右鍵，選擇「結束」才會離開。".into()
            } else {
                "Berry Workflow Recorder is still running in the menu bar. Click the Berry icon to open the window. Right-click that icon and choose Quit to exit.".into()
            },
        );
        map.insert(
            "dialog.savedApp.body".into(),
            if zh {
                "無法寫入 {chosen}、影片或文件資料夾。\n錄製在這裡：\n{path}\n\n請自行開啟資料夾複製檔案，或在設定中另選資料夾。下次打開時會再試一次。".into()
            } else {
                "This app could not write to {chosen}, your Movies folder, or your Documents folder.\nThe recording is here:\n{path}\n\nOpen the folder to copy the file yourself, or pick another folder in Settings. This app will try again the next time it opens.".into()
            },
        );
    }
    map
}

fn lookup(language: &str, key: &str) -> Option<String> {
    map_for(language).get(key).cloned()
}

fn lock() -> std::sync::MutexGuard<'static, String> {
    LANGUAGE.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub fn system_language() -> &'static str {
    language_from_locale_name(&os_locale_name())
}

pub fn language_from_locale_name(raw: &str) -> &'static str {
    let name = raw.to_ascii_lowercase().replace('_', "-");
    if name == "zh" || name.starts_with("zh-") {
        "zh-TW"
    } else {
        "en"
    }
}

fn os_locale_name() -> String {
    #[cfg(windows)]
    {
        if let Some(name) = windows_locale() {
            return name;
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(name) = macos_locale() {
            return name;
        }
    }
    std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .unwrap_or_else(|_| "en".into())
}

#[cfg(windows)]
fn windows_locale() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(buffer: *mut u16, size: i32) -> i32;
    }
    let mut buffer = [0u16; 85];
    let written = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if written <= 0 {
        return None;
    }
    let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

#[cfg(target_os = "macos")]
fn macos_locale() -> Option<String> {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> *const c_void;
        fn CFArrayGetCount(array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
        fn CFStringGetCString(value: *const c_void, buffer: *mut i8, size: isize, encoding: u32)
            -> bool;
        fn CFRelease(value: *const c_void);
    }
    const UTF8: u32 = 0x0800_0100;
    unsafe {
        let array = CFLocaleCopyPreferredLanguages();
        if array.is_null() || CFArrayGetCount(array) < 1 {
            if !array.is_null() {
                CFRelease(array);
            }
            return None;
        }
        let item = CFArrayGetValueAtIndex(array, 0);
        let mut buffer = [0i8; 128];
        let ok = CFStringGetCString(item, buffer.as_mut_ptr(), buffer.len() as isize, UTF8);
        CFRelease(array);
        if !ok {
            return None;
        }
        let bytes = buffer.iter().take_while(|byte| **byte != 0).map(|byte| *byte as u8).collect();
        String::from_utf8(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_files_have_the_same_keys() {
        let english = map_for("en");
        let chinese = map_for("zh-TW");
        assert!(!english.is_empty());
        assert_eq!(english.keys().collect::<Vec<_>>(), chinese.keys().collect::<Vec<_>>());
        assert!(english["privacy.2"].contains("check for updates"));
        assert!(chinese["privacy.2"].contains("檢查更新"));
        assert!(chinese["tab.record"] == "錄製");
        assert!(chinese["tab.settings"] == "設定");
        assert!(chinese["desk.title"] == "螢幕");
        assert!(chinese["update.available"] == "有可用更新");
        assert_eq!(language_from_locale_name("zh-HK"), "zh-TW");
        assert_eq!(language_from_locale_name("zh-Hant-HK"), "zh-TW");
        assert_eq!(language_from_locale_name("zh-CN"), "zh-TW");
        assert_eq!(language_from_locale_name("zh-Hans"), "zh-TW");
        assert_eq!(language_from_locale_name("zh-SG"), "zh-TW");
        assert_eq!(language_from_locale_name("zh"), "zh-TW");
        assert_eq!(language_from_locale_name("en-US"), "en");
    }
}
