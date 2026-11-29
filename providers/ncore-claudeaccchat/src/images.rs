use crate::{Credentials, protocol};
use base64::{Engine, engine::general_purpose::STANDARD};
use ncore::{Transport, TransportError};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const REQUEST_LIMIT: usize = 150 * 1024 * 1024;

fn replace(value: &mut Value, images: &mut Vec<Value>) -> Result<(), TransportError> {
    if value["type"] == "image" {
        if value["source"]["type"] != "base64" {
            return Err(protocol::err("Claude Chat requires embedded image data"));
        }
        let image = value.clone();
        let index = match images.iter().position(|v| v == &image) {
            Some(index) => index,
            None => {
                images.push(image);
                images.len() - 1
            }
        };
        *value = json!({"type":"text","text":format!("[Image attachment {}]", index + 1)});
    } else {
        match value {
            Value::Array(items) => {
                for item in items {
                    replace(item, images)?;
                }
            }
            Value::Object(object) => {
                if let Some(content) = object.get_mut("content") {
                    replace(content, images)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub async fn prepare(
    net: &dyn Transport,
    creds: &Credentials,
    messages: &[Value],
    cache: &mut HashMap<String, String>,
) -> Result<(Vec<Value>, Vec<String>), TransportError> {
    let mut transformed = json!(messages);
    let mut images = Vec::new();
    replace(&mut transformed, &mut images)?;
    if images.len() > 20 {
        return Err(protocol::err(
            "Claude Chat accepts up to 20 images per message; reduce the images included in context",
        ));
    }
    let mut files = Vec::new();
    for (index, image) in images.iter().enumerate() {
        let key = image["source"].to_string();
        if let Some(id) = cache.get(&key) {
            files.push(id.clone());
            continue;
        }
        let source = &image["source"];
        let mime = source["media_type"]
            .as_str()
            .ok_or_else(|| protocol::err("image MIME type is missing"))?;
        let ext = match mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => return Err(protocol::err("unsupported image format")),
        };
        let data = STANDARD
            .decode(
                source["data"]
                    .as_str()
                    .ok_or_else(|| protocol::err("image data is missing"))?,
            )
            .map_err(|_| protocol::err("invalid base64 image"))?;
        let boundary = format!("nabu-{}", uuid::Uuid::new_v4());
        let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"image-{}.{}\"\r\nContent-Type: {mime}\r\n\r\n",index+1,ext).into_bytes();
        body.extend_from_slice(&data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut request = protocol::request(
            creds,
            "POST",
            &format!("/api/{}/upload", creds.organization),
            None,
        );
        request.headers.retain(|(name, _)| name != "content-type");
        request.headers.push((
            "content-type".into(),
            format!("multipart/form-data; boundary={boundary}"),
        ));
        request.body = body.into();
        let response = protocol::checked(net, request).await?;
        let response: Value = serde_json::from_slice(&protocol::read(response).await?)
            .map_err(|_| protocol::err("invalid image upload response"))?;
        let id = response["file_uuid"]
            .as_str()
            .or_else(|| response["uuid"].as_str())
            .ok_or_else(|| protocol::err("image upload returned no file UUID"))?
            .to_owned();
        cache.insert(key, id.clone());
        files.push(id);
    }
    Ok((transformed.as_array().unwrap().clone(), files))
}

pub fn tool_content(content: &Value) -> Result<Value, TransportError> {
    let mut content = content.clone();
    if let Some(blocks) = content.as_array_mut() {
        if blocks.iter().filter(|b| b["type"] == "image").count() > 20 {
            return Err(protocol::err(
                "Claude Chat accepts up to 20 images in a tool result",
            ));
        }
        for (index, block) in blocks.iter_mut().enumerate() {
            if block["type"] == "image" {
                if block["source"]["type"] != "base64" {
                    return Err(protocol::err("tool images require embedded data"));
                }
                let ext = match block["source"]["media_type"].as_str() {
                    Some("image/jpeg") => "jpg",
                    Some("image/gif") => "gif",
                    Some("image/webp") => "webp",
                    _ => "png",
                };
                block["file_name"] = json!(format!("tool-image-{index}.{ext}"));
            }
        }
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_history_is_replaced_with_ordered_attachment_references() {
        let image = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}});
        let mut value = json!([{"role":"user","content":[image.clone()]},{"role":"user","content":[{"type":"tool_result","content":[image]}]}]);
        let mut images = Vec::new();
        replace(&mut value, &mut images).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(
            value[1]["content"][0]["content"][0]["text"],
            "[Image attachment 1]"
        );
    }
    #[test]
    fn tool_images_remain_native_and_get_required_filename() {
        let value = json!([{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"AA=="}}]);
        let adapted = tool_content(&value).unwrap();
        assert_eq!(adapted[0]["source"], value[0]["source"]);
        assert!(adapted[0]["file_name"].is_string());
    }
}
