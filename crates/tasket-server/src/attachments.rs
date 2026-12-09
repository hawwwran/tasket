//! `POST /attachments` and `GET /attachments/{id}`. A client uploads its files first and
//! then files the task or the comment that takes them.

use std::fmt::Write;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tasket_core::{CoreError, Store};
use tasket_types::{
    Attachment, AttachmentId, ImageHeader, TaskId, UNKNOWN_TYPE, UploadQuery, clean_name, file_type,
};

use crate::extract::{Params, Raw, Segments};
use crate::folders;
use crate::state::{AppState, Failure};

/// Takes any file, up to the route's body limit. A whole PNG, JPEG or WebP image is kept as
/// an image, with its size in pixels, which tells whether an agent can be shown it inline.
pub(crate) async fn upload(
    State(state): State<AppState>,
    Params(query): Params<UploadQuery>,
    headers: HeaderMap,
    Raw(bytes): Raw,
) -> Result<(StatusCode, Json<Attachment>), Failure> {
    let image = ImageHeader::read(&bytes);
    let mime = match image {
        Some(header) => header.kind.as_str().to_owned(),
        // The type its sender names is only shown, never served.
        None => file_type(
            headers
                .get(CONTENT_TYPE)
                .and_then(|given| given.to_str().ok()),
        ),
    };
    let pixels = image.map(|header| (header.width, header.height));
    let name = query.name.as_deref().and_then(clean_name);
    let size = i64::try_from(bytes.len()).expect("the body limit keeps it small");
    let attachment = state
        .run(move |store| store.add_attachment(&mime, name.as_deref(), size, pixels))
        .await?;
    // When the file fails to write, the uploader never learns the record's id, so nothing
    // takes it and housekeeping drops it.
    let dir = Arc::clone(&state.attachments);
    let saved = attachment.clone();
    tokio::task::spawn_blocking(move || folders::write(&dir, &saved, &bytes))
        .await
        .map_err(|err| Failure::internal(format!("saving an attachment: {err}")))?
        .map_err(|err| Failure::internal(format!("saving attachment {}: {err}", attachment.id)))?;
    Ok((StatusCode::CREATED, Json(attachment)))
}

/// An image is served as what it is. Any other file is a download, whatever it holds: a
/// browser shows none of it in the server's origin.
pub(crate) async fn download(
    State(state): State<AppState>,
    Segments(id): Segments<AttachmentId>,
) -> Result<Response, Failure> {
    let mut again = true;
    let (attachment, bytes) = loop {
        let attachment = state.run(move |store| store.attachment(id)).await?;
        let (dir, of) = (Arc::clone(&state.attachments), attachment.clone());
        let bytes = tokio::task::spawn_blocking(move || folders::read(&dir, &of))
            .await
            .map_err(|err| Failure::internal(format!("reading an attachment: {err}")))?;
        match bytes {
            // The file moved since its record was read, as a task took the upload or
            // housekeeping put it in its place: once more, from the record as it is now.
            Err(err) if again && err.kind() == ErrorKind::NotFound => again = false,
            bytes => break (attachment, bytes),
        }
    };
    let bytes = bytes.map_err(|err| match err.kind() {
        ErrorKind::NotFound => Failure::not_found(format!("the file of attachment {id}")),
        _ => Failure::internal(format!("reading attachment {id}: {err}")),
    })?;
    let mut headers = HeaderMap::new();
    headers.insert(X_CONTENT_TYPE_OPTIONS, "nosniff".parse().expect("a token"));
    match attachment.image() {
        Some(image) => {
            headers.insert(CONTENT_TYPE, image.as_str().parse().expect("a MIME type"));
        }
        None => {
            headers.insert(CONTENT_TYPE, UNKNOWN_TYPE.parse().expect("a MIME type"));
            let disposition = format!(
                "attachment; filename*=UTF-8''{}",
                percent_encoded(&attachment.label())
            );
            headers.insert(
                CONTENT_DISPOSITION,
                disposition.parse().expect("percent-encoded ASCII"),
            );
        }
    }
    Ok((headers, bytes).into_response())
}

/// Moves the files of the uploads a task or a comment just took into the task's folder.
/// Called with the store still held, right after the call that took them, so that no
/// client learns of the task before its files lie where their records say.
pub(crate) fn settle(store: &Store, dir: &Path, taken: &[AttachmentId]) {
    let taken: Vec<Attachment> = taken
        .iter()
        .filter_map(|id| store.attachment(*id).ok())
        .collect();
    folders::settle(dir, &taken);
}

/// Removes the files of a task the store just deleted, which `had` these attachments.
pub(crate) fn remove_task(dir: &Path, task: TaskId, had: &[Attachment]) {
    folders::remove_task(dir, task, had);
}

/// Housekeeping of the files, with the store's: files that lie elsewhere go where their
/// records say, and the uploads nothing took within a day go with their files. `starting`
/// is the server's start, when the files a server before folders left are moved too.
pub(crate) fn housekeeping(store: &mut Store, dir: &Path, starting: bool) -> Result<(), CoreError> {
    folders::tidy(dir, starting, |id| match store.attachment(id) {
        Ok(found) => Ok(Some(found)),
        Err(CoreError::NotFound(_)) => Ok(None),
        Err(err) => Err(err),
    });
    let dropped = store.housekeeping()?;
    folders::remove(dir, &dropped);
    Ok(())
}

/// A name as the `filename*` of RFC 6266 takes it: UTF-8 with every byte outside RFC 5987's
/// attr-char percent-encoded.
fn percent_encoded(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasket_core::Store;

    use super::{housekeeping, percent_encoded};

    #[test]
    fn housekeeping_moves_the_files_a_server_before_folders_left() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let mut store = Store::open_in_memory().unwrap();
        let shot = store
            .add_attachment("image/png", None, 3, Some((10, 10)))
            .unwrap();
        let log = store
            .add_attachment("text/plain", Some("build.log"), 2, None)
            .unwrap();
        let new = json!({"body": "Fix this", "source": "cli", "attachments": [shot.id]});
        let task = store
            .create_task(&serde_json::from_value(new).unwrap())
            .unwrap();
        let flat = [
            format!("{}.png", shot.id),
            format!("{}.log", log.id),
            // Its record is gone.
            format!("{}.bin", log.id + 1),
        ];
        for file in &flat {
            std::fs::write(dir.join(file), "ok").unwrap();
        }

        housekeeping(&mut store, dir, true).unwrap();

        for file in &flat {
            assert!(!dir.join(file).exists(), "{file}");
        }
        let taken = dir.join(format!("{}/{}.png", task.id, shot.id));
        assert!(taken.exists(), "{}", taken.display());
        let waiting = dir.join(format!("new/{}-build.log", log.id));
        assert!(waiting.exists(), "{}", waiting.display());
    }

    #[test]
    fn a_download_name_is_percent_encoded() {
        assert_eq!(percent_encoded("build-1.log"), "build-1.log");
        assert_eq!(
            percent_encoded("zpr\u{e1}va \"1\".pdf"),
            "zpr%C3%A1va%20%221%22.pdf"
        );
    }
}
