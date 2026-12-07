use std::collections::HashMap;
use std::sync::OnceLock;

use winecellar_core::Language;

const ZH: &str = include_str!("../locales/zh-CN.toml");
const EN: &str = include_str!("../locales/en.toml");

fn load(text: &str) -> HashMap<String, String> {
    toml::from_str::<HashMap<String, String>>(text).unwrap_or_default()
}

fn map(lang: Language) -> &'static HashMap<String, String> {
    static ZH_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    static EN_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    match lang {
        Language::ZhCn => ZH_MAP.get_or_init(|| load(ZH)),
        Language::En => EN_MAP.get_or_init(|| load(EN)),
    }
}

pub fn t(lang: Language, key: &str) -> String {
    map(lang)
        .get(key)
        .cloned()
        .unwrap_or_else(|| key.to_string())
}
