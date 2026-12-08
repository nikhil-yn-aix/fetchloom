//! `data.toml`: the datasets a project needs. people write it, and `add` and `remove` edit it in
//! place, keeping comments, order and spacing.

mod edit;
mod plain;
mod required;

use std::collections::BTreeMap;
use std::ops::Range;

use toml_edit::{Document, Item, Key, TableLike};

use crate::error::{Error, Kind, site};
use crate::glob::{self, Glob};
use crate::name;

use edit::not_toml;
#[cfg(test)]
pub(crate) use edit::with_exclusions;
pub(crate) use edit::{
    Edit, Narrowing, NewDataset, narrowed, outside, tables, with_dataset, with_datasets,
    with_datasets_from, with_output, with_set, without_datasets,
};
#[cfg(test)]
pub(crate) use plain::read_light;
pub(crate) use plain::{held, kept, parse_weight, plain_weight, read_plain};
use plain::{implied, light_weight, plain_count, private, read_counted};

pub(crate) const FILE: &str = "data.toml";
/// the data folder of a project whose data.toml names none.
pub(crate) const DATA_DIR: &str = "data";
/// the `path` that puts a dataset's files straight in the data folder.
pub(crate) const DATA_FOLDER_ITSELF: &str = ".";
/// the names the project's own files take beside data.toml, which no data folder may take.
const PROJECT_FILES: [&str; 3] = [FILE, "data.lock", "data.lock.d"];
/// the files git reads its rules from in a repository's folders, besides its `.git` folder.
const GIT_FILES: [&str; 3] = [".gitignore", ".gitattributes", ".gitmodules"];
/// folders whose files tools run with no one asking: git hooks, as husky or a hooks folder by its
/// usual name holds them, editor tasks, dev container commands and ci workflows.
const TOOL_FOLDERS: [&str; 5] = [".devcontainer", ".github", ".githooks", ".husky", ".vscode"];
const TOP_KEYS: [&str; 3] = [required::KEY, "project", "datasets"];
const PROJECT_KEYS: [&str; 1] = ["data_dir"];
const DATASET_KEYS: [&str; 10] = [
    "ref",
    "select",
    "exclude",
    "extract",
    "decompress",
    "members",
    "web_page",
    "copy",
    "path",
    "at",
];
/// the keys an output takes no value for: its files stay where and as its pipeline wrote them.
const NOT_FOR_OUTPUTS: [&str; 6] = [
    "path",
    "extract",
    "decompress",
    "copy",
    "web_page",
    "members",
];
/// the keys of the table that chooses the files of one archive.
const MEMBER_KEYS: [&str; 2] = ["select", "exclude"];

#[derive(Clone, Debug)]
pub(crate) struct Manifest {
    /// where datasets land, relative to the project, with `/` between folders.
    pub(crate) data_dir: String,
    pub(crate) datasets: BTreeMap<String, Entry>,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) source: Source,
    pub(crate) copy: bool,
    /// where the dataset lands inside the data folder, when not under its name: a folder, or
    /// [`DATA_FOLDER_ITSELF`].
    pub(crate) path: Option<String>,
    /// for an output, a dataset pinned from the project's own files where its pipeline wrote
    /// them, that folder, from the project's top.
    pub(crate) at: Option<String>,
    /// whether a run places its files in the data folder: false only for a dataset `fetchloom
    /// drop` freed here, which a run that does not name it leaves out.
    pub(crate) place: bool,
    /// each key's line in data.toml, as `data.toml:7   select = ["*.edf"]`, for messages.
    pub(crate) lines: Lines,
}

/// a dataset fetched from a source.
#[derive(Clone, Debug)]
pub(crate) struct Source {
    pub(crate) reference: String,
    pub(crate) select: Vec<Glob>,
    pub(crate) exclude: Vec<Glob>,
    pub(crate) extract: bool,
    /// whether each single compressed file, as `reads.fastq.gz`, lands decompressed, under its
    /// name without the ending.
    pub(crate) decompress: bool,
    /// which files of each archive it unpacks the dataset keeps.
    pub(crate) members: Members,
    /// whether a web page that answers where a file was expected is the data a person asked for,
    /// rather than a folder listing or a sign-in page to refuse.
    pub(crate) web_page: bool,
}

impl Source {
    /// whether an output with these patterns never takes the file at `inside`, a path in its
    /// folder. those files are what a repository, the system or a tool keeps there, git's
    /// placeholder, and what the patterns leave out. a .gitignore in the form of fetchloom's
    /// marker counts too, as `marker_form` tells once it reads one.
    pub(crate) fn leaves_out(&self, inside: &str, marker_form: impl FnOnce() -> bool) -> bool {
        let file = inside.rsplit('/').next().unwrap_or(inside);
        name::metadata(inside).is_some()
            || inside
                .split('/')
                .any(|part| name::made_by_system(part) || name::made_by_tool(part))
            || name::git_placeholder(file)
            || !(self.select.is_empty() || self.select.iter().any(|glob| glob.matches(inside)))
            || self.exclude.iter().any(|glob| glob.matches(inside))
            || (file == ".gitignore" && marker_form())
    }

    /// whether `other` takes the same files of its source as this: the same patterns, and
    /// archives and compressed files unpacked alike.
    pub(crate) fn same_settings(&self, other: &Source) -> bool {
        self.select == other.select
            && self.exclude == other.exclude
            && self.extract == other.extract
            && self.decompress == other.decompress
    }
}

/// what a dataset keeps of the archives it unpacks: a table per archive, keyed by its path as
/// data.lock gives it or by a glob, as `"shard-*.tar"`, for every archive that matches.
#[derive(Clone, Debug, Default)]
pub(crate) struct Members {
    tables: BTreeMap<String, MemberFilter>,
    /// the keys with a wildcard, as patterns, in data.toml's order.
    globs: Vec<(String, Glob)>,
}

/// the keys whose tables an archive's path finds.
enum Found<'m> {
    None,
    One(&'m str),
    /// two glob keys, and no key of the archive's own.
    Two(&'m str, &'m str),
}

impl Members {
    pub(crate) fn new() -> Members {
        Members::default()
    }

    /// adds `filter` under `key`, a glob when it reads as a pattern, else one archive's path.
    fn insert(&mut self, key: String, filter: MemberFilter) {
        if key.contains(['*', '?', '['])
            && let Ok(glob) = Glob::new(&key)
        {
            self.globs.push((key.clone(), glob));
        }
        self.tables.insert(key, filter);
    }

    /// every table with its key, in key order.
    pub(crate) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, MemberFilter> {
        self.tables.iter()
    }

    fn found(&self, archive: &str) -> Found<'_> {
        if let Some((key, _)) = self.tables.get_key_value(archive) {
            return Found::One(key);
        }
        let mut globs = self
            .globs
            .iter()
            .filter(|(_, glob)| glob.matches(archive))
            .map(|(key, _)| key.as_str());
        match (globs.next(), globs.next()) {
            (None, _) => Found::None,
            (Some(key), None) => Found::One(key),
            (Some(first), Some(second)) => Found::Two(first, second),
        }
    }

    /// the table for `archive`, its path in `dataset` as data.lock gives it, with its key: the
    /// archive's own, which wins, or else the one glob key that matches. `project.invalid` when
    /// two glob keys match and it has no table of its own.
    pub(crate) fn of(
        &self,
        dataset: &str,
        archive: &str,
    ) -> Result<Option<(&str, &MemberFilter)>, Error> {
        match self.found(archive) {
            Found::None => Ok(None),
            Found::One(key) => Ok(Some((key, &self.tables[key]))),
            Found::Two(first, second) => {
                let mut error = Error::new(
                    Kind::ProjectInvalid,
                    format!(
                        "members.\"{first}\" and members.\"{second}\" in datasets.{dataset} both match {archive}"
                    ),
                );
                for key in [first, second] {
                    if let Some(line) = self.tables[key].lines.get("members") {
                        error = error.detail(line.clone());
                    }
                }
                Err(error.help(format!(
                    "change one key so only one matches it, or give it a table of its own, as [datasets.{dataset}.members.\"{archive}\"], which wins over both"
                )))
            }
        }
    }

    /// [`Members::of`] for a reader that cannot refuse, as gc deciding what to keep: none when two
    /// glob keys match, so every file counts. planning refuses that data.toml.
    pub(crate) fn get(&self, archive: &str) -> Option<&MemberFilter> {
        match self.found(archive) {
            Found::One(key) => Some(&self.tables[key]),
            Found::None | Found::Two(..) => None,
        }
    }

    /// the tables, in key order, whose keys neither name nor match any of `archives`.
    pub(crate) fn unmatched<'m>(
        &'m self,
        archives: &'m [&str],
    ) -> impl Iterator<Item = (&'m str, &'m MemberFilter)> {
        let matched = |key: &str| {
            archives.contains(&key)
                || self.globs.iter().any(|(glob_key, glob)| {
                    glob_key == key && archives.iter().any(|archive| glob.matches(archive))
                })
        };
        self.tables
            .iter()
            .filter(move |(key, _)| !matched(key))
            .map(|(key, filter)| (key.as_str(), filter))
    }
}

impl<'m> IntoIterator for &'m Members {
    type Item = (&'m String, &'m MemberFilter);
    type IntoIter = std::collections::btree_map::Iter<'m, String, MemberFilter>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// each key's line in data.toml, by its key, for messages. a table has few keys, so they are a
/// list: a map's first node holds room for eleven, about 450 bytes a dataset.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lines(Vec<(&'static str, String)>);

impl Lines {
    /// the line of `key`, if the table has it.
    pub(crate) fn get(&self, key: &str) -> Option<&String> {
        self.0
            .iter()
            .find(|(held, _)| *held == key)
            .map(|(_, line)| line)
    }

    /// keeps `line` as `key`'s, in place of any it had.
    pub(crate) fn insert(&mut self, key: &'static str, line: String) {
        match self.0.iter_mut().find(|(held, _)| *held == key) {
            Some((_, held)) => *held = line,
            None => self.0.push((key, line)),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

impl Extend<(&'static str, String)> for Lines {
    fn extend<I: IntoIterator<Item = (&'static str, String)>>(&mut self, lines: I) {
        for (key, line) in lines {
            self.insert(key, line);
        }
    }
}

#[cfg(test)]
impl std::ops::Index<&str> for Lines {
    type Output = String;

    fn index(&self, key: &str) -> &String {
        self.get(key).unwrap_or_else(|| panic!("no line for {key}"))
    }
}

/// the files kept of each archive the key covers, by their paths in it, top folder included.
/// they change where files go, not what data.lock pins, so they stay out of the spec.
#[derive(Clone, Debug)]
pub(crate) struct MemberFilter {
    pub(crate) select: glob::Set,
    pub(crate) exclude: glob::Set,
    /// the table's line in data.toml, as `members`, and each key's, for messages.
    pub(crate) lines: Lines,
}

impl MemberFilter {
    /// whether the dataset keeps the file at `path` inside the archive.
    pub(crate) fn keeps(&self, path: &str) -> bool {
        (self.select.is_empty() || self.select.matches(path)) && !self.exclude.matches(path)
    }
}

impl Entry {
    /// whether the dataset is an import: files from this machine, pinned by their bytes.
    pub(crate) fn is_import(&self) -> bool {
        crate::source::local::is_imported(&self.source.reference)
    }

    /// whether the dataset is an output: its tree is the one its pipeline wrote at `at`, extra
    /// files there count, and its files stay writable.
    pub(crate) fn is_output(&self) -> bool {
        self.at.is_some()
    }
}

impl Manifest {
    /// the output whose folder holds `path`, a path in the project, with that folder as data.toml
    /// spells it: every file there is the output's.
    pub(crate) fn output_holding(&self, path: &str) -> Option<(&str, &str)> {
        self.datasets.iter().find_map(|(name, entry)| {
            let at = entry.at.as_deref()?;
            let inside = path
                .strip_prefix(at)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
            inside.then_some((name.as_str(), at))
        })
    }

    /// data.toml's `text` read: line by line, as [`read_counted`] reads it, when it holds only what
    /// `add` writes, else by the parser.
    pub(crate) fn parse(text: &str) -> Result<Manifest, Error> {
        Manifest::parse_weighed(text, false)
    }

    /// [`Manifest::parse`] of data.toml's `text`. when `weighed`, it refuses the text before
    /// reading it if the read would overrun the room a container leaves, as
    /// [`PER_ITEM`](plain::PER_ITEM) and [`LIGHT_PER_DATASET`](plain::LIGHT_PER_DATASET) count it
    /// and [`crate::project::lock::fits_manifest`] weighs it.
    pub(crate) fn parse_weighed(text: &str, weighed: bool) -> Result<Manifest, Error> {
        #[cfg(test)]
        tests::reading();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let light = plain_count(text);
        if weighed {
            let need = light.map_or_else(|| parse_weight(text), |count| light_weight(text, count));
            crate::project::lock::fits_manifest(text.len() as u64, need)?;
        }
        if let Some(count) = light {
            return Ok(read_counted(text, count));
        }
        Manifest::parse_tree(text)
    }

    /// data.toml's `text`, with no byte-order mark, read by the parser into its tree first.
    fn parse_tree(text: &str) -> Result<Manifest, Error> {
        let document = Document::parse(text).map_err(|err| not_toml(text, &err))?;
        let root = document.as_table();
        let reader = Reader {
            text,
            starts: std::cell::OnceCell::new(),
            private: Some(private(root)),
        };
        // before any other key, so a key a newer fetchloom added is not what stops the read
        if let Some(item) = root.get(required::KEY) {
            reader.required(item, required::RUNNING)?;
        }
        reader.known(root, &TOP_KEYS, "")?;
        let data_dir = match root.get("project") {
            None => DATA_DIR.to_owned(),
            Some(item) => {
                let project = item.as_table_like().ok_or_else(|| {
                    reader.error(
                        item.span(),
                        "[project] in data.toml must be a table".to_owned(),
                    )
                })?;
                reader.known(project, &PROJECT_KEYS, " in [project]")?;
                match project.get("data_dir") {
                    None => DATA_DIR.to_owned(),
                    Some(item) => reader.relative(item, "data_dir")?,
                }
            }
        };
        let mut datasets = BTreeMap::new();
        if let Some(item) = root.get("datasets") {
            let table = item.as_table_like().ok_or_else(|| {
                reader.error(
                    item.span(),
                    "datasets in data.toml must be a table".to_owned(),
                )
            })?;
            for (name, item) in table.iter() {
                let entry = reader.entry(table, name, item)?;
                datasets.insert(name.to_owned(), entry);
            }
        }
        for (name, entry) in &datasets {
            refuse_holding_data(name, entry, &data_dir)?;
        }
        Ok(Manifest { data_dir, datasets })
    }

    /// the datasets `names` taken out of this manifest into a manifest of their own, with the same
    /// data folder. what stays is what [`Manifest::parse`] reads of data.toml without them, except
    /// that the lines each entry cites still count the lines of the text read.
    pub(crate) fn take(&mut self, names: &[String]) -> Manifest {
        let datasets = names
            .iter()
            .filter_map(|name| self.datasets.remove_entry(name))
            .collect();
        Manifest {
            data_dir: self.data_dir.clone(),
            datasets,
        }
    }
}

/// reads data.toml's items into types, pointing at the line of any mistake.
struct Reader<'a> {
    text: &'a str,
    /// where each line begins, found the first time a line is cited.
    starts: std::cell::OnceCell<Vec<usize>>,
    /// the spans [`private`] gives. invalid TOML has none it can trust, so each line it cites is
    /// shown as [`plain::masked_line`] shows it.
    private: Option<Vec<Range<usize>>>,
}

impl Reader<'_> {
    fn entry(&self, datasets: &dyn TableLike, name: &str, item: &Item) -> Result<Entry, Error> {
        let key_span = datasets.key(name).and_then(Key::span);
        if let Some(problem) = name::dataset_name_problem(name) {
            let error = self
                .error(key_span, format!("\"{name}\" is not a valid dataset name"))
                .detail(problem);
            return Err(match name::dataset_name(name) {
                Some(suggested) => error.help(format!(
                    "rename it to \"{suggested}\" in data.toml, then run the same command again"
                )),
                None => error.help("rename it in data.toml with lowercase letters, digits, - and _, then run the same command again"),
            });
        }
        let table = item.as_table_like().ok_or_else(|| {
            self.error(
                item.span(),
                format!("datasets.{name} in data.toml must be a table with a ref"),
            )
        })?;
        self.known(table, &DATASET_KEYS, &format!(" in datasets.{name}"))?;
        let mut lines = Lines::default();
        for key in DATASET_KEYS {
            if let Some(span) = table.key(key).and_then(Key::span) {
                lines.insert(key, self.cite(span.start));
            }
        }
        if table.contains_key("members") && table.iter().all(|(key, _)| key == "members") {
            return Err(self.left_members(datasets, table, name, item.span().or(key_span)));
        }
        let at = table
            .get("at")
            .map(|item| self.relative(item, "at"))
            .transpose()?;
        let mut source = self.source(table, name, item.span().or(key_span))?;
        if let Some(at) = &at {
            self.output(table, name, at, &source)?;
            source.extract = false;
        }
        Ok(Entry {
            source,
            copy: self.boolean(table.get("copy"), "copy", false)?,
            path: table
                .get("path")
                .map(|item| self.relative(item, "path"))
                .transpose()?,
            at,
            place: true,
            lines,
        })
    }

    /// refuses what an output at `at`, the dataset `name` whose table is `table`, cannot take: a
    /// key that would move, unpack, link or fetch its files, or a ref other than an import's.
    fn output(
        &self,
        table: &dyn TableLike,
        name: &str,
        at: &str,
        source: &Source,
    ) -> Result<(), Error> {
        if let Some(key) = NOT_FOR_OUTPUTS
            .into_iter()
            .find(|key| table.contains_key(key))
        {
            return Err(self
                .error(
                    table.key(key).and_then(Key::span),
                    format!(
                        "datasets.{name} is an output, kept at {at} as its pipeline wrote it, so it takes no {key}"
                    ),
                )
                .help(format!("remove {key} from datasets.{name} in data.toml")));
        }
        if !crate::source::local::is_imported(&source.reference) {
            return Err(self
                .error(
                    table.get("ref").and_then(Item::span),
                    format!(
                        "datasets.{name} has at = \"{at}\", which only an output pinned from the project's own files has, so its ref must be \"{}\"",
                        crate::source::local::IMPORTED
                    ),
                )
                .help("to choose where a fetched dataset lands in the data folder, use path instead of at"));
        }
        Ok(())
    }

    /// the refusal of `name`, a dataset with members tables alone, as when only its own table was
    /// renamed. it names the new table when a single other ref ends in a file those tables name.
    fn left_members(
        &self,
        datasets: &dyn TableLike,
        table: &dyn TableLike,
        name: &str,
        span: Option<Range<usize>>,
    ) -> Error {
        let archives: Vec<&str> = table
            .get("members")
            .and_then(Item::as_table_like)
            .map_or_default(|members| members.iter().map(|(archive, _)| archive).collect());
        let example = archives.first().copied().unwrap_or("<archive>");
        let links_to = |reference: &str| {
            let bare = reference.split(['?', '#']).next().unwrap_or(reference);
            let file = bare.rsplit('/').next().unwrap_or(bare);
            archives
                .iter()
                .any(|archive| archive.rsplit('/').next() == Some(file))
        };
        let renamed: Vec<&str> = datasets
            .iter()
            .filter(|(other, item)| {
                *other != name
                    && item
                        .as_table_like()
                        .and_then(|entry| entry.get("ref"))
                        .and_then(Item::as_str)
                        .is_some_and(links_to)
            })
            .map(|(other, _)| other)
            .collect();
        let error = self.error(
            span,
            format!("datasets.{name} in data.toml has members tables but no ref"),
        );
        error.help(match renamed.as_slice() {
            [new] => format!(
                "if {name} is now {new}, rename its members tables too, as [datasets.{new}.members.\"{example}\"]"
            ),
            _ => format!(
                "if {name} was renamed, rename its members tables with it, as [datasets.<new name>.members.\"{example}\"], or remove them"
            ),
        })
    }

    /// the source of a dataset fetched from one, which `table` names with its ref.
    fn source(
        &self,
        table: &dyn TableLike,
        name: &str,
        span: Option<Range<usize>>,
    ) -> Result<Source, Error> {
        let Some(reference) = table.get("ref") else {
            return Err(self
                .error(span, format!("datasets.{name} in data.toml has no ref"))
                .help("add a line such as ref = \"zenodo:3608990\""));
        };
        let reference = self.string(reference, "ref")?.trim().to_owned();
        if reference.is_empty() {
            return Err(self.error(
                table.get("ref").and_then(Item::span),
                format!("datasets.{name} has an empty ref"),
            ));
        }
        // data.lock tells entries apart by their text, which a line break inside a ref could fake
        if reference.contains(char::is_control) {
            let place = table
                .get("ref")
                .and_then(Item::span)
                .map(|span| self.cite(span.start));
            let error = Error::new(
                Kind::ProjectInvalid,
                format!(
                    "the ref of datasets.{name} holds a line break or another control character"
                ),
            )
            .help("write the ref on one line, without tabs");
            // the line may hold a key, so only its place is shown
            return Err(
                match place
                    .as_deref()
                    .and_then(|line| line.split_whitespace().next())
                {
                    Some(place) => error.detail(place.to_owned()),
                    None => error,
                },
            );
        }
        let mut select = self.patterns(table.get("select"), "select")?;
        // a link to one file or folder means that file or folder, as `add` writes it, unless
        // select says otherwise
        if select.is_empty() {
            select = implied(&reference);
        }
        let extract = self.boolean(table.get("extract"), "extract", true)?;
        Ok(Source {
            reference,
            select,
            exclude: self.patterns(table.get("exclude"), "exclude")?,
            extract,
            decompress: self.boolean(table.get("decompress"), "decompress", false)?,
            members: self.members(table, name, extract)?,
            web_page: self.boolean(table.get("web_page"), "web_page", false)?,
        })
    }

    /// the tables under `members`, by archive path. they choose among files fetchloom unpacks,
    /// so a dataset that keeps its archives packed refuses them.
    fn members(&self, table: &dyn TableLike, name: &str, extract: bool) -> Result<Members, Error> {
        let Some(item) = table.get("members") else {
            return Ok(Members::new());
        };
        let span = table
            .key("members")
            .and_then(Key::span)
            .or_else(|| item.span());
        let archives = item.as_table_like().ok_or_else(|| {
            self.error(
                span.clone(),
                format!("members in datasets.{name} must be a table for each archive"),
            )
            .help(format!(
                "write it as [datasets.{name}.members.\"<archive>\"] with select or exclude"
            ))
        })?;
        let mut members = Members::new();
        for (archive, item) in archives.iter() {
            let span = archives
                .key(archive)
                .and_then(Key::span)
                .or_else(|| item.span())
                .or_else(|| span.clone());
            if !extract {
                return Err(self
                    .error(
                        span,
                        format!("members in datasets.{name} chooses files inside archives, but extract = false keeps them packed"),
                    )
                    .help("remove the members tables, or remove extract = false"));
            }
            let filter = item.as_table_like().ok_or_else(|| {
                self.error(
                    span.clone(),
                    format!(
                        "members.\"{archive}\" in datasets.{name} must be a table with select or exclude"
                    ),
                )
            })?;
            self.known(
                filter,
                &MEMBER_KEYS,
                &format!(" in datasets.{name}.members.\"{archive}\""),
            )?;
            let mut lines = Lines::default();
            lines.extend(span.map(|span| ("members", self.cite(span.start))));
            for key in MEMBER_KEYS {
                if let Some(span) = filter.key(key).and_then(Key::span) {
                    lines.insert(key, self.cite(span.start));
                }
            }
            let select = self.patterns(filter.get("select"), "select")?;
            let exclude = self.patterns(filter.get("exclude"), "exclude")?;
            members.insert(
                archive.to_owned(),
                MemberFilter {
                    select: glob::Set::new(select),
                    exclude: glob::Set::new(exclude),
                    lines,
                },
            );
        }
        Ok(members)
    }

    /// refuses any key not in `known`, suggesting the closest one.
    fn known(&self, table: &dyn TableLike, known: &[&str], within: &str) -> Result<(), Error> {
        for (key, _) in table.iter() {
            if !known.contains(&key) {
                let error = self.error(
                    table.key(key).and_then(Key::span),
                    format!("data.toml has a key fetchloom does not know: \"{key}\"{within}"),
                );
                return Err(match name::closest(key, known.iter().copied()) {
                    _ if key == required::KEY => error.help(format!(
                        "{key} goes at the top of data.toml, above every [table]"
                    )),
                    Some(best) => error.help(format!("did you mean `{best}`?")),
                    None => error.help(format!("the keys here are {}", known.join(", "))),
                });
            }
        }
        Ok(())
    }

    /// refuses data.toml when its `required_version`, `item`, leaves out fetchloom `running`, or
    /// is no range of versions.
    fn required(&self, item: &Item, running: &str) -> Result<(), Error> {
        let written = self.string(item, required::KEY)?;
        let range = required::Range::parse(written).map_err(|reason| {
            self.error(
                item.span(),
                format!(
                    "{} = \"{written}\" in data.toml is refused because {reason}",
                    required::KEY
                ),
            )
            .help("write the fetchloom versions the project works with as comparisons, such as \">=0.1.0\" for 0.1.0 or newer")
        })?;
        match range.verdict(running) {
            required::Verdict::Allowed => Ok(()),
            verdict => Err(self
                .error(
                    item.span(),
                    format!("this project needs fetchloom {range}, and this one is {running}"),
                )
                .help(range.help(verdict))),
        }
    }

    fn string<'b>(&self, item: &'b Item, key: &str) -> Result<&'b str, Error> {
        item.as_str().ok_or_else(|| {
            self.error(
                item.span(),
                format!("{key} in data.toml must be a string in quotes"),
            )
        })
    }

    fn boolean(&self, item: Option<&Item>, key: &str, default: bool) -> Result<bool, Error> {
        item.map_or(Ok(default), |item| {
            item.as_bool().ok_or_else(|| {
                self.error(
                    item.span(),
                    format!("{key} in data.toml must be true or false"),
                )
            })
        })
    }

    /// a path inside the project, as [`folder`] reads it, written for `key` in `item`.
    fn relative(&self, item: &Item, key: &str) -> Result<String, Error> {
        let written = self.string(item, key)?;
        folder(written, key).map_err(|(reason, help)| {
            self.error(
                item.span(),
                format!("{key} = \"{written}\" in data.toml is refused because {reason}"),
            )
            .help(help)
        })
    }

    /// one pattern or a list of them.
    fn patterns(&self, item: Option<&Item>, key: &str) -> Result<Vec<Glob>, Error> {
        let Some(item) = item else {
            return Ok(Vec::new());
        };
        let texts: Vec<(&str, Option<Range<usize>>)> = if let Some(text) = item.as_str() {
            vec![(text, item.span())]
        } else if let Some(array) = item.as_array() {
            array
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(|text| (text, value.span()))
                        .ok_or_else(|| {
                            self.error(
                                value.span(),
                                format!("every pattern in {key} must be a string in quotes"),
                            )
                        })
                })
                .collect::<Result<_, _>>()?
        } else {
            return Err(self.error(
                item.span(),
                format!("{key} in data.toml must be a pattern or a list of patterns"),
            ));
        };
        texts
            .into_iter()
            .map(|(text, span)| {
                Glob::new(text)
                    .map_err(|reason| self.error(span, format!("the {key} pattern {reason}")))
            })
            .collect()
    }

    fn error(&self, span: Option<Range<usize>>, message: String) -> Error {
        let error = Error::new(Kind::ProjectInvalid, message);
        match span {
            Some(span) => error.detail(self.cite(span.start)),
            None => error,
        }
    }

    /// the line holding `offset`, as `data.toml:7   select = ["*.edf"]`.
    fn cite(&self, offset: usize) -> String {
        let offset = offset.min(self.text.len());
        // the lines are found once, since a large data.toml cites every key of every dataset
        let starts = self.starts.get_or_init(|| {
            std::iter::once(0)
                .chain(self.text.match_indices('\n').map(|(at, _)| at + 1))
                .collect()
        });
        let line = starts.partition_point(|&start| start <= offset);
        let start = starts[line - 1];
        let end = self.text[start..]
            .find('\n')
            .map_or(self.text.len(), |at| start + at);
        let written = self.text[start..end].trim();
        let shown = match &self.private {
            Some(spans) => {
                let after = spans.partition_point(|span| span.start < end);
                let private = after > 0 && spans[after - 1].end > start;
                (!private).then(|| written.to_owned())
            }
            None => plain::masked_line(written),
        };
        match shown {
            Some(shown) => format!("{FILE}:{line}   {shown}"),
            None => format!("{FILE}:{line}"),
        }
    }
}

/// a path inside the project, written for `key`. it may not climb out of the project. it is read
/// as written, so a space is kept and a folder ending in one is refused, as windows drops it. a
/// leading `./` and a trailing `/` name the same folder without them. a dataset's `path` may also
/// be [`DATA_FOLDER_ITSELF`], the data folder. `data_dir` and an output's `at` are folders from
/// the project's top, held to the same rules. a refused one gives why, and what to write instead.
pub(crate) fn folder(written: &str, key: &str) -> Result<String, (String, String)> {
    let from_top = key == "data_dir" || key == "at";
    let own_folder = if key == "at" {
        "use a folder of its own inside the project, such as results"
    } else {
        "use a folder of its own inside the project, such as data"
    };
    let mut text = written.trim_end_matches('/');
    while let Some(rest) = text.strip_prefix("./") {
        text = rest;
    }
    let refused = |reason: &str, help: &str| Err((reason.to_owned(), help.to_owned()));
    if let Some(reason) = name::metadata(text) {
        let outside = if reason == name::OWN_FOLDER {
            ".fetchloom"
        } else {
            "the repository's metadata"
        };
        return refused(reason, &format!("choose a {key} outside {outside}"));
    }
    if shorthand(text) {
        let inside = if from_top {
            "the project"
        } else {
            "the data folder"
        };
        return refused(
            &format!(
                "fetchloom does not expand ~ or $NAME, and the folder is always inside {inside}"
            ),
            concat!(
                "to keep data on a scratch disk, make the data folder a link to a folder there and run `fetchloom settings set data_links <that folder>`, then set FETCHLOOM_CACHE to a folder on the same disk, so files are linked rather than copied. see ",
                site!("user/guides/clusters/#keep-the-project-and-the-cache-on-one-drive")
            ),
        );
    }
    if text == DATA_FOLDER_ITSELF {
        let mixed = "it would mix data with the project's own files";
        return match key {
            "path" => Ok(text.to_owned()),
            "at" => refused(mixed, own_folder),
            _ => refused(mixed, "use a folder inside the project, such as data"),
        };
    }
    let named = |names: &[&str], part: &str| {
        let part = name::fold(part);
        names.iter().any(|known| name::fold(known) == part)
    };
    let first = text.split('/').next().unwrap_or_default();
    let part_of = |names: &[&str]| text.split('/').find(|part| named(names, part));
    let reason = if !from_top {
        None
    } else if named(&PROJECT_FILES, first) {
        Some(format!(
            "{first} is the name of one of the project's own files"
        ))
    } else if let Some(file) = part_of(&GIT_FILES) {
        // git reads these files in any folder, and a folder of that name stands in for one
        Some(format!("{file} is the name of a file git reads"))
    } else {
        // data placed there would run as code, as a hook husky points git at runs on commit
        part_of(&TOOL_FOLDERS)
            .map(|folder| format!("{folder} is a folder other tools run files from"))
    };
    if let Some(reason) = reason {
        return refused(&reason, own_folder);
    }
    if let Some(reason) = name::escapes(text) {
        let help = match key {
            "path" if text.is_empty() => "use \".\" for the data folder itself",
            "path" => {
                "use a folder inside the data folder, with / between folders, or \".\" for the data folder itself"
            }
            _ => "use a folder inside the project, with / between folders",
        };
        return refused(reason, help);
    }
    // a data.toml is shared with windows clones, where every file would hit the same name
    match name::unportable(text) {
        None => Ok(text.to_owned()),
        Some(reason) => {
            let such = if key == "data_dir" {
                ", such as data"
            } else {
                ""
            };
            refused(
                &reason,
                &format!(
                    "choose a {key} every system can store, since clones on windows read the same data.toml{such}"
                ),
            )
        }
    }
}

/// whether the folder `at` is or holds the data folder `data_dir`, where fetched datasets land, as
/// a disk that ignores case or unicode composition sees the two.
pub(crate) fn holds_data(at: &str, data_dir: &str) -> bool {
    let (at, data) = (name::fold(at), name::fold(data_dir));
    at == data || data.starts_with(&format!("{at}/"))
}

/// refuses an output of `name` whose folder [`holds_data`].
fn refuse_holding_data(name: &str, entry: &Entry, data_dir: &str) -> Result<(), Error> {
    let Some(at) = &entry.at else {
        return Ok(());
    };
    if !holds_data(at, data_dir) {
        return Ok(());
    }
    let error = Error::new(
        Kind::ProjectInvalid,
        format!(
            "at = \"{at}\" in datasets.{name} holds the data folder {data_dir}, where fetched datasets land"
        ),
    );
    let error = match entry.lines.get("at") {
        Some(line) => error.detail(line.clone()),
        None => error,
    };
    Err(error.help("pin the output in a folder of its own, such as data/processed or results"))
}

/// whether a folder is shell shorthand a person may expect expanded, as `~` or `${SCRATCH}`.
fn shorthand(folder: &str) -> bool {
    folder.starts_with(['~', '$'])
        || folder
            .split('$')
            .skip(1)
            .any(|after| after.starts_with(|c: char| c.is_ascii_alphabetic() || "_{".contains(c)))
}

#[cfg(test)]
pub(crate) mod tests;
