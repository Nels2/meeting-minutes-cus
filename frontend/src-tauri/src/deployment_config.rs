use crate::calendar::{
    apply_deployed_calendar_settings, default_calendar_redirect_uri, default_calendar_scopes,
    O365CalendarSettings,
};
use crate::database::models::{Setting, TranscriptSetting};
use crate::database::repositories::setting::SettingsRepository;
use crate::summary::CustomOpenAIConfig;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, Runtime};

const DEPLOYMENT_CONFIG_FILE: &str = "deployment_config.json";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeploymentMode {
    Seed,
    Managed,
}

impl Default for DeploymentMode {
    fn default() -> Self {
        Self::Seed
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeploymentConfig {
    #[allow(dead_code)]
    version: Option<u32>,
    summary: Option<SummaryDeploymentConfig>,
    transcription: Option<TranscriptionDeploymentConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalendarDeploymentConfig {
    #[serde(default)]
    mode: DeploymentMode,
    tenant_id: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    scopes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptionDeploymentConfig {
    #[serde(default)]
    mode: DeploymentMode,
    provider: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
    api_key_env: Option<String>,
    vad_preprocessing_enabled: Option<bool>,
    #[serde(rename = "customOpenAI", alias = "customOpenai")]
    custom_openai: Option<TranscriptCustomOpenAIDeploymentConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryDeploymentConfig {
    #[serde(default)]
    mode: DeploymentMode,
    provider: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
    api_key_env: Option<String>,
    ollama_endpoint: Option<String>,
    #[serde(rename = "customOpenAI", alias = "customOpenai")]
    custom_openai: Option<SummaryCustomOpenAIDeploymentConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryCustomOpenAIDeploymentConfig {
    endpoint: Option<String>,
    max_tokens: Option<i32>,
    temperature: Option<f32>,
    top_p: Option<f32>,
    stream_summary: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptCustomOpenAIDeploymentConfig {
    endpoint: Option<String>,
    transcription_api: Option<String>,
    transcription_prompt: Option<String>,
}

fn deployment_config_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data directory: {}", e))?;
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create app data directory: {}", e))?;
    Ok(dir.join(DEPLOYMENT_CONFIG_FILE))
}

fn read_deployment_config<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<Option<DeploymentConfig>, String> {
    let path = deployment_config_path(app)?;
    if !path.exists() {
        return Ok(None);
    }

    let content = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
    let config = serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Failed to parse {}: {}", path.display(), e))?;
    Ok(Some(config))
}

fn required_trimmed(value: &Option<String>, field: &str) -> Result<String, String> {
    let value = value.as_deref().unwrap_or_default().trim().to_string();
    if value.is_empty() {
        Err(format!("deployment_config.json is missing {}", field))
    } else {
        Ok(value)
    }
}

fn optional_trimmed(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn calendar_settings_from_deployment(
    config: &CalendarDeploymentConfig,
) -> Result<O365CalendarSettings, String> {
    let tenant_id = required_trimmed(&config.tenant_id, "calendar.tenantId")?;
    let client_id = required_trimmed(&config.client_id, "calendar.clientId")?;
    let tenant_alias = ["common", "organizations", "consumers"]
        .iter()
        .any(|alias| tenant_id.eq_ignore_ascii_case(alias));
    let tenant_domain = tenant_id.contains('.')
        && tenant_id.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    if uuid::Uuid::parse_str(&tenant_id).is_err() && !tenant_alias && !tenant_domain {
        return Err("calendar.tenantId must be an Entra tenant GUID, domain, or account alias".into());
    }
    if uuid::Uuid::parse_str(&client_id).is_err() {
        return Err("calendar.clientId must be an Entra application GUID".into());
    }
    Ok(O365CalendarSettings {
        tenant_id,
        client_id,
        redirect_uri: optional_trimmed(&config.redirect_uri)
            .unwrap_or_else(|| default_calendar_redirect_uri().to_string()),
        scopes: optional_trimmed(&config.scopes)
            .unwrap_or_else(|| default_calendar_scopes().to_string()),
    })
}

fn should_apply_transcription(existing: Option<&TranscriptSetting>, mode: DeploymentMode) -> bool {
    match mode {
        DeploymentMode::Managed => true,
        DeploymentMode::Seed => existing
            .map(|setting| setting.provider.trim().is_empty() || setting.model.trim().is_empty())
            .unwrap_or(true),
    }
}

fn should_apply_summary(existing: Option<&Setting>, mode: DeploymentMode) -> bool {
    match mode {
        DeploymentMode::Managed => true,
        DeploymentMode::Seed => existing
            .map(|setting| setting.provider.trim().is_empty() || setting.model.trim().is_empty())
            .unwrap_or(true),
    }
}

fn validate_transcription_provider(provider: &str) -> Result<(), String> {
    match provider {
        "localWhisper" | "parakeet" | "custom-openai" | "deepgram" | "elevenLabs" | "groq"
        | "openai" => Ok(()),
        _ => Err(format!(
            "deployment_config.json transcription.provider '{}' is not supported",
            provider
        )),
    }
}

fn validate_summary_provider(provider: &str) -> Result<(), String> {
    match provider {
        "openai" | "claude" | "ollama" | "groq" | "openrouter" | "builtin-ai" | "custom-openai" => {
            Ok(())
        }
        _ => Err(format!(
            "deployment_config.json summary.provider '{}' is not supported",
            provider
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApiKeySource {
    Env,
    Json,
    Existing,
    Missing,
}

fn provider_uses_api_key(provider: &str) -> bool {
    matches!(
        provider,
        "localWhisper" | "custom-openai" | "deepgram" | "elevenLabs" | "groq" | "openai"
    )
}

fn summary_provider_uses_api_key(provider: &str) -> bool {
    matches!(provider, "openai" | "claude" | "groq" | "openrouter")
}

fn resolve_api_key_from_env(api_key_env: Option<&str>) -> Option<String> {
    let name = api_key_env?.trim();
    if name.is_empty() {
        return None;
    }

    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
        _ => {
            log::warn!(
                "deployment_config.json references API key env var '{}' but it is not set",
                name
            );
            None
        }
    }
}

fn resolve_deployed_api_key(
    api_key_env: Option<&str>,
    api_key: Option<&str>,
) -> Option<(String, ApiKeySource)> {
    resolve_api_key_from_env(api_key_env)
        .map(|key| (key, ApiKeySource::Env))
        .or_else(|| {
            api_key
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(|key| (key.to_string(), ApiKeySource::Json))
        })
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarDeployment {
    pub source: CalendarDeploymentSource,
    pub mode: DeploymentMode,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum CalendarDeploymentSource {
    Machine,
    User,
}

fn read_calendar_section(path: &std::path::Path) -> Result<Option<CalendarDeploymentConfig>, String> {
    #[derive(Deserialize)]
    struct CalendarFile {
        calendar: Option<CalendarDeploymentConfig>,
    }

    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Failed to read {}: {error}", path.display())),
    };
    serde_json::from_str::<CalendarFile>(content.trim_start_matches('\u{feff}'))
        .map(|file| file.calendar)
        .map_err(|error| format!("Failed to parse {}: {error}", path.display()))
}

pub fn reload_calendar_deployment<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    if let Some(root) = std::env::var_os("ProgramData") {
        let path = PathBuf::from(root).join("Meetily").join(DEPLOYMENT_CONFIG_FILE);
        if let Some(config) = read_calendar_section(&path)? {
            return apply_calendar(app, config, CalendarDeploymentSource::Machine);
        }
    }

    if let Some(config) = read_calendar_section(&deployment_config_path(app)?)? {
        return apply_calendar(app, config, CalendarDeploymentSource::User);
    }
    apply_deployed_calendar_settings(app, None)
}

fn apply_calendar<R: Runtime>(
    app: &AppHandle<R>,
    config: CalendarDeploymentConfig,
    source: CalendarDeploymentSource,
) -> Result<(), String> {
    let settings = calendar_settings_from_deployment(&config)?;
    let deployment = CalendarDeployment { source, mode: config.mode };
    apply_deployed_calendar_settings(app, Some((settings, deployment)))
}

async fn apply_summary(pool: &SqlitePool, config: &SummaryDeploymentConfig) -> Result<(), String> {
    let provider = required_trimmed(&config.provider, "summary.provider")?;
    let model = required_trimmed(&config.model, "summary.model")?;
    validate_summary_provider(&provider)?;

    if provider == "custom-openai" && config.custom_openai.is_none() {
        return Err(
            "deployment_config.json summary.customOpenAI is required for custom-openai".to_string(),
        );
    }

    if provider != "custom-openai" && config.custom_openai.is_some() {
        return Err(
            "deployment_config.json summary.customOpenAI can only be used with custom-openai"
                .to_string(),
        );
    }
    if let Some(custom) = &config.custom_openai {
        required_trimmed(&custom.endpoint, "summary.customOpenAI.endpoint")?;
    }

    let existing = SettingsRepository::get_model_config(pool)
        .await
        .map_err(|e| format!("Failed to read existing summary config: {}", e))?;
    if !should_apply_summary(existing.as_ref(), config.mode) {
        return Ok(());
    }

    let whisper_model = existing
        .as_ref()
        .map(|setting| setting.whisper_model.trim())
        .filter(|value| !value.is_empty())
        .unwrap_or(crate::config::DEFAULT_WHISPER_MODEL)
        .to_string();
    let ollama_endpoint = optional_trimmed(&config.ollama_endpoint).or_else(|| {
        existing
            .as_ref()
            .and_then(|setting| setting.ollama_endpoint.clone())
            .filter(|value| !value.trim().is_empty())
    });

    SettingsRepository::save_model_config(
        pool,
        &provider,
        &model,
        &whisper_model,
        ollama_endpoint.as_deref(),
    )
    .await
    .map_err(|e| format!("Failed to save deployed summary config: {}", e))?;

    let deployed_api_key =
        resolve_deployed_api_key(config.api_key_env.as_deref(), config.api_key.as_deref());

    if provider == "custom-openai" {
        let existing_custom = SettingsRepository::get_custom_openai_config(pool)
            .await
            .map_err(|e| format!("Failed to read existing custom summary config: {}", e))?;
        let custom = config.custom_openai.as_ref().expect("checked above");
        let endpoint = required_trimmed(&custom.endpoint, "summary.customOpenAI.endpoint")?;
        let existing_api_key = existing_custom.as_ref().and_then(|cfg| cfg.api_key.clone());
        let (api_key, api_key_source) = match deployed_api_key {
            Some((api_key, source)) => (Some(api_key), source),
            None if existing_api_key.is_some() => (existing_api_key, ApiKeySource::Existing),
            None => (None, ApiKeySource::Missing),
        };
        log::info!(
            "Using summary API key source for provider '{}': {:?}",
            provider,
            api_key_source
        );

        SettingsRepository::save_custom_openai_config(
            pool,
            &CustomOpenAIConfig {
                endpoint,
                api_key,
                model,
                max_tokens: custom
                    .max_tokens
                    .or_else(|| existing_custom.as_ref().and_then(|cfg| cfg.max_tokens)),
                temperature: custom
                    .temperature
                    .or_else(|| existing_custom.as_ref().and_then(|cfg| cfg.temperature)),
                top_p: custom
                    .top_p
                    .or_else(|| existing_custom.as_ref().and_then(|cfg| cfg.top_p)),
                stream_summary: custom.stream_summary.unwrap_or_else(|| {
                    existing_custom
                        .as_ref()
                        .is_some_and(|cfg| cfg.stream_summary)
                }),
                transcription_api: None,
                transcription_prompt: None,
            },
        )
        .await
        .map_err(|e| format!("Failed to save deployed custom summary config: {}", e))?;
    } else if summary_provider_uses_api_key(&provider) {
        if let Some((api_key, api_key_source)) = deployed_api_key {
            SettingsRepository::save_api_key(pool, &provider, &api_key)
                .await
                .map_err(|e| format!("Failed to save deployed summary API key: {}", e))?;
            log::info!(
                "Using summary API key source for provider '{}': {:?}",
                provider,
                api_key_source
            );
        } else {
            let existing_api_key = SettingsRepository::get_api_key(pool, &provider)
                .await
                .map_err(|e| format!("Failed to read existing summary API key: {}", e))?;
            log::info!(
                "Using summary API key source for provider '{}': {:?}",
                provider,
                if existing_api_key.is_some() {
                    ApiKeySource::Existing
                } else {
                    ApiKeySource::Missing
                }
            );
        }
    } else if let Some((_, api_key_source)) = deployed_api_key {
        log::info!(
            "Ignoring summary API key source for provider '{}': {:?}",
            provider,
            api_key_source
        );
    } else {
        log::info!(
            "Using summary API key source for provider '{}': {:?}",
            provider,
            ApiKeySource::Missing
        );
    }

    log::info!(
        "Applied summary deployment config in {:?} mode for provider '{}'",
        config.mode,
        provider
    );
    Ok(())
}

async fn apply_transcription(
    pool: &SqlitePool,
    config: &TranscriptionDeploymentConfig,
) -> Result<(), String> {
    let provider = required_trimmed(&config.provider, "transcription.provider")?;
    let model = required_trimmed(&config.model, "transcription.model")?;
    validate_transcription_provider(&provider)?;

    if provider == "custom-openai" && config.custom_openai.is_none() {
        return Err(
            "deployment_config.json transcription.customOpenAI is required for custom-openai"
                .to_string(),
        );
    }

    if provider != "custom-openai" && config.custom_openai.is_some() {
        return Err(
            "deployment_config.json transcription.customOpenAI can only be used with custom-openai"
                .to_string(),
        );
    }
    if let Some(custom) = &config.custom_openai {
        required_trimmed(&custom.endpoint, "transcription.customOpenAI.endpoint")?;
    }

    let existing = SettingsRepository::get_transcript_config(pool)
        .await
        .map_err(|e| format!("Failed to read existing transcription config: {}", e))?;
    if !should_apply_transcription(existing.as_ref(), config.mode) {
        return Ok(());
    }

    SettingsRepository::save_transcript_config(
        pool,
        &provider,
        &model,
        config.vad_preprocessing_enabled,
    )
    .await
    .map_err(|e| format!("Failed to save deployed transcription config: {}", e))?;

    let deployed_api_key =
        resolve_deployed_api_key(config.api_key_env.as_deref(), config.api_key.as_deref());

    if provider == "custom-openai" {
        let existing_custom = SettingsRepository::get_transcript_custom_openai_config(pool)
            .await
            .map_err(|e| format!("Failed to read existing custom transcription config: {}", e))?;
        let custom = config.custom_openai.as_ref().expect("checked above");
        let endpoint = required_trimmed(&custom.endpoint, "transcription.customOpenAI.endpoint")?;
        let existing_api_key = existing_custom.as_ref().and_then(|cfg| cfg.api_key.clone());
        let (api_key, api_key_source) = match deployed_api_key {
            Some((api_key, source)) => (Some(api_key), source),
            None if existing_api_key.is_some() => (existing_api_key, ApiKeySource::Existing),
            None => (None, ApiKeySource::Missing),
        };
        log::info!(
            "Using transcription API key source for provider '{}': {:?}",
            provider,
            api_key_source
        );

        SettingsRepository::save_transcript_custom_openai_config(
            pool,
            &CustomOpenAIConfig {
                endpoint,
                api_key,
                model,
                max_tokens: existing_custom.as_ref().and_then(|cfg| cfg.max_tokens),
                temperature: existing_custom.as_ref().and_then(|cfg| cfg.temperature),
                top_p: existing_custom.as_ref().and_then(|cfg| cfg.top_p),
                stream_summary: false,
                transcription_api: optional_trimmed(&custom.transcription_api)
                    .or_else(|| {
                        existing_custom
                            .as_ref()
                            .and_then(|cfg| cfg.transcription_api.clone())
                    })
                    .or_else(|| Some("audio".to_string())),
                transcription_prompt: optional_trimmed(&custom.transcription_prompt).or_else(
                    || {
                        existing_custom
                            .as_ref()
                            .and_then(|cfg| cfg.transcription_prompt.clone())
                    },
                ),
            },
        )
        .await
        .map_err(|e| format!("Failed to save deployed custom transcription config: {}", e))?;
    } else if provider_uses_api_key(&provider) {
        if let Some((api_key, api_key_source)) = deployed_api_key {
            SettingsRepository::save_transcript_api_key(pool, &provider, &api_key)
                .await
                .map_err(|e| format!("Failed to save deployed transcription API key: {}", e))?;
            log::info!(
                "Using transcription API key source for provider '{}': {:?}",
                provider,
                api_key_source
            );
        } else {
            let existing_api_key = SettingsRepository::get_transcript_api_key(pool, &provider)
                .await
                .map_err(|e| format!("Failed to read existing transcription API key: {}", e))?;
            log::info!(
                "Using transcription API key source for provider '{}': {:?}",
                provider,
                if existing_api_key.is_some() {
                    ApiKeySource::Existing
                } else {
                    ApiKeySource::Missing
                }
            );
        }
    } else if let Some((_, api_key_source)) = deployed_api_key {
        log::info!(
            "Ignoring transcription API key source for provider '{}': {:?}",
            provider,
            api_key_source
        );
    } else {
        log::info!(
            "Using transcription API key source for provider '{}': {:?}",
            provider,
            ApiKeySource::Missing
        );
    }

    log::info!(
        "Applied transcription deployment config in {:?} mode for provider '{}'",
        config.mode,
        provider
    );
    Ok(())
}

pub async fn apply_deployment_config<R: Runtime>(
    app: &AppHandle<R>,
    pool: &SqlitePool,
) -> Result<(), String> {
    let mut errors = Vec::new();
    if let Err(error) = reload_calendar_deployment(app) {
        errors.push(format!("calendar: {error}"));
    }
    let config = match read_deployment_config(app) {
        Ok(config) => config,
        Err(error) => {
            errors.push(error);
            None
        }
    };
    if let Some(summary) = config.as_ref().and_then(|config| config.summary.as_ref()) {
        if let Err(error) = apply_summary(pool, summary).await {
            errors.push(format!("summary: {error}"));
        }
    }
    if let Some(transcription) = config.as_ref().and_then(|config| config.transcription.as_ref()) {
        if let Err(error) = apply_transcription(pool, transcription).await {
            errors.push(format!("transcription: {error}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        provider_uses_api_key, resolve_api_key_from_env, resolve_deployed_api_key,
        should_apply_summary, should_apply_transcription, summary_provider_uses_api_key,
        ApiKeySource, DeploymentMode,
    };
    use crate::database::models::{Setting, TranscriptSetting};

    #[test]
    fn calendar_deployment_reads_only_its_section_and_validates_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::DEPLOYMENT_CONFIG_FILE);
        assert!(super::read_calendar_section(&path).unwrap().is_none());

        std::fs::write(&path, r#"{
            "calendar": {"mode":"managed", "tenantId":"example.onmicrosoft.com",
                "clientId":"12345678-1234-4234-9234-1234567890aa"},
            "summary": "unrelated value"
        }"#).unwrap();
        let section = super::read_calendar_section(&path).unwrap().unwrap();
        let settings = super::calendar_settings_from_deployment(&section).unwrap();
        assert_eq!(section.mode, DeploymentMode::Managed);
        assert_eq!(settings.redirect_uri, "http://localhost");
        assert_eq!(settings.client_id, "12345678-1234-4234-9234-1234567890aa");

        std::fs::write(&path, r#"{"calendar":{"tenantId":"contoso.com","clientId":"invalid"}}"#).unwrap();
        let section = super::read_calendar_section(&path).unwrap().unwrap();
        assert!(super::calendar_settings_from_deployment(&section).is_err());

        std::fs::write(&path, "{").unwrap();
        assert!(super::read_calendar_section(&path).is_err());
    }

    #[test]
    fn documented_custom_openai_fields_deserialize_for_both_sections() {
        let config: super::DeploymentConfig = serde_json::from_str(r#"{
            "summary": {"mode":"managed", "provider":"custom-openai", "model":"summary-model",
                "customOpenAI":{"endpoint":"http://localhost:8000/v1", "maxTokens":4096,
                    "temperature":0.2, "topP":0.95, "streamSummary":true}},
            "transcription": {"mode":"managed", "provider":"custom-openai", "model":"audio-model",
                "vadPreprocessingEnabled":false, "customOpenAI":{"endpoint":"http://localhost:8000/v1",
                    "transcriptionApi":"chat", "transcriptionPrompt":"Transcribe"}}
        }"#).unwrap();
        let summary = config.summary.unwrap().custom_openai.unwrap();
        assert_eq!(
            summary.endpoint.as_deref(),
            Some("http://localhost:8000/v1")
        );
        assert_eq!(summary.max_tokens, Some(4096));
        assert_eq!(summary.top_p, Some(0.95));
        assert_eq!(summary.stream_summary, Some(true));
        let transcription = config.transcription.unwrap();
        assert_eq!(transcription.vad_preprocessing_enabled, Some(false));
        let custom = transcription.custom_openai.unwrap();
        assert_eq!(custom.transcription_api.as_deref(), Some("chat"));
        assert_eq!(custom.transcription_prompt.as_deref(), Some("Transcribe"));
    }

    fn summary_setting(provider: &str, model: &str) -> Setting {
        Setting {
            id: "1".to_string(),
            provider: provider.to_string(),
            model: model.to_string(),
            whisper_model: crate::config::DEFAULT_WHISPER_MODEL.to_string(),
            groq_api_key: None,
            openai_api_key: None,
            anthropic_api_key: None,
            ollama_api_key: None,
            open_router_api_key: None,
            ollama_endpoint: None,
            custom_openai_config: None,
        }
    }

    fn transcript_setting(provider: &str, model: &str) -> TranscriptSetting {
        TranscriptSetting {
            id: "1".to_string(),
            provider: provider.to_string(),
            model: model.to_string(),
            vad_preprocessing_enabled: true,
            whisper_api_key: Some("existing-whisper-key".to_string()),
            deepgram_api_key: None,
            eleven_labs_api_key: None,
            groq_api_key: None,
            openai_api_key: None,
            custom_openai_config: None,
        }
    }

    #[test]
    fn seed_transcription_applies_only_when_missing() {
        let existing = transcript_setting("parakeet", crate::config::DEFAULT_PARAKEET_MODEL);
        let blank_provider = transcript_setting("", crate::config::DEFAULT_PARAKEET_MODEL);

        assert!(!should_apply_transcription(
            Some(&existing),
            DeploymentMode::Seed
        ));
        assert!(should_apply_transcription(None, DeploymentMode::Seed));
        assert!(should_apply_transcription(
            Some(&blank_provider),
            DeploymentMode::Seed
        ));
    }

    #[test]
    fn managed_transcription_always_applies() {
        let existing = transcript_setting("parakeet", crate::config::DEFAULT_PARAKEET_MODEL);

        assert!(should_apply_transcription(
            Some(&existing),
            DeploymentMode::Managed
        ));
    }

    #[test]
    fn seed_summary_applies_only_when_missing() {
        let existing = summary_setting("builtin-ai", "gemma3:1b");
        let blank_model = summary_setting("builtin-ai", "");

        assert!(!should_apply_summary(Some(&existing), DeploymentMode::Seed));
        assert!(should_apply_summary(None, DeploymentMode::Seed));
        assert!(should_apply_summary(
            Some(&blank_model),
            DeploymentMode::Seed
        ));
    }

    #[test]
    fn managed_summary_always_applies() {
        let existing = summary_setting("builtin-ai", "gemma3:1b");

        assert!(should_apply_summary(
            Some(&existing),
            DeploymentMode::Managed
        ));
    }

    #[test]
    fn blank_or_missing_env_preserves_existing_api_key() {
        std::env::remove_var("MEETILY_TEST_MISSING_KEY");
        std::env::set_var("MEETILY_TEST_BLANK_KEY", "   ");

        assert_eq!(resolve_api_key_from_env(None), None);
        assert_eq!(
            resolve_api_key_from_env(Some("MEETILY_TEST_MISSING_KEY")),
            None
        );
        assert_eq!(
            resolve_api_key_from_env(Some("MEETILY_TEST_BLANK_KEY")),
            None
        );

        std::env::remove_var("MEETILY_TEST_BLANK_KEY");
    }

    #[test]
    fn env_api_key_is_trimmed_when_present() {
        std::env::set_var("MEETILY_TEST_PRESENT_KEY", "  test-key  ");

        assert_eq!(
            resolve_api_key_from_env(Some("MEETILY_TEST_PRESENT_KEY")),
            Some("test-key".to_string())
        );

        std::env::remove_var("MEETILY_TEST_PRESENT_KEY");
    }

    #[test]
    fn env_api_key_wins_over_json_api_key() {
        std::env::set_var("MEETILY_TEST_ENV_WINS_KEY", "  env-key  ");

        assert_eq!(
            resolve_deployed_api_key(Some("MEETILY_TEST_ENV_WINS_KEY"), Some("json-key")),
            Some(("env-key".to_string(), ApiKeySource::Env))
        );

        std::env::remove_var("MEETILY_TEST_ENV_WINS_KEY");
    }

    #[test]
    fn json_api_key_is_used_when_env_is_missing() {
        std::env::remove_var("MEETILY_TEST_JSON_FALLBACK_KEY");

        assert_eq!(
            resolve_deployed_api_key(Some("MEETILY_TEST_JSON_FALLBACK_KEY"), Some("  json-key  ")),
            Some(("json-key".to_string(), ApiKeySource::Json))
        );
    }

    #[test]
    fn blank_json_api_key_preserves_existing_api_key() {
        std::env::remove_var("MEETILY_TEST_BLANK_JSON_KEY");

        assert_eq!(
            resolve_deployed_api_key(Some("MEETILY_TEST_BLANK_JSON_KEY"), Some("   ")),
            None
        );
        assert_eq!(resolve_deployed_api_key(None, Some("   ")), None);
    }

    #[test]
    fn parakeet_does_not_use_deployed_api_keys() {
        assert!(!provider_uses_api_key("parakeet"));
        assert_eq!(
            resolve_deployed_api_key(None, Some("json-key")),
            Some(("json-key".to_string(), ApiKeySource::Json))
        );
    }

    #[test]
    fn local_summary_providers_do_not_use_deployed_api_keys() {
        assert!(!summary_provider_uses_api_key("builtin-ai"));
        assert!(!summary_provider_uses_api_key("ollama"));
        assert!(summary_provider_uses_api_key("openai"));
        assert!(summary_provider_uses_api_key("openrouter"));
    }
}
