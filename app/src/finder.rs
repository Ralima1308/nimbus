// What the search bar finds for what is typed (board "Nimbus · Suche", A):
// each entry scored by how its name matches, the best one on top as the
// best hit, the others under their group's label, at most `MAX_HITS` in
// all. No window, no Windows: search.rs shows it, apps.rs fills it.

/// At most this many hits, the best one included (the owner, 2026-11-13).
pub const MAX_HITS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Apps,
    Settings,
    Files,
    Folders,
}

impl Group {
    /// The group's label over its hits, and the word for the best hit's line.
    pub fn label(self) -> &'static str {
        match self {
            Group::Apps => "APPS",
            Group::Settings => "EINSTELLUNGEN",
            Group::Files | Group::Folders => "DATEIEN",
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Group::Apps => "App",
            Group::Settings => "Einstellung",
            Group::Files => "Datei",
            Group::Folders => "Ordner",
        }
    }
}

/// Something the bar can find: a name to match, and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// What opens it (apps: the shell's parsing name in shell:AppsFolder;
    /// settings: the ms-settings: page).
    pub target: String,
    pub group: Group,
    /// Where it is, on the hit's right (a settings page: "System › Bildschirm").
    pub detail: String,
}

/// What the bar shows: the best hit, then each group's hits under its label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub best: Option<Entry>,
    pub groups: Vec<(Group, Vec<Entry>)>,
}

impl Found {
    /// The hits in the order they stand, the best first.
    pub fn hits(&self) -> Vec<&Entry> {
        self.best.iter().chain(self.groups.iter().flat_map(|(_, e)| e.iter())).collect()
    }
}

/// How well `name` matches `query`, higher is better; None: not at all.
/// Case does not count. The whole name, then its start, then the start of
/// one of its words, then its words' initials ("vsc": Visual Studio Code),
/// then anywhere in it.
pub fn score(name: &str, query: &str) -> Option<u32> {
    let (name, query) = (name.to_lowercase(), query.trim().to_lowercase());
    if query.is_empty() {
        return None;
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if name == query {
        Some(100)
    } else if name.starts_with(&query) {
        Some(80)
    } else if words.iter().any(|w| w.starts_with(&query)) {
        Some(60)
    } else if query.chars().count() > 1 && initials.starts_with(&query) {
        Some(50)
    } else if name.contains(&query) {
        Some(30)
    } else {
        None
    }
}

/// The hits for `query` among `entries`: by score, then the shorter name,
/// then by name; the best one alone on top, the rest by group.
pub fn find(entries: &[Entry], query: &str) -> Found {
    let mut scored: Vec<(u32, &Entry)> = entries.iter().filter_map(|e| score(&e.name, query).map(|s| (s, e))).collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.name.chars().count().cmp(&b.1.name.chars().count()))
            .then(a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
    });
    // The same name twice (an app installed for the user and for all): once.
    let mut seen = std::collections::HashSet::new();
    scored.retain(|(_, e)| seen.insert((e.group, e.name.to_lowercase())));
    scored.truncate(MAX_HITS);
    let mut hits = scored.into_iter().map(|(_, e)| e.clone());
    let best = hits.next();
    let mut groups: Vec<(Group, Vec<Entry>)> = Vec::new();
    // Files and folders share their label.
    for e in hits {
        match groups.iter_mut().find(|(g, _)| g.label() == e.group.label()) {
            Some((_, list)) => list.push(e),
            None => groups.push((e.group, vec![e])),
        }
    }
    groups.sort_by_key(|(g, _)| *g);
    Found { best, groups }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Entry {
        Entry { name: name.into(), target: name.into(), group: Group::Apps, detail: String::new() }
    }

    #[test]
    fn the_name_its_start_a_word_initials_then_anywhere() {
        assert_eq!(score("Rechner", "rechner"), Some(100));
        assert_eq!(score("Rechner", "REch"), Some(80));
        assert_eq!(score("Microsoft Edge", "edg"), Some(60));
        assert_eq!(score("Visual Studio Code", "vsc"), Some(50));
        assert_eq!(score("Notepad++", "pad"), Some(30));
        assert_eq!(score("Rechner", "xyz"), None);
        assert_eq!(score("Rechner", "  "), None);
    }

    #[test]
    fn the_best_hit_stands_alone_on_top() {
        let apps = [app("Microsoft Edge"), app("Rechner"), app("Rechtschreibprüfung"), app("Paint")];
        let found = find(&apps, "rech");
        assert_eq!(found.best.as_ref().map(|e| e.name.as_str()), Some("Rechner"));
        assert_eq!(found.groups, vec![(Group::Apps, vec![app("Rechtschreibprüfung")])]);
        assert_eq!(found.hits().len(), 2);
    }

    #[test]
    fn at_most_eight_hits_and_each_name_once() {
        let mut apps: Vec<Entry> = (0..20).map(|i| app(&format!("App {i:02}"))).collect();
        apps.push(app("App 00"));
        let found = find(&apps, "app");
        assert_eq!(found.hits().len(), MAX_HITS);
        assert_eq!(found.hits().iter().filter(|e| e.name == "App 00").count(), 1);
    }

    #[test]
    fn apps_come_before_settings_under_their_labels() {
        let page = Entry { name: "Rechtschreibung".into(), target: "ms-settings:typing".into(), group: Group::Settings, detail: String::new() };
        let found = find(&[page.clone(), app("Rechner"), app("Rechenzentrum")], "rech");
        assert_eq!(found.best.as_ref().map(|e| e.name.as_str()), Some("Rechner"));
        assert_eq!(found.groups.iter().map(|(g, _)| *g).collect::<Vec<_>>(), vec![Group::Apps, Group::Settings]);
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        assert_eq!(find(&[app("Rechner")], ""), Found::default());
    }
}
