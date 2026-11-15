// The files and folders the search bar finds: asked of the Windows Search
// index (WinRT's file query with the indexer only, over the user's profile),
// on a thread of its own, once typing pauses. Nimbus keeps no index itself.
// Names that start with what is typed come first (about 0.3 s on the laptop,
// 2026-11-13), then names that hold it anywhere ("bericht" finds
// "Wochenbericht.pdf"; about 60 ms on the PC, 2026-11-15). Asked apart, so
// that names holding it cannot crowd out those starting with it.

use windows::Storage::Search::{FolderDepth, IndexerOption, QueryOptions};
use windows::Storage::{StorageFolder, StorageItemTypes};
use windows::core::HSTRING;

use crate::finder::{Entry, Group};

/// How a name matches what is typed.
#[derive(Clone, Copy, Debug)]
pub enum Names {
    Starting,
    Containing,
}

/// The files and folders whose names start with `query` or hold it, at most
/// `limit`, from the index. The detail is the folder each one is in.
pub fn search(query: &str, names: Names, limit: u32) -> windows::core::Result<Vec<Entry>> {
    let query = query.trim().replace('"', "");
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(profile))?.join()?;
    let options = QueryOptions::new()?;
    options.SetFolderDepth(FolderDepth::Deep)?;
    options.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    // Names only, not what the files hold (Advanced Query Syntax: ~< starts
    // with, ~~ holds).
    let op = match names {
        Names::Starting => "~<",
        Names::Containing => "~~",
    };
    options.SetUserSearchFilter(&HSTRING::from(format!("System.FileName:{op}\"{query}\"")))?;
    let items = folder.CreateItemQueryWithOptions(&options)?.GetItemsAsync(0, limit)?.join()?;
    let mut found = Vec::new();
    for item in items {
        let path = item.Path()?.to_string();
        let name = item.Name()?.to_string();
        let place = std::path::Path::new(&path)
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let folder = item.IsOfType(StorageItemTypes::Folder)?;
        found.push(Entry { name, target: path, group: if folder { Group::Folders } else { Group::Files }, detail: place });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks the real index (run by hand: `cargo test -- --ignored --nocapture files`).
    #[test]
    #[ignore]
    fn files_from_the_index() {
        crate::apps::com();
        for (q, names) in [("rech", Names::Starting), ("rech", Names::Starting), ("bericht", Names::Containing)] {
            let start = std::time::Instant::now();
            let found = search(q, names, 8);
            println!("{q}: {:?} in {:?}", found.as_ref().map(|f| f.iter().map(|e| (&e.name, &e.detail)).collect::<Vec<_>>()), start.elapsed());
        }
    }
}
