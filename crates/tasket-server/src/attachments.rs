//! `POST /attachments` and `GET /attachments/{id}`. The browser extension uploads its
//! screenshot first and then files the task that takes it.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};
use tasket_types::{Attachment, AttachmentId, ImageHeader, MAX_SIDE};

use crate::extract::{Raw, Segments};
use crate::files;
use crate::state::{AppState, Failure};

pub(crate) async fn upload(
    State(state): State<AppState>,
    Raw(bytes): Raw,
) -> Result<(StatusCode, Json<Attachment>), Failure> {
    let header = ImageHeader::read(&bytes).ok_or_else(|| {
        Failure::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "an attachment is a whole PNG, JPEG or WebP image",
        )
    })?;
    if header.width > MAX_SIDE || header.height > MAX_SIDE {
        return Err(Failure::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_too_large",
            format!(
                "the image is {} by {} px; an agent can be shown at most {MAX_SIDE} px on a side",
                header.width, header.height
            ),
        ));
    }
    let mime = header.kind;
    let size = i64::try_from(bytes.len()).expect("the body limit keeps it small");
    let attachment = state
        .run(move |store| store.add_attachment(mime, size))
        .await?;
    // When the file fails to write, the uploader never learns the record's id, so no
    // task takes it and housekeeping drops it.
    let dir = Arc::clone(&state.attachments);
    let saved = attachment.clone();
    tokio::task::spawn_blocking(move || files::write_attachment(&dir, &saved, &bytes))
        .await
        .map_err(|err| Failure::internal(format!("saving an attachment: {err}")))?
        .map_err(|err| Failure::internal(format!("saving attachment {}: {err}", attachment.id)))?;
    Ok((StatusCode::CREATED, Json(attachment)))
}

pub(crate) async fn download(
    State(state): State<AppState>,
    Segments(id): Segments<AttachmentId>,
) -> Result<Response, Failure> {
    let attachment = state.run(move |store| store.attachment(id)).await?;
    let mime = attachment.mime;
    let dir = Arc::clone(&state.attachments);
    let bytes = tokio::task::spawn_blocking(move || files::read_attachment(&dir, &attachment))
        .await
        .map_err(|err| Failure::internal(format!("reading an attachment: {err}")))?
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => {
                Failure::not_found(format!("the file of attachment {id}"))
            }
            _ => Failure::internal(format!("reading attachment {id}: {err}")),
        })?;
    Ok((
        [
            (CONTENT_TYPE, mime.as_str()),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}
