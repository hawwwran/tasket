//! `POST /attachments` and `GET /attachments/{id}`. A client uploads its files first and
//! then files the task or the comment that takes them.

use std::fmt::Write;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tasket_types::{
    Attachment, AttachmentId, ImageHeader, MAX_IMAGE, MAX_SIDE, UNKNOWN_TYPE, UploadQuery,
    clean_name, file_type,
};

use crate::extract::{Params, Raw, Segments};
use crate::files;
use crate::state::{AppState, Failure};

/// Takes any file, up to the route's body limit. A whole PNG, JPEG or WebP image is kept as
/// an image, which agents are shown: that one has to fit what Claude's API takes.
pub(crate) async fn upload(
    State(state): State<AppState>,
    Params(query): Params<UploadQuery>,
    headers: HeaderMap,
    Raw(bytes): Raw,
) -> Result<(StatusCode, Json<Attachment>), Failure> {
    let mime = match ImageHeader::read(&bytes) {
        Some(header) => {
            if header.width > MAX_SIDE || header.height > MAX_SIDE {
                return Err(Failure::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "image_too_large",
                    format!(
                        "the image is {} by {} px; an agent can be shown at most {MAX_SIDE} px \
                         on a side",
                        header.width, header.height
                    ),
                ));
            }
            if bytes.len() > MAX_IMAGE {
                return Err(Failure::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "image_too_large",
                    format!(
                        "the image has {:.1} MiB; an agent can be shown at most {} MiB",
                        bytes.len() as f64 / f64::from(1 << 20),
                        MAX_IMAGE >> 20
                    ),
                ));
            }
            header.kind.as_str().to_owned()
        }
        // The type its sender names is only shown, never served.
        None => file_type(
            headers
                .get(CONTENT_TYPE)
                .and_then(|given| given.to_str().ok()),
        ),
    };
    let name = query.name.as_deref().and_then(clean_name);
    let size = i64::try_from(bytes.len()).expect("the body limit keeps it small");
    let attachment = state
        .run(move |store| store.add_attachment(&mime, name.as_deref(), size))
        .await?;
    // When the file fails to write, the uploader never learns the record's id, so nothing
    // takes it and housekeeping drops it.
    let dir = Arc::clone(&state.attachments);
    let saved = attachment.clone();
    tokio::task::spawn_blocking(move || files::write_attachment(&dir, &saved, &bytes))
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
    let attachment = state.run(move |store| store.attachment(id)).await?;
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
    Ok((headers, bytes).into_response())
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
    use super::percent_encoded;

    #[test]
    fn a_download_name_is_percent_encoded() {
        assert_eq!(percent_encoded("build-1.log"), "build-1.log");
        assert_eq!(
            percent_encoded("zpr\u{e1}va \"1\".pdf"),
            "zpr%C3%A1va%20%221%22.pdf"
        );
    }
}
