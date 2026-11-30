//! Global find across session files.

use std::path::PathBuf;

use claude_code_manager_core::store;
use serde::Serialize;

#[derive(serde::Deserialize)]
pub struct SearchFileDto {
    pub file_path: String,
    pub session_id: String,
    pub only_uuids: Option<Vec<String>>,
}

#[derive(Serialize)]
pub struct MessageHitDto {
    pub session_id: String,
    pub uuid: Option<String>,
    pub role: String,
    pub ts: Option<i64>,
    pub snippet: String,
    pub match_count: usize,
    pub tool: Option<store::ToolPreview>,
}

#[derive(Serialize)]
pub struct SearchResultDto {
    pub hits: Vec<MessageHitDto>,
    pub truncated: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFiltersDto {
    pub text: String,
    pub role: Option<String>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    pub tool: Option<String>,
    pub has_link: bool,
    #[serde(default)]
    pub skip: usize,
}

/// The global-find engine: candidate files come prefiltered from the frontend
/// (project/tag/session/mtime narrowing happens there, where the metadata is).
#[tauri::command]
pub async fn search_messages(
    files: Vec<SearchFileDto>,
    filters: SearchFiltersDto,
) -> Result<SearchResultDto, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<SearchResultDto, String> {
        let files: Vec<store::SearchFile> = files
            .into_iter()
            .filter_map(|f| {
                Some(store::SearchFile {
                    path: PathBuf::from(f.file_path),
                    session_id: uuid::Uuid::parse_str(&f.session_id).ok()?,
                    only_uuids: f.only_uuids.map(|us| {
                        us.iter().filter_map(|u| uuid::Uuid::parse_str(u).ok()).collect()
                    }),
                })
            })
            .collect();
        let filters = store::MessageFilters {
            text: filters.text,
            role: filters.role,
            after: filters.after,
            before: filters.before,
            tool: filters.tool,
            has_link: filters.has_link,
            limit: 200,
            skip: filters.skip,
        };
        let (hits, truncated) = store::search_messages(&files, &filters);
        Ok(SearchResultDto {
            hits: hits
                .into_iter()
                .map(|h| MessageHitDto {
                    session_id: h.session_id.to_string(),
                    uuid: h.uuid.map(|u| u.to_string()),
                    role: h.role,
                    ts: h.ts,
                    snippet: h.snippet,
                    match_count: h.match_count,
                    tool: h.tool,
                })
                .collect(),
            truncated,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
