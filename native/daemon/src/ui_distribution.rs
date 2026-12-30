//! Read-only distribution of the output of tavcode-ui pack. Signing keys never live here.
use crate::server::AppState;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use tokio::io::AsyncReadExt;

pub async fn manifest(State(state): State<Arc<AppState>>) -> Result<Response, StatusCode> {
    serve(&state.paths.app_data_dir, None).await
}

pub async fn object(
    State(state): State<Arc<AppState>>,
    Path(hash): Path<String>,
) -> Result<Response, StatusCode> {
    serve(&state.paths.app_data_dir, Some(&hash)).await
}

async fn serve(data: &std::path::Path, hash: Option<&str>) -> Result<Response, StatusCode> {
    let mut path = data.join("ui-dist");
    let (limit, mime) = match hash {
        Some(name) if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) => {
            path.push("objects");
            path.push(name);
            (16 << 20, "application/octet-stream")
        }
        Some(_) => return Err(StatusCode::NOT_FOUND),
        None => {
            path.push("manifest.json");
            (1 << 20, "application/json")
        }
    };
    let file = tokio::fs::File::open(path).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    })?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if bytes.len() as u64 > limit {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store")], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_serves_manifest_and_bounded_hash_objects() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        assert_eq!(serve(data, None).await.unwrap_err(), StatusCode::NOT_FOUND);
        let root = data.join("ui-dist");
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let hash = "ab".repeat(32);
        std::fs::write(root.join("objects").join(&hash), b"abc").unwrap();
        assert_eq!(serve(data, Some(&hash)).await.unwrap().status(), StatusCode::OK);
        std::fs::write(root.join("manifest.json"), b"{}").unwrap();
        assert_eq!(serve(data, None).await.unwrap().status(), StatusCode::OK);
        assert_eq!(serve(data, Some("../manifest.json")).await.unwrap_err(), StatusCode::NOT_FOUND);
        std::fs::write(root.join("manifest.json"), vec![0; (1 << 20) + 1]).unwrap();
        assert_eq!(serve(data, None).await.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
