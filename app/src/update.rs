// Updates from the GitHub releases of Ralima1308/nimbus: asked once a little
// after every start and from the settings window's button, never forced.
// The newest release's installer is fetched, checked against the size GitHub
// gives for it and run silently with /RUN, which starts the new Nimbus once
// it is in place; the installer stops this one first.
//
// The web goes through Windows' own HttpClient (WinRT), so Nimbus needs no
// HTTP crate. Everything here blocks: call it from a thread of its own.

use windows::Foundation::Uri;
use windows::Storage::Streams::DataReader;
use windows::Web::Http::HttpClient;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

const LATEST: &str = "https://api.github.com/repos/Ralima1308/nimbus/releases/latest";
/// The installer among a release's files: `Nimbus_<version>_x64-setup.exe`.
const SETUP_SUFFIX: &str = "_x64-setup.exe";

/// The version this build is.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A release newer than this build, with its installer.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub size: u64,
}

/// "v0.3.20" or "0.3.20" as numbers; None for anything else.
fn parse(version: &str) -> Option<Vec<u64>> {
    version.trim().trim_start_matches('v').split('.').map(|part| part.parse().ok()).collect()
}

/// Whether `candidate` is a later version than `than`.
pub fn newer(candidate: &str, than: &str) -> bool {
    match (parse(candidate), parse(than)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The newest release on GitHub: its version and notes, and the update to
/// it when it is newer than this build.
#[derive(Debug, Clone, PartialEq)]
pub struct Latest {
    pub version: String,
    /// What the release says is new, as written when it was released.
    pub notes: String,
    pub update: Option<Release>,
}

/// The newest release from GitHub's answer; an update when it is newer than
/// `than` and has an installer.
fn release_from(json: &str, than: &str) -> Result<Latest, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("unreadable answer: {e}"))?;
    let tag = value["tag_name"].as_str().ok_or("no tag in the answer")?;
    let mut latest = Latest {
        version: tag.trim_start_matches('v').to_string(),
        notes: value["body"].as_str().unwrap_or("").trim().to_string(),
        update: None,
    };
    if !newer(tag, than) {
        return Ok(latest);
    }
    let asset = value["assets"]
        .as_array()
        .and_then(|assets| {
            assets.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(SETUP_SUFFIX)))
        })
        .ok_or("the release has no installer")?;
    latest.update = Some(Release {
        version: latest.version.clone(),
        url: asset["browser_download_url"].as_str().ok_or("no download address")?.to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
    });
    Ok(latest)
}

fn client() -> windows::core::Result<HttpClient> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let client = HttpClient::new()?;
    // GitHub's API answers only with a User-Agent.
    let headers = client.DefaultRequestHeaders()?;
    headers.UserAgent()?.TryParseAdd(&HSTRING::from(format!("Nimbus/{}", current())))?;
    headers.Accept()?.TryParseAdd(&HSTRING::from("application/vnd.github+json"))?;
    Ok(client)
}

/// Asks GitHub for the newest release, an update when it is newer than this build.
pub fn check() -> Result<Latest, String> {
    newest_after(current())
}

fn newest_after(than: &str) -> Result<Latest, String> {
    let client = client().map_err(|e| format!("no web client: {e}"))?;
    let uri = Uri::CreateUri(&HSTRING::from(LATEST)).map_err(|e| e.to_string())?;
    let json = client
        .GetStringAsync(&uri)
        .and_then(|op| op.join())
        .map_err(|e| format!("no answer from GitHub: {}", e.message()))?;
    release_from(&json.to_string_lossy(), than)
}

/// Fetches the release's installer into the temp folder and starts it
/// silently. Returns once it runs; it then stops this Nimbus.
pub fn install(release: &Release) -> Result<(), String> {
    let path = fetch(release)?;
    std::process::Command::new(&path)
        .args(["/S", "/RUN"])
        .spawn()
        .map_err(|e| format!("cannot start the installer: {e}"))?;
    Ok(())
}

/// The release's installer in the temp folder, as large as GitHub says.
fn fetch(release: &Release) -> Result<std::path::PathBuf, String> {
    let client = client().map_err(|e| format!("no web client: {e}"))?;
    let uri = Uri::CreateUri(&HSTRING::from(release.url.as_str())).map_err(|e| e.to_string())?;
    let buffer = client
        .GetBufferAsync(&uri)
        .and_then(|op| op.join())
        .map_err(|e| format!("download failed: {}", e.message()))?;
    let length = buffer.Length().map_err(|e| e.to_string())?;
    if release.size != 0 && length as u64 != release.size {
        return Err(format!("download incomplete: {length} of {} bytes", release.size));
    }
    let mut bytes = vec![0u8; length as usize];
    DataReader::FromBuffer(&buffer)
        .and_then(|reader| reader.ReadBytes(&mut bytes))
        .map_err(|e| e.to_string())?;
    let path = std::env::temp_dir().join(format!("Nimbus_{}{SETUP_SUFFIX}", release.version));
    std::fs::write(&path, &bytes).map_err(|e| format!("cannot write the installer: {e}"))?;
    Ok(path)
}

/// A release's notes in their categories, as every release writes them:
/// a heading line ("Neu", "Verbessert", "Behoben", "Entfernt", with or
/// without a colon or "## "), then its points, each on a line of its own
/// starting with "- ". Empty when the notes have no such heading: they show
/// as plain text then.
pub fn sections(notes: &str) -> Vec<(Kind, Vec<String>)> {
    let mut out: Vec<(Kind, Vec<String>)> = Vec::new();
    for line in notes.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let head = line.trim_start_matches('#').trim().trim_end_matches(':').trim();
        if let Some(kind) = Kind::from_heading(head) {
            out.push((kind, Vec::new()));
        } else if let Some((_, points)) = out.last_mut() {
            let point = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
            points.push(point.trim().to_string());
        } else {
            return Vec::new();
        }
    }
    out.retain(|(_, points)| !points.is_empty());
    out
}

/// A category of a release's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    New,
    Improved,
    Fixed,
    Removed,
}

impl Kind {
    fn from_heading(head: &str) -> Option<Self> {
        match head.to_lowercase().as_str() {
            "neu" => Some(Kind::New),
            "verbessert" => Some(Kind::Improved),
            "behoben" => Some(Kind::Fixed),
            "entfernt" => Some(Kind::Removed),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("v0.3.20", "0.3.19"));
        assert!(newer("0.4.0", "0.3.99"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("v0.3.19", "0.3.19"));
        assert!(!newer("0.3.9", "0.3.19"));
        assert!(!newer("latest", "0.3.19"));
    }

    #[test]
    fn a_newer_release_brings_its_installer() {
        let json = r#"{"tag_name":"v0.3.20","body":" Neu: X.  ","assets":[
            {"name":"notes.txt","browser_download_url":"https://x/notes.txt","size":3},
            {"name":"Nimbus_0.3.20_x64-setup.exe","browser_download_url":"https://x/setup.exe","size":9000}]}"#;
        assert_eq!(
            release_from(json, "0.3.19").unwrap(),
            Latest {
                version: "0.3.20".into(),
                notes: "Neu: X.".into(),
                update: Some(Release { version: "0.3.20".into(), url: "https://x/setup.exe".into(), size: 9000 }),
            }
        );
    }

    #[test]
    fn the_same_or_an_older_release_is_no_update() {
        let json = r#"{"tag_name":"v0.3.19","body":"Neu: Y.","assets":[]}"#;
        let latest = release_from(json, "0.3.19").unwrap();
        assert_eq!(latest.update, None);
        assert_eq!((latest.version.as_str(), latest.notes.as_str()), ("0.3.19", "Neu: Y."), "its notes all the same");
        assert_eq!(release_from(json, "0.3.20").unwrap().update, None);
    }

    /// Against GitHub itself: the newest release is found and its installer
    /// comes down whole. `cargo test -p nimbus -- --ignored live`
    #[test]
    #[ignore]
    fn live_the_newest_release_comes_down_whole() {
        let release = newest_after("0.0.1").unwrap().update.expect("a release");
        let path = fetch(&release).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), release.size);
        std::fs::remove_file(path).unwrap();
        assert_eq!(check().unwrap().update, None, "this build is the newest");
    }

    #[test]
    fn notes_come_in_their_categories() {
        let notes = "Neu\r\n- Patch Notes\r\n- Seitenleiste\r\n\r\n## Behoben:\r\n- Spotify-Box\r\nEntfernt\r\n";
        assert_eq!(
            sections(notes),
            vec![
                (Kind::New, vec!["Patch Notes".to_string(), "Seitenleiste".to_string()]),
                (Kind::Fixed, vec!["Spotify-Box".to_string()]),
            ],
            "an empty category goes"
        );
    }

    #[test]
    fn notes_without_categories_stay_plain_text() {
        assert!(sections("Die Einstellungen springen nicht mehr.").is_empty());
        assert!(sections("").is_empty());
    }

    #[test]
    fn a_newer_release_without_an_installer_is_an_error() {
        let json = r#"{"tag_name":"v0.3.20","assets":[]}"#;
        assert!(release_from(json, "0.3.19").is_err());
    }
}
