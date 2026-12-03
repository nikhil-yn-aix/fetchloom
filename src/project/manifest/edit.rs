//! edits of data.toml's text in place, so a dataset added, removed, narrowed or copied leaves every
//! other line, comment and blank line as the person wrote it.

use std::collections::BTreeMap;
use std::ops::Bound;

use toml_edit::{Array, DocumentMut, Item, Table, TableLike, TomlError, Value};

use super::{MEMBER_KEYS, Reader};
use crate::error::{Error, Kind};

/// a dataset `add` writes into data.toml.
#[derive(Clone, Copy)]
pub(crate) struct NewDataset<'a> {
    pub(crate) name: &'a str,
    pub(crate) reference: &'a str,
    pub(crate) select: &'a [String],
    pub(crate) exclude: &'a [String],
    pub(crate) extract: bool,
    pub(crate) decompress: bool,
    pub(crate) web_page: bool,
}

impl NewDataset<'_> {
    /// the dataset's table, as data.toml writes it.
    fn table(&self) -> Table {
        let mut table = Table::new();
        table.insert("ref", toml_edit::value(self.reference));
        for (key, patterns) in [("select", self.select), ("exclude", self.exclude)] {
            if !patterns.is_empty() {
                table.insert(key, toml_edit::value(patterns.iter().collect::<Array>()));
            }
        }
        if !self.extract {
            table.insert("extract", toml_edit::value(false));
        }
        if self.decompress {
            table.insert("decompress", toml_edit::value(true));
        }
        if self.web_page {
            table.insert("web_page", toml_edit::value(true));
        }
        table
    }

    /// the refusal of a data.toml whose datasets are written inline, where no table can go.
    fn refused_inline(&self) -> Error {
        let reference = crate::shown::mask_query(self.reference);
        Error::new(
            Kind::ProjectInvalid,
            "data.toml writes its datasets inline, so fetchloom cannot add to them",
        )
        .help(format!(
            "add [datasets.{}] with ref = \"{reference}\" by hand",
            self.name
        ))
    }
}

/// data.toml's text with one more dataset, or a new file of just it. it goes before the dataset
/// whose name follows, so two people adding different datasets rarely change the same lines.
pub(crate) fn with_dataset(
    text: &str,
    name: &str,
    reference: &str,
    select: &[String],
    exclude: &[String],
    extract: bool,
) -> Result<String, Error> {
    let added = NewDataset {
        name,
        reference,
        select,
        exclude,
        extract,
        decompress: false,
        web_page: false,
    };
    let mut document = editable(text)?;
    if !put(&mut document, name, added.table()) {
        return Err(added.refused_inline());
    }
    Ok(document.to_string())
}

/// data.toml's text with the output `name` added: files of the project pinned where they are at
/// `at`, with the patterns that choose them.
pub(crate) fn with_output(
    text: &str,
    name: &str,
    at: &str,
    select: &[String],
    exclude: &[String],
) -> Result<String, Error> {
    let added = NewDataset {
        name,
        reference: crate::source::local::IMPORTED,
        select,
        exclude,
        extract: true,
        decompress: false,
        web_page: false,
    };
    let mut table = Table::new();
    table.insert("ref", toml_edit::value(added.reference));
    table.insert("at", toml_edit::value(at));
    for (key, patterns) in [("select", select), ("exclude", exclude)] {
        if !patterns.is_empty() {
            table.insert(key, toml_edit::value(patterns.iter().collect::<Array>()));
        }
    }
    let mut document = editable(text)?;
    if !put(&mut document, name, table) {
        return Err(added.refused_inline());
    }
    Ok(document.to_string())
}

/// data.toml's text with `key = true` on the dataset `name`, as `add --web-page` and `add
/// --decompress` write it once the dataset is in.
pub(crate) fn with_set(text: &str, name: &str, key: &str) -> Result<String, Error> {
    let mut document = editable(text)?;
    if let Some(table) = document
        .get_mut("datasets")
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
    {
        table.insert(key, toml_edit::value(true));
    }
    Ok(document.to_string())
}

/// data.toml's text with each of `added`, placed as [`with_dataset`] places one, and read and
/// written once however many there are. datasets that go before the same one go in name order.
pub(crate) fn with_datasets(text: &str, added: &[NewDataset<'_>]) -> Result<String, Error> {
    let Some(first) = added.first() else {
        return Ok(text.to_owned());
    };
    let mut document = editable(text)?;
    let blank_line_first = !document.as_table().is_empty();
    let datasets = match document.get("datasets") {
        None => None,
        Some(item) => Some(item.as_table().ok_or_else(|| first.refused_inline())?),
    };
    // the datasets written with a header, which a new one can go before, and where each is
    let placed: BTreeMap<String, isize> = datasets
        .into_iter()
        .flat_map(Table::iter)
        .filter_map(|(name, item)| {
            let table = item.as_table().filter(|table| !table.is_dotted())?;
            Some((name.to_owned(), table.position()?))
        })
        .collect();
    let mut sorted: Vec<&NewDataset<'_>> = added.iter().collect();
    sorted.sort_by_key(|added| added.name);
    let mut last = Vec::new();
    let mut before: BTreeMap<isize, (&str, Vec<&NewDataset<'_>>)> = BTreeMap::new();
    for added in sorted {
        let next = placed
            .range::<str, _>((Bound::Excluded(added.name), Bound::Unbounded))
            .next();
        match next {
            Some((next, position)) => {
                before
                    .entry(*position)
                    .or_insert((next.as_str(), Vec::new()))
                    .1
                    .push(added);
            }
            None => last.push(added),
        }
    }
    // each new dataset's blank line or note above it, and the comments of the one it goes
    // before, as `insert_before` gives them
    let has_values = document.iter().any(|(_, item)| item.is_value());
    let first_table = first_position(document.as_table());
    let notes: Vec<(String, String)> = before
        .iter()
        .map(|(position, (next, _))| {
            let following = datasets
                .and_then(|datasets| datasets.get(next))
                .and_then(Item::as_table)
                .map_or("", prefix);
            let (note, theirs) = split_note(following);
            let is_first = !has_values && first_table.is_none_or(|first| first >= *position);
            let above = if note.is_empty() && !is_first {
                "\n"
            } else {
                note
            };
            (above.to_owned(), format!("\n{theirs}"))
        })
        .collect();
    let mut room = Vec::with_capacity(before.len());
    let mut going = 0;
    for (position, (_, tables)) in &before {
        going += tables.len();
        room.push((*position, going));
    }
    make_room(document.as_table_mut(), &room);
    let datasets = document.entry("datasets").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let Some(datasets) = datasets.as_table_mut() else {
        return Err(first.refused_inline());
    };
    // the last go first, so each takes the place after the datasets there are, as a table
    // without a place of its own follows the one before it
    for (index, added) in last.into_iter().enumerate() {
        let mut table = added.table();
        let above = if index > 0 || blank_line_first {
            "\n"
        } else {
            ""
        };
        table.decor_mut().set_prefix(above);
        datasets.insert(added.name, Item::Table(table));
    }
    let mut moved = 0;
    for ((position, (next, tables)), (above, theirs)) in before.into_iter().zip(notes) {
        let first = position.saturating_add_unsigned(moved);
        for (at, (index, added)) in (first..).zip(tables.iter().enumerate()) {
            let mut table = added.table();
            table.set_position(Some(at));
            table
                .decor_mut()
                .set_prefix(if index == 0 { above.as_str() } else { "\n" });
            datasets.insert(added.name, Item::Table(table));
        }
        moved += tables.len();
        if let Some(following) = datasets.get_mut(next).and_then(Item::as_table_mut) {
            following.decor_mut().set_prefix(theirs);
        }
    }
    Ok(document.to_string())
}

/// moves every table later by as many places as tables go before it. `room` lists, in order,
/// each place where tables go, with how many tables go at or before that place.
fn make_room(table: &mut Table, room: &[(isize, usize)]) {
    let later = |position: isize| {
        let at = room.partition_point(|(place, _)| *place <= position);
        at.checked_sub(1).map_or(0, |at| room[at].1)
    };
    let mut shift = |table: &mut Table| {
        if let Some(position) = table.position() {
            table.set_position(Some(position.saturating_add_unsigned(later(position))));
        }
        make_room(table, room);
    };
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => shift(table),
            Item::ArrayOfTables(array) => array.iter_mut().for_each(&mut shift),
            _ => {}
        }
    }
}

/// puts `table` as the dataset `name` before the one whose name follows, or last, with the
/// comments touching its header; false when the datasets are written inline.
fn put(document: &mut DocumentMut, name: &str, mut table: Table) -> bool {
    let blank_line_first = !document.as_table().is_empty();
    let datasets = document.entry("datasets").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let Some(datasets) = datasets.as_table_mut() else {
        return false;
    };
    let touching = split_note(prefix(&table)).1.to_owned();
    let next = successor(datasets, name);
    let above = if blank_line_first { "\n" } else { "" };
    table.decor_mut().set_prefix(format!("{above}{touching}"));
    table.set_position(None);
    datasets.insert(name, Item::Table(table));
    if let Some(next) = next {
        insert_before(document, name, &next, &touching);
    }
    true
}

/// the dataset table whose name follows `name` most closely; none if last or inline.
fn successor(datasets: &Table, name: &str) -> Option<String> {
    datasets
        .iter()
        .filter(|(other, item)| {
            *other > name
                && item
                    .as_table()
                    .is_some_and(|table| !table.is_dotted() && table.position().is_some())
        })
        .map(|(other, _)| other)
        .min()
        .map(str::to_owned)
}

/// moves the dataset `name`, which was just put last, before `next`, together with `touching`,
/// its own comments above its header. a note standing apart above `next`, as at the file's top,
/// stays above both.
fn insert_before(document: &mut DocumentMut, name: &str, next: &str, touching: &str) {
    let Some(following) = document
        .get("datasets")
        .and_then(|datasets| datasets.get(next))
        .and_then(Item::as_table)
    else {
        return;
    };
    let Some(position) = following.position() else {
        return;
    };
    let (note, theirs) = split_note(prefix(following));
    let first = document.iter().all(|(_, item)| !item.is_value())
        && first_position(document.as_table()).is_none_or(|first| first >= position);
    let above = if note.is_empty() && !first {
        "\n"
    } else {
        note
    };
    let added = format!("{above}{touching}");
    let kept = format!("\n{theirs}");
    shift_positions(document.as_table_mut(), position);
    let Some(datasets) = document.get_mut("datasets").and_then(Item::as_table_mut) else {
        return;
    };
    if let Some(following) = datasets.get_mut(next).and_then(Item::as_table_mut) {
        following.decor_mut().set_prefix(kept);
    }
    if let Some(table) = datasets.get_mut(name).and_then(Item::as_table_mut) {
        table.set_position(Some(position));
        table.decor_mut().set_prefix(added);
    }
}

/// the comments and blank lines above a table's header.
fn prefix(table: &Table) -> &str {
    table
        .decor()
        .prefix()
        .and_then(|prefix| prefix.as_str())
        .unwrap_or_default()
}

/// `prefix` split after its last blank line: a note that stands apart, such as one at the top of
/// the file, and the comments touching the header below it.
fn split_note(prefix: &str) -> (&str, &str) {
    let mut end = 0;
    let mut at = 0;
    for line in prefix.split_inclusive('\n') {
        at += line.len();
        if line.trim().is_empty() {
            end = at;
        }
    }
    prefix.split_at(end)
}

/// the earliest place of any table written with a header below `table`.
fn first_position(table: &Table) -> Option<isize> {
    let mut first: Option<isize> = None;
    for (_, item) in table {
        let tables: Vec<&Table> = match item {
            Item::Table(table) => vec![table],
            Item::ArrayOfTables(array) => array.iter().collect(),
            _ => Vec::new(),
        };
        for table in tables {
            let own = table
                .position()
                .filter(|_| !table.is_implicit() && !table.is_dotted());
            for position in own.into_iter().chain(first_position(table)) {
                first = Some(first.map_or(position, |first| first.min(position)));
            }
        }
    }
    first
}

/// moves every table at `from` or after it one place later, making room for one more there.
fn shift_positions(table: &mut Table, from: isize) {
    let mut shift = |table: &mut Table| {
        if let Some(position) = table.position().filter(|position| *position >= from) {
            table.set_position(Some(position + 1));
        }
        shift_positions(table, from);
    };
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(table) => shift(table),
            Item::ArrayOfTables(array) => array.iter_mut().for_each(&mut shift),
            _ => {}
        }
    }
}

/// data.toml's text without one dataset. comments touching its header go with it, and comments
/// a blank line above stay, such as a note at the top of the file.
pub(super) fn without_dataset(text: &str, name: &str) -> Result<String, Error> {
    let mut document = editable(text)?;
    remove(&mut document, name);
    Ok(document.to_string().trim_start_matches('\n').to_owned())
}

/// data.toml's text with `patterns` in the `exclude` of the dataset `name`, or of its members
/// table for `archive`, under a header of its own as `[datasets.pets.members."pets.zip"]`, each
/// once. `project.invalid` for a dataset or members table written inline, as `add` refuses.
pub(crate) fn with_exclusions(
    text: &str,
    name: &str,
    archive: Option<&str>,
    patterns: &[String],
) -> Result<String, Error> {
    let mut document = editable(text)?;
    exclusions(&mut document, name, archive, patterns)?;
    Ok(document.to_string())
}

/// the edit [`with_exclusions`] makes, on `document`.
fn exclusions(
    document: &mut DocumentMut,
    name: &str,
    archive: Option<&str>,
    patterns: &[String],
) -> Result<(), Error> {
    let dataset = document
        .get_mut("datasets")
        .and_then(Item::as_table_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
        .ok_or_else(|| inline(&format!("datasets.{name}")))?;
    let table = match archive {
        None => dataset,
        Some(archive) => {
            let dotted = dataset.is_dotted();
            let members = dataset
                .entry("members")
                .or_insert_with(|| {
                    let mut members = Table::new();
                    members.set_implicit(true);
                    members.set_dotted(dotted);
                    Item::Table(members)
                })
                .as_table_mut()
                .ok_or_else(|| inline(&format!("datasets.{name}.members")))?;
            let dotted = members.is_dotted();
            members
                .entry(archive)
                .or_insert_with(|| {
                    let mut table = Table::new();
                    table.set_dotted(dotted);
                    Item::Table(table)
                })
                .as_table_mut()
                .ok_or_else(|| inline(&format!("datasets.{name}.members.\"{archive}\"")))?
        }
    };
    exclude_once(table, patterns);
    Ok(())
}

/// the refusal to add keys to `what`, a part of data.toml written inline.
fn inline(what: &str) -> Error {
    Error::new(
        Kind::ProjectInvalid,
        format!("data.toml writes {what} inline, so fetchloom cannot add to it"),
    )
    .help(format!(
        "write it as a [{what}] table, then run the same command again"
    ))
}

/// data.toml's text with `name`'s members table under the glob key `from` copied under `archive`
/// without its comments: an archive's own table wins over a glob, so the archive keeps what the
/// glob chose. select patterns in `unmatched` match nothing there, which an own table refuses, so
/// they are left out. fails as [`with_exclusions`] does on a part written inline.
fn with_members_copied(
    text: &str,
    name: &str,
    from: &str,
    archive: &str,
    unmatched: &[String],
) -> Result<String, Error> {
    let mut document = editable(text)?;
    members_copied(&mut document, name, from, archive, unmatched)?;
    Ok(document.to_string())
}

/// the edit [`with_members_copied`] makes, on `document`.
fn members_copied(
    document: &mut DocumentMut,
    name: &str,
    from: &str,
    archive: &str,
    unmatched: &[String],
) -> Result<(), Error> {
    let members = document
        .get_mut("datasets")
        .and_then(Item::as_table_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
        .ok_or_else(|| inline(&format!("datasets.{name}")))?
        .get_mut("members")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| inline(&format!("datasets.{name}.members")))?;
    let source = members
        .get(from)
        .and_then(Item::as_table)
        .ok_or_else(|| inline(&format!("datasets.{name}.members.\"{from}\"")))?;
    let mut table = Table::new();
    table.set_dotted(members.is_dotted());
    for key in MEMBER_KEYS {
        if let Some(value) = source.get(key).and_then(Item::as_value) {
            let mut value = value.clone();
            value.decor_mut().clear();
            if key == "select" && !unmatched.is_empty() {
                let patterns: Vec<&str> = match &value {
                    Value::String(one) => vec![one.value().as_str()],
                    Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
                    _ => Vec::new(),
                };
                let kept: Array = patterns
                    .into_iter()
                    .filter(|pattern| !unmatched.iter().any(|left| left == pattern))
                    .collect();
                // a select left empty would keep every file, so the copy keeps it whole
                if !kept.is_empty() {
                    value = Value::Array(kept);
                }
            }
            table.insert(key, Item::Value(value));
        }
    }
    members.insert(archive, Item::Table(table));
    Ok(())
}

/// adds the `patterns` the exclude in `table` lacks, writing more than one a pattern per line.
fn exclude_once(table: &mut Table, patterns: &[String]) {
    let mut list = match table.get("exclude").and_then(Item::as_value) {
        Some(Value::Array(list)) => list.clone(),
        Some(Value::String(one)) => {
            let mut list: Array = std::iter::once(one.value().clone()).collect();
            *list.decor_mut() = one.decor().clone();
            list
        }
        _ => Array::new(),
    };
    let mut seen: std::collections::HashSet<String> = list
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    for pattern in patterns {
        if seen.insert(pattern.clone()) {
            list.push(pattern.as_str());
        }
    }
    if list.len() > 1 {
        one_per_line(&mut list);
    }
    match table.get_mut("exclude") {
        Some(item) => *item = toml_edit::value(list),
        None => {
            table.insert("exclude", toml_edit::value(list));
        }
    }
}

/// writes each value of `list` on a line of its own, keeping the lines and comments of one
/// written that way already and indenting new values as its last.
fn one_per_line(list: &mut Array) {
    let raw = |value: &Value| {
        value
            .decor()
            .prefix()
            .and_then(|prefix| prefix.as_str())
            .map(str::to_owned)
    };
    let last_line = list
        .iter()
        .filter_map(raw)
        .filter_map(|prefix| prefix.rfind('\n').map(|at| prefix[at..].to_owned()))
        .last();
    let open = last_line.is_some();
    let indent = last_line.unwrap_or_else(|| "\n  ".to_owned());
    for value in list.iter_mut() {
        if !open || value.decor().prefix().is_none() {
            value.decor_mut().set_prefix(indent.clone());
            value.decor_mut().set_suffix("");
        }
    }
    list.set_trailing_comma(true);
    if !list
        .trailing()
        .as_str()
        .is_some_and(|trailing| trailing.contains('\n'))
    {
        list.set_trailing("\n");
    }
}

/// data.toml's text without the members table of the dataset `name` for `archive`, as when the
/// whole archive is left out, and without `members` once it is empty.
pub(super) fn without_members(text: &str, name: &str, archive: &str) -> Result<String, Error> {
    let mut document = editable(text)?;
    members_out(&mut document, name, archive);
    Ok(document.to_string())
}

/// the edit [`without_members`] makes, on `document`.
fn members_out(document: &mut DocumentMut, name: &str, archive: &str) {
    if let Some(dataset) = document
        .get_mut("datasets")
        .and_then(Item::as_table_like_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_like_mut)
    {
        let emptied = dataset
            .get_mut("members")
            .and_then(Item::as_table_like_mut)
            .is_some_and(|members| {
                members.remove(archive);
                members.is_empty()
            });
        if emptied {
            dataset.remove("members");
        }
    }
}

/// one change exclude makes to data.toml, as the function it names makes it.
#[derive(Debug)]
pub(crate) enum Narrowing<'a> {
    /// [`with_members_copied`].
    MembersCopied {
        name: &'a str,
        from: &'a str,
        archive: &'a str,
        unmatched: &'a [String],
    },
    /// [`with_exclusions`].
    Exclusions {
        name: &'a str,
        archive: Option<&'a str>,
        patterns: Vec<String>,
    },
    /// [`without_members`].
    WithoutMembers { name: &'a str, archive: String },
    /// [`with_unselected`].
    Unselected {
        name: &'a str,
        patterns: &'a [String],
    },
}

/// data.toml's text with each change made in turn, read and written once however many there
/// are. it fails as the first change meeting a part written inline does, making none after it.
pub(crate) fn narrowed(text: &str, changes: &[Narrowing<'_>]) -> Result<String, Error> {
    if changes.is_empty() {
        return Ok(text.to_owned());
    }
    let mut document = editable(text)?;
    if !plain(&document) {
        return narrowed_one_at_a_time(text, changes);
    }
    for change in changes {
        match change {
            Narrowing::MembersCopied {
                name,
                from,
                archive,
                unmatched,
            } => members_copied(&mut document, name, from, archive, unmatched)?,
            Narrowing::Exclusions {
                name,
                archive,
                patterns,
            } => exclusions(&mut document, name, *archive, patterns)?,
            Narrowing::WithoutMembers { name, archive } => {
                members_out(&mut document, name, archive);
            }
            Narrowing::Unselected { name, patterns } => unselect(&mut document, name, patterns),
        }
    }
    Ok(document.to_string())
}

/// [`narrowed`]'s text, reading and writing data.toml again for each change.
pub(super) fn narrowed_one_at_a_time(
    text: &str,
    changes: &[Narrowing<'_>],
) -> Result<String, Error> {
    let mut text = text.to_owned();
    for change in changes {
        text = match change {
            Narrowing::MembersCopied {
                name,
                from,
                archive,
                unmatched,
            } => with_members_copied(&text, name, from, archive, unmatched)?,
            Narrowing::Exclusions {
                name,
                archive,
                patterns,
            } => with_exclusions(&text, name, *archive, patterns)?,
            Narrowing::WithoutMembers { name, archive } => without_members(&text, name, archive)?,
            Narrowing::Unselected { name, patterns } => with_unselected(&text, name, patterns)?,
        };
    }
    Ok(text)
}

/// data.toml's text with `patterns` taken out of the select of `name`, keeping the rest of the
/// list as written.
fn with_unselected(text: &str, name: &str, patterns: &[String]) -> Result<String, Error> {
    let mut document = editable(text)?;
    unselect(&mut document, name, patterns);
    Ok(document.to_string())
}

/// the edit [`with_unselected`] makes, on `document`: a select written as one string, or a
/// dataset written inline, stays as it is.
fn unselect(document: &mut DocumentMut, name: &str, patterns: &[String]) {
    let Some(Value::Array(select)) = document
        .get_mut("datasets")
        .and_then(Item::as_table_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
        .and_then(|dataset| dataset.get_mut("select"))
        .and_then(Item::as_value_mut)
    else {
        return;
    };
    select.retain(|value| {
        value
            .as_str()
            .is_none_or(|pattern| !patterns.iter().any(|gone| gone == pattern))
    });
}

/// data.toml's text without the datasets `names`, read and written once however many there are,
/// each name's table blanked where it stands, so no later dataset shifts once per name. `between`
/// runs before each name with its index, and an error from it ends the edit, so a stop it reports
/// leaves nothing half written.
pub(crate) fn without_datasets(
    text: &str,
    names: &[String],
    mut between: impl FnMut(usize) -> Result<(), Error>,
) -> Result<String, Error> {
    let mut document = editable(text)?;
    let mut left = document
        .get("datasets")
        .and_then(Item::as_table_like)
        .map_or(0, TableLike::len);
    for (at, name) in names.iter().enumerate() {
        between(at)?;
        blank(&mut document, name, &mut left);
    }
    Ok(document.to_string().trim_start_matches('\n').to_owned())
}

/// the edit [`without_dataset`] makes, on `document`.
pub(super) fn remove(document: &mut DocumentMut, name: &str) {
    let Some(datasets) = document
        .get_mut("datasets")
        .and_then(Item::as_table_like_mut)
    else {
        return;
    };
    let removed = note(datasets, name);
    datasets.remove(name);
    if datasets.is_empty() {
        document.remove("datasets");
    }
    carry(document, removed);
}

/// [`remove`], but it leaves `Item::None` where the table was, which TOML text and every lookup
/// skip. `left` counts the datasets not yet blanked, so the table's length need not be asked for.
fn blank(document: &mut DocumentMut, name: &str, left: &mut usize) {
    let Some(datasets) = document
        .get_mut("datasets")
        .and_then(Item::as_table_like_mut)
    else {
        return;
    };
    let removed = note(datasets, name);
    if let Some(item) = datasets.get_mut(name)
        && !item.is_none()
    {
        *item = Item::None;
        *left -= 1;
    }
    if *left == 0 {
        document.remove("datasets");
    }
    carry(document, removed);
}

/// the position of the table of dataset `name`, and the note above it that stays when the table
/// goes. the note is the comments with a blank line between them and the header.
fn note(datasets: &dyn TableLike, name: &str) -> Option<(Option<isize>, String)> {
    datasets.get(name).and_then(Item::as_table).map(|table| {
        let prefix = table
            .decor()
            .prefix()
            .and_then(|prefix| prefix.as_str())
            .unwrap_or_default();
        let kept = prefix
            .rfind("\n\n")
            .map_or("", |at| &prefix[..at + 2])
            .to_owned();
        (table.position(), kept)
    })
}

/// puts the note [`note`] found for a removed table above the next table, or at the end.
fn carry(document: &mut DocumentMut, removed: Option<(Option<isize>, String)>) {
    if let Some((Some(position), kept)) = removed
        && !kept.trim().is_empty()
    {
        if let Some(table) = next_table(document, position) {
            let prefix = table
                .decor()
                .prefix()
                .and_then(|prefix| prefix.as_str())
                .unwrap_or_default();
            let joined = format!("{kept}{}", prefix.trim_start_matches('\n'));
            table.decor_mut().set_prefix(joined);
        } else {
            let trailing = document.trailing().as_str().unwrap_or_default().to_owned();
            document.set_trailing(format!("{}\n{trailing}", kept.trim_end()));
        }
    }
}

/// data.toml's text with the dataset `name` as the data.toml `other` writes it, with the comments
/// touching its header: in place of `text`'s, under any note above it, or before its successor.
pub(super) fn with_dataset_from(text: &str, other: &str, name: &str) -> Result<String, Error> {
    let mut document = editable(text)?;
    let table = copied(&editable(other)?, name)?;
    if !copy_in(&mut document, name, table) {
        return Err(Error::new(
            Kind::ProjectInvalid,
            "data.toml writes its datasets inline, so fetchloom cannot merge them",
        )
        .help(format!(
            "merge data.toml by hand, then run `{}`",
            crate::suggested::command("lock")
        )));
    }
    Ok(document.to_string())
}

/// the table of the dataset `name` in `other`, to copy into another data.toml.
fn copied(other: &DocumentMut, name: &str) -> Result<Table, Error> {
    let copied = other
        .get("datasets")
        .and_then(Item::as_table_like)
        .and_then(|datasets| datasets.get(name))
        .cloned();
    let mut table = match copied {
        Some(Item::Table(table)) => table,
        Some(Item::Value(Value::InlineTable(inline))) => inline.into_table(),
        _ => {
            return Err(Error::new(
                Kind::ProjectInvalid,
                format!("the other data.toml has no table for datasets.{name}"),
            ));
        }
    };
    table.set_dotted(false);
    table.set_implicit(false);
    Ok(table)
}

/// puts `table` in `document` as the dataset `name`, as [`with_dataset_from`] says. false when
/// `document` writes its datasets inline.
fn copy_in(document: &mut DocumentMut, name: &str, mut table: Table) -> bool {
    let touching = split_note(prefix(&table)).1.to_owned();
    let place = document
        .get_mut("datasets")
        .and_then(Item::as_table_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
        .filter(|table| !table.is_dotted());
    if let Some(found) = place
        && let Some(position) = found.position()
    {
        let above = split_note(prefix(found)).0;
        table.decor_mut().set_prefix(format!("{above}{touching}"));
        table.set_position(Some(position));
        *found = table;
        return true;
    }
    remove(document, name);
    put(document, name, table)
}

/// one dataset's edit for [`with_datasets_from`]: its table as the source at this index writes
/// it, or its removal.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    From(usize),
    Out,
}

/// data.toml's text with each edit made in turn, as [`with_dataset_from`] copies a dataset from
/// one of `sources` and [`without_dataset`] takes one out.
pub(crate) fn with_datasets_from(
    text: &str,
    sources: &[&str],
    edits: &[(&str, Edit)],
) -> Result<String, Error> {
    if let Some(edited) = edited_at_once(text, sources, edits) {
        return Ok(edited);
    }
    one_at_a_time(text, sources, edits)
}

/// [`with_datasets_from`]'s text, reading and writing data.toml again for each edit.
pub(super) fn one_at_a_time(
    text: &str,
    sources: &[&str],
    edits: &[(&str, Edit)],
) -> Result<String, Error> {
    let mut text = text.to_owned();
    for (name, edit) in edits {
        text = match edit {
            Edit::From(source) => with_dataset_from(&text, sources[*source], name)?,
            Edit::Out => without_dataset(&text, name)?,
        };
    }
    Ok(text)
}

/// [`with_datasets_from`]'s text from one reading of `text` and each source used; none for an
/// unusual layout or a copy that is not a plain table, left to [`one_at_a_time`], errors and all.
pub(super) fn edited_at_once(
    text: &str,
    sources: &[&str],
    edits: &[(&str, Edit)],
) -> Option<String> {
    if edits.is_empty() {
        return None;
    }
    let mut document = editable(text).ok()?;
    if !plain(&document) {
        return None;
    }
    let mut read: Vec<Option<DocumentMut>> = sources.iter().map(|_| None).collect();
    for (name, edit) in edits {
        match *edit {
            Edit::From(source) => {
                if read[source].is_none() {
                    read[source] = Some(editable(sources[source]).ok()?);
                }
                let table = copied(read[source].as_ref()?, name).ok()?;
                if !table.iter().all(|(_, item)| item.is_value())
                    || !copy_in(&mut document, name, table)
                {
                    return None;
                }
                place_last(&mut document, name);
            }
            Edit::Out => {
                remove(&mut document, name);
                trim_top(&mut document);
            }
        }
    }
    Some(document.to_string())
}

/// whether edits made to `document` at once write what they would with data.toml read again
/// after each: only tables, none dotted or in an array, datasets headed, all in key order.
pub(super) fn plain(document: &DocumentMut) -> bool {
    if !document.iter().all(|(_, item)| item.is_table()) {
        return false;
    }
    if let Some(datasets) = document.get("datasets") {
        let Some(datasets) = datasets.as_table() else {
            return false;
        };
        let headed = |item: &Item| {
            item.as_table()
                .is_some_and(|table| !table.is_implicit() && table.position().is_some())
        };
        if !datasets.is_implicit() || !datasets.iter().all(|(_, item)| headed(item)) {
            return false;
        }
    }
    in_order(document.as_table(), &mut None)
}

/// whether every table below `table`, visited as they are held, comes after `last` and the one
/// before it, as reading data.toml leaves them.
fn in_order(table: &Table, last: &mut Option<isize>) -> bool {
    table.iter().all(|(_, item)| match item {
        Item::Table(table) => {
            if table.is_dotted() {
                return false;
            }
            if let Some(position) = table.position() {
                if last.is_some_and(|last| last >= position) {
                    return false;
                }
                *last = Some(position);
            }
            in_order(table, last)
        }
        Item::ArrayOfTables(_) => false,
        Item::None | Item::Value(_) => true,
    })
}

/// sets the place of the dataset `name`, which was put after the other datasets, to the place
/// reading data.toml again would give it: just after the last table under the datasets, or after
/// every table when it is the only one.
fn place_last(document: &mut DocumentMut, name: &str) {
    let Some(datasets) = document.get("datasets").and_then(Item::as_table) else {
        return;
    };
    if datasets
        .get(name)
        .and_then(Item::as_table)
        .is_none_or(|table| table.position().is_some())
    {
        return;
    }
    let after = last_position(datasets)
        .or_else(|| last_position(document.as_table()))
        .unwrap_or_default()
        + 1;
    shift_positions(document.as_table_mut(), after);
    if let Some(table) = document
        .get_mut("datasets")
        .and_then(Item::as_table_mut)
        .and_then(|datasets| datasets.get_mut(name))
        .and_then(Item::as_table_mut)
    {
        table.set_position(Some(after));
    }
}

/// the latest place of any table below `table`.
fn last_position(table: &Table) -> Option<isize> {
    let mut last: Option<isize> = None;
    for (_, item) in table {
        if let Item::Table(table) = item {
            for position in table.position().into_iter().chain(last_position(table)) {
                last = Some(last.map_or(position, |last| last.max(position)));
            }
        }
    }
    last
}

/// takes the blank lines off the top of data.toml, as [`without_dataset`] does.
fn trim_top(document: &mut DocumentMut) {
    let Some(first) = first_position(document.as_table()) else {
        let trailing = document.trailing().as_str().unwrap_or_default();
        let trimmed = trailing.trim_start_matches('\n').to_owned();
        document.set_trailing(trimmed);
        return;
    };
    if let Some(table) = table_at(document.as_table_mut(), first) {
        let trimmed = prefix(table).trim_start_matches('\n').to_owned();
        table.decor_mut().set_prefix(trimmed);
    }
}

/// the table below `table` at `position`.
fn table_at(table: &mut Table, position: isize) -> Option<&mut Table> {
    table.iter_mut().find_map(|(_, item)| {
        let table = item.as_table_mut()?;
        if table.position() == Some(position) {
            Some(table)
        } else {
            table_at(table, position)
        }
    })
}

/// each dataset's own text: its table as it would read alone in a data.toml, with the comments
/// touching its header, so two files can be compared a dataset at a time.
pub(crate) fn tables(text: &str) -> Result<BTreeMap<String, String>, Error> {
    let document = editable(text)?;
    let Some(datasets) = document.get("datasets").and_then(Item::as_table_like) else {
        return Ok(BTreeMap::new());
    };
    Ok(datasets
        .iter()
        .map(|(name, item)| {
            let mut item = item.clone();
            if let Item::Table(table) = &mut item {
                let touching = split_note(prefix(table)).1.to_owned();
                table.decor_mut().set_prefix(touching);
                table.set_position(None);
            }
            let mut alone = Table::new();
            alone.set_implicit(true);
            alone.insert(name, item);
            let mut document = DocumentMut::new();
            document.insert("datasets", Item::Table(alone));
            (name.to_owned(), document.to_string())
        })
        .collect())
}

/// what data.toml holds outside its datasets, such as `[project]`, notes and comments, without
/// blank lines.
pub(crate) fn outside(text: &str) -> Result<String, Error> {
    let mut document = editable(text)?;
    let names: Vec<String> = document
        .get("datasets")
        .and_then(Item::as_table_like)
        .map(|datasets| datasets.iter().map(|(name, _)| name.to_owned()).collect())
        .unwrap_or_default();
    for name in &names {
        remove(&mut document, name);
    }
    Ok(document
        .to_string()
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// the first table written after `position`.
fn next_table(document: &mut DocumentMut, position: isize) -> Option<&mut Table> {
    let mut tables: Vec<&mut Table> = Vec::new();
    for (_, item) in document.iter_mut() {
        if let Some(table) = item.as_table_mut() {
            if table.is_implicit() {
                tables.extend(table.iter_mut().filter_map(|(_, item)| item.as_table_mut()));
            } else {
                tables.push(table);
            }
        }
    }
    tables
        .into_iter()
        .filter(|table| table.position().is_some_and(|at| at > position))
        .min_by_key(|table| table.position())
}

pub(super) fn editable(text: &str) -> Result<DocumentMut, Error> {
    #[cfg(test)]
    super::tests::reading();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.parse::<DocumentMut>()
        .map_err(|err| not_toml(text, &err))
}

/// data.toml that is not TOML at all, pointing at the line where reading it stopped.
pub(super) fn not_toml(text: &str, err: &TomlError) -> Error {
    let message = err.message().lines().next().unwrap_or_default().trim();
    Reader {
        text,
        starts: std::cell::OnceCell::new(),
        private: None,
    }
    .error(
        err.span(),
        format!("data.toml is not valid TOML: {message}"),
    )
    .help("fix that line, then run the command again")
}
