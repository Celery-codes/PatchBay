//! Client for the Voicemod Tuna community sound catalog. All requests are
//! pinned to voicemod.net hosts.

use serde::Deserialize;

use crate::types::{CommunityPage, CommunitySound};

const API_BASE: &str = "https://tuna-api.voicemod.net/v1";
/// Refuse absurd downloads: community clips are a few hundred KB.
const MAX_AUDIO_BYTES: usize = 40 * 1024 * 1024;

/// Only ever fetch from Voicemod's own hosts, over https.
pub fn is_voicemod_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .map(|h| h == "voicemod.net" || h.ends_with(".voicemod.net"))
        .unwrap_or(false)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TunaOwner {
    name: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct TunaProps {
    duration: Option<f64>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TunaSocial {
    like_count: Option<u64>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TunaStats {
    download_count: Option<u64>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TunaItem {
    id: Option<String>,
    title: Option<String>,
    category: Option<String>,
    tags: Option<Vec<String>>,
    path: Option<String>,
    thumbnail_m: Option<String>,
    image_path: Option<String>,
    dmca: Option<bool>,
    explicit: Option<bool>,
    upload_status: Option<String>,
    owner: Option<TunaOwner>,
    properties: Option<TunaProps>,
    social: Option<TunaSocial>,
    stats: Option<TunaStats>,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TunaResponse {
    total: Option<u64>,
    page: Option<u32>,
    last_page: Option<u32>,
    items: Vec<TunaItem>,
}

fn to_page(data: TunaResponse, requested_page: u32) -> CommunityPage {
    let mut items = Vec::new();
    for it in data.items {
        // Skip takedown-flagged or not-yet-processed entries and anything
        // whose audio doesn't live on Voicemod's CDN.
        if it.dmca.unwrap_or(false) {
            continue;
        }
        if it.upload_status.as_deref().map(|s| !s.is_empty() && s != "ready").unwrap_or(false) {
            continue;
        }
        let (Some(id), Some(path)) = (it.id.filter(|s| !s.is_empty()), it.path) else { continue };
        if !is_voicemod_url(&path) {
            continue;
        }
        items.push(CommunitySound {
            id,
            title: it.title.filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled sound".to_string()),
            author: it.owner.and_then(|o| o.name).unwrap_or_else(|| "unknown".to_string()),
            category: it.category.unwrap_or_default(),
            tags: it.tags.unwrap_or_default(),
            mp3_url: path,
            thumbnail_url: it.thumbnail_m.or(it.image_path).filter(|u| is_voicemod_url(u)),
            duration_ms: it.properties.and_then(|p| p.duration),
            downloads: it.stats.and_then(|s| s.download_count).unwrap_or(0),
            likes: it.social.and_then(|s| s.like_count).unwrap_or(0),
            explicit: it.explicit.unwrap_or(false),
        });
    }
    CommunityPage {
        total: data.total.unwrap_or(items.len() as u64),
        page: data.page.unwrap_or(requested_page),
        last_page: data.last_page.unwrap_or(requested_page),
        items,
    }
}

pub async fn search(http: &reqwest::Client, search: &str, page: u32) -> Result<CommunityPage, String> {
    let page = page.max(1);
    let mut query = vec![("page", page.to_string()), ("size", "30".to_string())];
    if !search.trim().is_empty() {
        query.push(("search", search.trim().to_string()));
    }
    let resp = http
        .get(format!("{API_BASE}/sounds/search"))
        .query(&query)
        .send()
        .await
        .map_err(|e| format!("Could not reach the community catalog: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Tuna search failed (HTTP {})", resp.status().as_u16()));
    }
    let data: TunaResponse =
        resp.json().await.map_err(|e| format!("Unexpected catalog response: {e}"))?;
    Ok(to_page(data, page))
}

/// Download a community sound's audio bytes (for preview or import).
pub async fn fetch_audio(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    if !is_voicemod_url(url) {
        return Err("Refusing to fetch audio from a non-Voicemod host.".to_string());
    }
    let resp = http.get(url).send().await.map_err(|e| format!("Audio download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Audio download failed (HTTP {})", resp.status().as_u16()));
    }
    if resp.content_length().map(|n| n as usize > MAX_AUDIO_BYTES).unwrap_or(false) {
        return Err("That sound is too large to import.".to_string());
    }
    let bytes = resp.bytes().await.map_err(|e| format!("Audio download failed: {e}"))?;
    if bytes.len() > MAX_AUDIO_BYTES {
        return Err("That sound is too large to import.".to_string());
    }
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_voicemod_hosts_are_allowed() {
        assert!(is_voicemod_url("https://us-tuna-sounds-files.voicemod.net/a.mp3"));
        assert!(is_voicemod_url("https://voicemod.net/x"));
        assert!(!is_voicemod_url("http://us-tuna-sounds-files.voicemod.net/a.mp3"));
        assert!(!is_voicemod_url("https://voicemod.net.evil.com/a.mp3"));
        assert!(!is_voicemod_url("https://evilvoicemod.net/a.mp3"));
        assert!(!is_voicemod_url("file:///C:/Windows/win.ini"));
        assert!(!is_voicemod_url("not a url"));
    }

    #[test]
    fn catalog_response_is_filtered_and_mapped() {
        let json = serde_json::json!({
            "total": 3, "page": 1, "lastPage": 9,
            "items": [
                { "id": "a", "title": "Bruh", "path": "https://us-tuna-sounds-files.voicemod.net/a.mp3",
                  "thumbnailM": "https://us-tuna-sounds-images.voicemod.net/a.png",
                  "owner": { "name": "sam" }, "properties": { "duration": 1200 },
                  "stats": { "downloadCount": 5 }, "social": { "likeCount": 2 }, "uploadStatus": "ready" },
                { "id": "b", "path": "https://us-tuna-sounds-files.voicemod.net/b.mp3", "dmca": true },
                { "id": "c", "path": "https://elsewhere.example/c.mp3" },
                { "id": "d", "path": "https://us-tuna-sounds-files.voicemod.net/d.mp3", "uploadStatus": "processing" }
            ]
        });
        let page = to_page(serde_json::from_value(json).unwrap(), 1);
        assert_eq!(page.items.len(), 1, "dmca, off-host and unprocessed entries are dropped");
        assert_eq!(page.items[0].title, "Bruh");
        assert_eq!(page.items[0].author, "sam");
        assert_eq!(page.items[0].duration_ms, Some(1200.0));
        assert_eq!((page.total, page.last_page), (3, 9));
    }
}
