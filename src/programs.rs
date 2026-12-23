//! Local app discovery. Shell objects never leave the STA thread. Only labels
//! and identities of matching entries cross into the confirmation dialog.
use crate::intent::Action;
use anyhow::{bail, ensure, Context, Result};
use std::{path::PathBuf, time::SystemTime};
use windows::Win32::{
    System::Com::CoTaskMemFree,
    UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
};

#[derive(Clone, PartialEq, Eq, Debug)]
enum Source {
    Windows(String),
    Link(PathBuf, SystemTime, u64),
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Candidate {
    name: String,
    source: Source,
}

impl Candidate {
    fn label(&self) -> String {
        match &self.source {
            Source::Windows(id) => format!("{} · Windows · {id}", self.name),
            Source::Link(..) => format!("{} · личный ярлык Zero Model", self.name),
        }
    }
}

#[derive(Debug)]
pub struct Choice {
    pub query: String,
    candidates: Vec<Candidate>,
    pub selected: Option<usize>,
}

impl Choice {
    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.candidates.iter().map(Candidate::label)
    }
    pub fn ready(&self) -> bool {
        self.selected.is_some_and(|i| i < self.candidates.len())
    }
    pub fn needs_review(&self) -> bool {
        !self.ready()
            || matches!(
                self.candidates.first().map(|c| &c.source),
                Some(Source::Link(..))
            )
    }
}

fn key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

fn names(query: &str) -> Vec<String> {
    let q = key(query);
    let alternatives: &[&str] = match q.as_str() {
        "telegram" => &["telegram desktop", "телеграм"],
        "firefox" => &["mozilla firefox"],
        "discord" => &["дискорд"],
        "steam" => &["стим"],
        "google chrome" => &["chrome"],
        "microsoft edge" => &["edge"],
        "vs code" | "vscode" | "ви эс код" | "вижуал студио код" => {
            &["visual studio code"]
        }
        "спотифай" => &["spotify", "spotify music"],
        "spotify" => &["spotify music"],
        "ватсап" | "вотсап" => &["whatsapp"],
        "яндекс браузер" => &["yandex", "yandex browser", "яндекс"],
        _ => &[],
    };
    std::iter::once(q)
        .chain(alternatives.iter().map(|s| s.to_string()))
        .collect()
}

fn shell_name(item: &IShellItem, kind: SIGDN) -> Result<String> {
    // The Shell allocates the result with the COM task allocator.
    unsafe {
        let raw = item.GetDisplayName(kind)?;
        let name = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        let name = name?;
        ensure!(
            !name.trim().is_empty() && !name.chars().any(char::is_control),
            "Нет имени приложения"
        );
        Ok(name)
    }
}

fn link_source(path: PathBuf) -> Option<Source> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return None;
    }
    Some(Source::Link(path, m.modified().ok()?, m.len()))
}

#[derive(Default)]
pub struct Catalog {
    entries: Vec<(Candidate, Option<IShellItem>)>,
}

impl Catalog {
    fn read_windows(&mut self, cancelled: &impl Fn() -> bool) -> Result<()> {
        unsafe {
            let folder: IShellItem =
                SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                ensure!(!cancelled(), "Отменено");
                let mut batch: [Option<IShellItem>; 32] = std::array::from_fn(|_| None);
                let mut fetched = 0;
                items.Next(&mut batch, Some(&mut fetched))?;
                for item in batch.into_iter().flatten() {
                    let (Ok(name), Ok(id)) = (
                        shell_name(&item, SIGDN_NORMALDISPLAY),
                        shell_name(&item, SIGDN_DESKTOPABSOLUTEPARSING),
                    ) else {
                        continue;
                    };
                    self.entries.push((
                        Candidate {
                            name,
                            source: Source::Windows(id),
                        },
                        Some(item),
                    ));
                }
                if fetched < 32 {
                    break;
                }
            }
        }
        Ok(())
    }

    fn read_links(&mut self, cancelled: &impl Fn() -> bool) {
        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let Ok(files) = std::fs::read_dir(PathBuf::from(root).join("ZeroModel/apps")) else {
            return;
        };
        for file in files.flatten() {
            if cancelled() {
                break;
            }
            let path = file.path();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            if let Some(source) = link_source(path) {
                self.entries.push((Candidate { name, source }, None));
            }
        }
    }

    pub fn read(cancelled: &impl Fn() -> bool) -> Result<Self> {
        let mut catalog = Self::default();
        let result = catalog.read_windows(cancelled);
        ensure!(!cancelled(), "Отменено");
        if result.is_err() {
            catalog.entries.clear();
        }
        catalog.read_links(cancelled);
        ensure!(!cancelled(), "Отменено");
        if catalog.entries.is_empty() {
            result.context("Не удалось прочитать приложения Windows")?;
        }
        Ok(catalog)
    }

    pub fn resolve(&self, actions: &[Action]) -> Result<Vec<Choice>> {
        let mut choices = Vec::<Choice>::new();
        for query in actions.iter().filter_map(Action::app_query) {
            if choices.iter().any(|c| c.query == query) {
                continue;
            }
            let aliases = names(query);
            let mut candidates = Vec::new();
            for (app, _) in &self.entries {
                if aliases.contains(&key(&app.name)) && !candidates.contains(app) {
                    candidates.push(app.clone());
                }
            }
            let mut exact = true;
            if candidates.is_empty() && aliases[0].chars().count() >= 3 {
                // Partial matches are suggestions only. Never pick one on the user's behalf.
                exact = false;
                for (app, _) in &self.entries {
                    let name = key(&app.name);
                    if aliases.iter().any(|a| name.contains(a)) && !candidates.contains(app) {
                        candidates.push(app.clone());
                    }
                }
            }
            ensure!(!candidates.is_empty(),"«{query}» не найдено. Уточните название из меню «Пуск». Для переносной программы можно добавить личный ярлык в %LOCALAPPDATA%\\ZeroModel\\apps.");
            ensure!(
                candidates.len() <= 12,
                "Слишком много совпадений для «{query}». Уточните название."
            );
            candidates.sort_by_cached_key(Candidate::label);
            let selected = (exact && candidates.len() == 1).then_some(0);
            choices.push(Choice {
                query: query.to_owned(),
                candidates,
                selected,
            });
        }
        Ok(choices)
    }

    // Verify every selected identity before executing even the first step of a chain.
    pub fn validate(&self, actions: &[Action], choices: &[Choice]) -> Result<()> {
        for query in actions.iter().filter_map(Action::app_query) {
            self.selected(query, choices)?;
        }
        Ok(())
    }
    fn selected(
        &self,
        query: &str,
        choices: &[Choice],
    ) -> Result<&(Candidate, Option<IShellItem>)> {
        let selected = choices
            .iter()
            .find(|c| c.query == query)
            .and_then(|c| c.selected.and_then(|i| c.candidates.get(i)))
            .context("Сначала выберите приложение")?;
        self.entries
            .iter()
            .find(|(app, _)| app == selected)
            .context("Выбранная программа изменилась или удалена. Повторите команду.")
    }
    pub fn launch(
        &self,
        query: &str,
        choices: &[Choice],
        cancelled: &impl Fn() -> bool,
    ) -> Result<crate::launch::Receipt> {
        let (selected, item) = self.selected(query, choices)?;
        match (&selected.source, item) {
            (Source::Windows(_), Some(item)) => {
                crate::launch::run(&selected.name, cancelled, || unsafe {
                    let pidl = SHGetIDListFromObject(item)?;
                    let mut info = SHELLEXECUTEINFOW {
                        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                        fMask: SEE_MASK_INVOKEIDLIST
                            | SEE_MASK_NOASYNC
                            | SEE_MASK_FLAG_NO_UI
                            | SEE_MASK_NOCLOSEPROCESS,
                        lpIDList: pidl.cast(),
                        nShow: SW_SHOWNORMAL.0,
                        ..Default::default()
                    };
                    let result = if cancelled() {
                        None
                    } else {
                        Some(ShellExecuteExW(&mut info))
                    };
                    CoTaskMemFree(Some(pidl.cast()));
                    result
                        .context("Отменено")?
                        .context("Windows не приняла запуск приложения")?;
                    Ok(info.hProcess)
                })
            }
            (Source::Link(path, ..), None) => {
                ensure!(
                    link_source(path.clone()).as_ref() == Some(&selected.source),
                    "Ярлык изменился. Повторите команду."
                );
                ensure!(!cancelled(), "Отменено");
                crate::launch::open(
                    &selected.name,
                    path.to_str().context("Некорректный путь ярлыка")?,
                    cancelled,
                )
            }
            _ => bail!("Не удалось проверить выбранное приложение"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent::{parse, plan};

    fn fake(entries: &[(&str, &str)]) -> Catalog {
        Catalog {
            entries: entries
                .iter()
                .map(|(name, id)| {
                    (
                        Candidate {
                            name: name.to_string(),
                            source: Source::Windows(id.to_string()),
                        },
                        None,
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn installed_names_and_aliases_prefer_exact_matches() {
        let list = fake(&[
            ("Steam", "a"),
            ("Steam", "a"),
            ("SteamVR", "b"),
            ("Telegram Desktop", "c"),
            ("Discord", "d"),
            ("Mozilla Firefox", "e"),
            ("Google Chrome", "f"),
            ("Microsoft Edge", "g"),
            ("Visual Studio Code", "h"),
            ("Notepad++", "i"),
        ]);
        for (phrase, id) in [
            ("открой стим", "a"),
            ("открой телеграм", "c"),
            ("open discord", "d"),
            ("открой мозилу", "e"),
            ("открой гугл хром", "f"),
            ("open edge", "g"),
            ("запусти VS Code", "h"),
            ("open Notepad++", "i"),
        ] {
            let actions = plan(phrase).unwrap();
            let choices = list.resolve(&actions).unwrap();
            assert_eq!(choices.len(), 1);
            assert!(!choices[0].needs_review());
            let actual = list.selected(&choices[0].query, &choices).unwrap();
            assert_eq!(actual.0.source, Source::Windows(id.into()), "{phrase}");
        }
        assert!(parse("открой мой ярлык").unwrap().confirmation());
        for phrase in [
            "open ../cmd",
            "open https://site.com",
            "открой файл.exe",
            "open -arg",
            "open +++",
            "open mail & calc",
        ] {
            assert!(parse(phrase).is_none(), "{phrase}");
        }
    }

    impl Catalog {
        pub(crate) fn example_choices() -> Vec<Choice> {
            fake(&[("Мой ярлык", "a"), ("Мой ярлык", "b")])
                .resolve(&plan("открой мой ярлык").unwrap())
                .unwrap()
        }
    }

    #[test]
    fn ambiguous_and_partial_matches_require_a_choice() {
        let list = fake(&[("Steam", "a"), ("Steam", "b"), ("Example Pro", "c")]);
        let steps = plan("тише и открой стим и открой example").unwrap();
        let mut found = list.resolve(&steps).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(Choice::needs_review));
        assert!(list.validate(&steps, &found).is_err());
        found[0].selected = Some(1);
        found[1].selected = Some(0);
        assert!(list.validate(&steps, &found).is_ok());
        let replaced = fake(&[("Steam", "a"), ("Steam", "replaced"), ("Example Pro", "c")]);
        assert!(replaced.validate(&steps, &found).is_err());
        assert!(list
            .resolve(&plan("громкость 50 и открой unknown").unwrap())
            .is_err());
    }

    #[test]
    fn local_links_are_optional_and_need_review() {
        let mut list = fake(&[]);
        let actions = plan("открой стим").unwrap();
        list.entries.push((
            Candidate {
                name: "Steam".into(),
                source: Source::Link(PathBuf::from("Steam.lnk"), SystemTime::UNIX_EPOCH, 72),
            },
            None,
        ));
        let choices = list.resolve(&actions).unwrap();
        assert!(choices[0].ready() && choices[0].needs_review());
        list.entries[0].0.source =
            Source::Link(PathBuf::from("Steam.lnk"), SystemTime::UNIX_EPOCH, 73);
        assert!(list.validate(&actions, &choices).is_err());
    }

    #[test]
    #[ignore = "Windows desktop profile required. Enumerate only, never launch."]
    fn installed_apps_read_only() {
        let _com = crate::desktop::Com::shell().unwrap();
        let t = std::time::Instant::now();
        let mut list = Catalog::default();
        list.read_windows(&|| false).unwrap();
        assert!(!list.entries.is_empty());
        let mut matched = 0;
        let mut unique = 0;
        for tool in crate::intent::TOOLS
            .iter()
            .filter(|t| t.action.app_query().is_some())
        {
            if let Ok(choices) = list.resolve(std::slice::from_ref(&tool.action)) {
                matched += 1;
                if choices[0].ready() {
                    unique += 1;
                } else {
                    eprintln!(
                        "{}: manual choice ({} suggestions)",
                        tool.en,
                        choices[0].candidates.len()
                    );
                }
                for candidate in &choices[0].candidates {
                    let (_, item) = list.entries.iter().find(|(c, _)| c == candidate).unwrap();
                    unsafe {
                        let pidl = SHGetIDListFromObject(item.as_ref().unwrap()).unwrap();
                        assert!(!pidl.is_null());
                        CoTaskMemFree(Some(pidl.cast()));
                    }
                }
            }
        }
        eprintln!(
            "Shell scan {:?}, matches {matched}, unique {unique}, no launches",
            t.elapsed()
        );
    }
}
