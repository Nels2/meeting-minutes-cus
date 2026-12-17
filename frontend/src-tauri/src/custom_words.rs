use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, Runtime};

static WORDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn settings_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("custom_words.json"))
        .map_err(|error| error.to_string())
}

fn normalize(words: Vec<String>) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut prompt_bytes = 0;
    for word in words {
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        if word.chars().any(char::is_control) {
            return Err("Custom words must be plain text, one word or phrase per line".into());
        }
        if seen.insert(word.to_lowercase()) {
            if !result.is_empty() {
                prompt_bytes += 2; // Separator between terms in the Whisper prompt.
            }
            prompt_bytes += word.len();
            if prompt_bytes > 500 {
                return Err("Use a shorter list of custom words (up to 500 UTF-8 bytes)".into());
            }
            result.push(word.to_string());
        }
    }
    Ok(result)
}

pub fn load<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let data = match fs::read(settings_path(app)?) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let words = serde_json::from_slice(&data).map_err(|error| error.to_string())?;
    *WORDS.lock().unwrap() = normalize(words)?;
    Ok(())
}

pub fn whisper_prompt() -> Option<String> {
    let words = WORDS.lock().unwrap();
    (!words.is_empty()).then(|| words.join(", "))
}

#[tauri::command]
pub fn get_custom_words() -> Vec<String> {
    WORDS.lock().unwrap().clone()
}

#[tauri::command]
pub fn save_custom_words<R: Runtime>(
    app: AppHandle<R>,
    words: Vec<String>,
) -> Result<Vec<String>, String> {
    let words = normalize(words)?;
    let path = settings_path(&app)?;
    let dir = path
        .parent()
        .ok_or("Missing custom words settings directory")?;
    let mut current = WORDS.lock().unwrap();
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|error| error.to_string())?;
    serde_json::to_writer(file.as_file_mut(), &words).map_err(|error| error.to_string())?;
    file.persist(path).map_err(|error| error.to_string())?;
    *current = words.clone();
    Ok(words)
}
