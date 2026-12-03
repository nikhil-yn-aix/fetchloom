//! glob patterns for `select` and `exclude`, matching a whole path inside a dataset: `*` and `?`
//! stay in one folder, `**` spans any number of folders, and `[...]` matches one of a set.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::suggested::shell_word_for;

/// a checked pattern, split into its folder parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Glob {
    text: String,
    parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// `**`: any number of folders, none included.
    Any,
    Name(Vec<Token>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Char(char),
    /// `?`
    One,
    /// `*`
    Many,
    Set {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl Glob {
    pub(crate) fn new(text: &str) -> Result<Glob, String> {
        if text.is_empty() {
            return Err("a pattern cannot be empty".to_owned());
        }
        if text.contains('\\') {
            return Err(format!(
                "\"{text}\" has a \\. patterns use / between folders"
            ));
        }
        if let Some(c) = text.chars().find(|c| c.is_control()) {
            return Err(format!("\"{text}\" holds the control character {c:?}"));
        }
        let trimmed = text.trim_start_matches('/');
        if trimmed.split('/').any(str::is_empty) {
            return Err(format!(
                "\"{text}\" has an empty folder name. for everything in a folder, write folder/**"
            ));
        }
        let parts = trimmed
            .split('/')
            .map(|part| {
                if part == "**" {
                    Ok(Part::Any)
                } else {
                    tokens(part).map(Part::Name)
                }
            })
            .collect::<Result<_, _>>()
            .map_err(|reason| format!("\"{text}\" {reason}"))?;
        Ok(Glob {
            text: text.to_owned(),
            parts,
        })
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    /// whether the pattern matches the whole of `path`, a `/`-separated path inside a dataset.
    pub(crate) fn matches(&self, path: &str) -> bool {
        let names: Vec<&str> = path.split('/').collect();
        // reachable[j]: the parts matched so far can end immediately before name j
        let mut reachable = vec![false; names.len() + 1];
        reachable[0] = true;
        for part in &self.parts {
            let mut next = vec![false; names.len() + 1];
            match part {
                Part::Any => {
                    let mut open = false;
                    for (j, slot) in next.iter_mut().enumerate() {
                        open |= reachable[j];
                        *slot = open;
                    }
                }
                Part::Name(tokens) => {
                    for (j, name) in names.iter().enumerate() {
                        if reachable[j] && matches_name(tokens, name) {
                            next[j + 1] = true;
                        }
                    }
                }
            }
            reachable = next;
        }
        reachable[names.len()]
    }

    /// whether the pattern has no folder in it, so it matches only files at a dataset's top.
    pub(crate) fn is_top_level_only(&self) -> bool {
        self.parts.len() == 1 && matches!(self.parts[0], Part::Name(_))
    }

    /// the folder every match lies in, written out, as `data/train` for `data/train/*.csv`; none
    /// when a match may lie anywhere, as for `*.csv` or `**/x.csv`.
    pub(crate) fn folder(&self) -> Option<String> {
        let mut names = Vec::new();
        // the last part names the files, so only the parts before it can name a folder
        for part in &self.parts[..self.parts.len().saturating_sub(1)] {
            let Part::Name(tokens) = part else {
                break;
            };
            let Some(name) = literal(tokens) else {
                break;
            };
            names.push(name);
        }
        (!names.is_empty()).then(|| names.join("/"))
    }

    /// the one path the pattern matches, when it has no wildcard: a plain path, or one
    /// [`escape`] wrote.
    pub(crate) fn literal(&self) -> Option<String> {
        let names: Option<Vec<String>> = self
            .parts
            .iter()
            .map(|part| match part {
                Part::Name(tokens) => literal(tokens),
                Part::Any => None,
            })
            .collect();
        names.map(|names| names.join("/"))
    }

    /// whether a path below `folder`, inside a dataset or empty for its top, may match: false only
    /// when nothing below it can, so a listing may skip the folder.
    pub(crate) fn may_reach(&self, folder: &str) -> bool {
        let (names, deep) = self.scoped();
        let folders: Vec<&str> = folder.split('/').filter(|name| !name.is_empty()).collect();
        (folders.len() <= names.len() || deep) && Glob::lead(&names, &folders)
    }

    /// whether the pattern matches every path below `folder`, inside a dataset, at any depth, so
    /// excluding it leaves nothing there to list: `access/**` covers `access` and each folder in
    /// it, `**/tmp/**` every `tmp`, and `**` every folder; `access/*` covers none, as it leaves a
    /// folder's folders in.
    pub(crate) fn covers(&self, folder: &str) -> bool {
        // where the parts may stand after the folder's names: the next part to match
        let mut at = self.past_any(&[0]);
        for name in folder.split('/').filter(|name| !name.is_empty()) {
            let next: Vec<usize> = at
                .iter()
                .filter_map(|&part| match self.parts.get(part)? {
                    Part::Any => Some(part),
                    Part::Name(tokens) => matches_name(tokens, name).then_some(part + 1),
                })
                .collect();
            at = self.past_any(&next);
        }
        at.iter().any(|&part| {
            let rest = &self.parts[part..];
            let names = rest
                .iter()
                .filter(|part| matches!(part, Part::Name(_)))
                .count();
            rest.iter().any(|part| matches!(part, Part::Any))
                && names <= 1
                && rest.iter().all(|part| match part {
                    Part::Any => true,
                    Part::Name(tokens) => tokens.iter().all(|token| *token == Token::Many),
                })
        })
    }

    /// `at`, and where the parts may stand once each `**` there matches no folder.
    fn past_any(&self, at: &[usize]) -> Vec<usize> {
        let mut reached = Vec::new();
        for &start in at {
            let mut part = start;
            reached.push(part);
            while matches!(self.parts.get(part), Some(Part::Any)) {
                part += 1;
                reached.push(part);
            }
        }
        reached.sort_unstable();
        reached.dedup();
        reached
    }

    /// whether the file at `path` lies in the folders [`Glob::scope`] names: directly in one,
    /// or at any depth below one when the pattern has a `**`.
    pub(crate) fn scope_holds(&self, path: &str) -> bool {
        let (names, deep) = self.scoped();
        let mut folders: Vec<&str> = path.split('/').collect();
        folders.pop();
        (folders.len() == names.len() || (deep && folders.len() > names.len()))
            && Glob::lead(&names, &folders)
    }

    /// the folders every match lies in: the names before the file's up to the first `**`, each
    /// unescaped where it has no wildcard, as `sub-*/anat` for `sub-*/anat/*.nii.gz`. empty for
    /// a pattern of top files only; none when a match may lie anywhere, as for `**/x.csv`.
    pub(crate) fn scope(&self) -> Option<String> {
        let (names, deep) = self.scoped();
        if names.is_empty() && deep {
            return None;
        }
        let written = self.text.trim_start_matches('/').split('/');
        let names: Vec<String> = names
            .iter()
            .zip(written)
            .map(|(tokens, written)| literal(tokens).unwrap_or_else(|| written.to_owned()))
            .collect();
        Some(names.join("/"))
    }

    /// the folder names before the file's, up to the first `**`, and whether a `**` follows
    /// them, which lets a match lie at any depth below them.
    fn scoped(&self) -> (Vec<&[Token]>, bool) {
        let any = self.parts.iter().position(|part| matches!(part, Part::Any));
        let end = any.unwrap_or(self.parts.len() - 1);
        let names = self.parts[..end]
            .iter()
            .filter_map(|part| match part {
                Part::Name(tokens) => Some(tokens.as_slice()),
                Part::Any => None,
            })
            .collect();
        (names, any.is_some())
    }

    /// whether each of `folders` matches the name the pattern gives it, as far as both go.
    fn lead(names: &[&[Token]], folders: &[&str]) -> bool {
        names
            .iter()
            .zip(folders)
            .all(|(tokens, folder)| matches_name(tokens, folder))
    }
}

/// patterns that match a path when any one does. a pattern without wildcards, as `exclude` writes
/// one per file, is looked up by path, so ten thousand cost one lookup per path.
#[derive(Clone, Debug, Default)]
pub(crate) struct Set {
    /// every pattern, as written.
    globs: Vec<Glob>,
    /// the path each pattern without wildcards matches, with the place of the first such pattern.
    literal: HashMap<String, usize>,
    /// the places of the patterns with wildcards, in order.
    wild: Vec<usize>,
}

impl Set {
    pub(crate) fn new(globs: Vec<Glob>) -> Set {
        let mut literal = HashMap::new();
        let mut wild = Vec::new();
        for (at, glob) in globs.iter().enumerate() {
            match glob.literal() {
                Some(path) => {
                    literal.entry(path).or_insert(at);
                }
                None => wild.push(at),
            }
        }
        Set {
            globs,
            literal,
            wild,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.globs.is_empty()
    }

    pub(crate) fn globs(&self) -> &[Glob] {
        &self.globs
    }

    /// the first pattern, as written, that matches `path`.
    pub(crate) fn matching(&self, path: &str) -> Option<&Glob> {
        let found = self.literal.get(path).copied();
        let tried = self
            .wild
            .iter()
            .copied()
            .take_while(|at| found.is_none_or(|found| *at < found))
            .find(|at| self.globs[*at].matches(path));
        tried.or(found).map(|at| &self.globs[at])
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        self.literal.contains_key(path) || self.wild.iter().any(|at| self.globs[*at].matches(path))
    }
}

/// the most folders listed one by one; past it one listing of everything costs fewer requests.
const MOST_FOLDERS: usize = 8;

/// the folders, none nested, holding every path `patterns` can match, so a source can list those
/// alone. none without patterns, when one matches outside any folder, or past [`MOST_FOLDERS`].
pub(crate) fn folders(patterns: &[Glob]) -> Option<Vec<String>> {
    if patterns.is_empty() {
        return None;
    }
    let mut folders: Vec<String> = patterns.iter().map(Glob::folder).collect::<Option<_>>()?;
    folders.sort();
    folders.dedup();
    let mut kept: Vec<String> = Vec::new();
    for folder in folders {
        // sorted, a folder comes after any folder holding it
        if !kept.iter().any(|outer| {
            folder
                .strip_prefix(outer.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        }) {
            kept.push(folder);
        }
    }
    (kept.len() <= MOST_FOLDERS).then_some(kept)
}

/// the patterns `texts` hold, none when one is not a valid pattern, so the error is told where
/// patterns are checked and the listing is not narrowed meanwhile.
pub(crate) fn patterns_of(texts: &[String]) -> Vec<Glob> {
    texts
        .iter()
        .map(|text| Glob::new(text))
        .collect::<Result<_, _>>()
        .unwrap_or_default()
}

/// the texts of `globs`, as data.toml writes them: what [`patterns_of`] reads.
pub(crate) fn texts_of(globs: &[Glob]) -> Vec<String> {
    globs.iter().map(|glob| glob.as_str().to_owned()).collect()
}

/// the one name `tokens` match, when they match only one: plain characters, and sets of one
/// character such as `[*]`, as [`escape`] writes them.
fn literal(tokens: &[Token]) -> Option<String> {
    tokens
        .iter()
        .map(|token| match token {
            Token::Char(c) => Some(*c),
            Token::Set {
                negated: false,
                ranges,
            } if ranges.len() == 1 && ranges[0].0 == ranges[0].1 => Some(ranges[0].0),
            _ => None,
        })
        .collect()
}

/// `--exclude` with the pattern that leaves out exactly `path`, quoted for this system's shell.
pub(crate) fn exclusion_flag(path: &str) -> String {
    exclusion_flag_for(path, cfg!(windows))
}

/// [`exclusion_flag`] for powershell when `windows`, else for a unix shell, quoted as
/// [`shell_word_for`] quotes a word, and in double quotes where it needs none, as data.toml
/// shows a pattern.
fn exclusion_flag_for(path: &str, windows: bool) -> String {
    quoted_exclusion(&escape(path), windows)
}

/// [`exclusion_flag`] for `path`, with each of its characters beyond ascii written as `?` where
/// that pattern leaves out none of `others`. a name in two unicode spellings, or with a code
/// point that prints as nothing, then gets a flag that shows what it matches and that a terminal
/// copies as it is.
pub(crate) fn exclusion_flag_among(path: &str, others: &[&str]) -> String {
    let pattern: String = escape(path)
        .chars()
        .map(|c| if c.is_ascii() { c } else { '?' })
        .collect();
    let alone = Glob::new(&pattern)
        .is_ok_and(|glob| glob.matches(path) && !others.iter().any(|other| glob.matches(other)));
    if pattern != escape(path) && alone {
        quoted_exclusion(&pattern, cfg!(windows))
    } else {
        exclusion_flag(path)
    }
}

/// `--exclude` with `pattern`, quoted as [`exclusion_flag_for`] quotes it.
fn quoted_exclusion(pattern: &str, windows: bool) -> String {
    let quoted = match shell_word_for(pattern, windows) {
        Cow::Borrowed(plain) => format!("\"{plain}\""),
        Cow::Owned(quoted) => quoted,
    };
    format!("--exclude {quoted}")
}

/// a pattern that matches exactly `path`, its `[`, `*` and `?` each made a set of itself, as
/// for the one file a pasted link names.
pub(crate) fn escape(path: &str) -> String {
    let mut pattern = String::with_capacity(path.len());
    for character in path.chars() {
        match character {
            '[' => pattern.push_str("[[]"),
            '*' => pattern.push_str("[*]"),
            '?' => pattern.push_str("[?]"),
            other => pattern.push(other),
        }
    }
    pattern
}

fn tokens(part: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut chars = part.chars().peekable();
    while let Some(c) = chars.next() {
        tokens.push(match c {
            '?' => Token::One,
            '*' => {
                if chars.peek() == Some(&'*') {
                    return Err(
                        "has ** inside a name. use ** alone between slashes, as in data/**/x.csv"
                            .to_owned(),
                    );
                }
                Token::Many
            }
            '[' => set(&mut chars)?,
            c => Token::Char(c),
        });
    }
    Ok(tokens)
}

fn set(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<Token, String> {
    let negated = chars.next_if(|c| *c == '!' || *c == '^').is_some();
    let mut ranges = Vec::new();
    let mut first = true;
    loop {
        let c = chars.next().ok_or("has a [ that is never closed")?;
        if c == ']' && !first {
            break;
        }
        first = false;
        if chars.peek() == Some(&'-') {
            chars.next();
            match chars.next() {
                Some(']') => {
                    ranges.push((c, c));
                    ranges.push(('-', '-'));
                    break;
                }
                Some(end) if end >= c => ranges.push((c, end)),
                Some(end) => return Err(format!("has the range {c}-{end}, which runs backwards")),
                None => return Err("has a [ that is never closed".to_owned()),
            }
        } else {
            ranges.push((c, c));
        }
    }
    Ok(Token::Set { negated, ranges })
}

/// whether one folder or file name matches its tokens, with `*` backtracking to the last star.
fn matches_name(tokens: &[Token], name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let (mut t, mut c) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while c < chars.len() {
        match tokens.get(t) {
            Some(Token::Many) => {
                star = Some((t, c));
                t += 1;
            }
            Some(token) if fits(token, chars[c]) => {
                t += 1;
                c += 1;
            }
            _ => match star {
                Some((star_t, star_c)) => {
                    t = star_t + 1;
                    c = star_c + 1;
                    star = Some((star_t, star_c + 1));
                }
                None => return false,
            },
        }
    }
    tokens[t..].iter().all(|token| *token == Token::Many)
}

fn fits(token: &Token, c: char) -> bool {
    match token {
        Token::Char(expected) => *expected == c,
        Token::One => true,
        Token::Many => false,
        Token::Set { negated, ranges } => {
            ranges.iter().any(|(low, high)| (*low..=*high).contains(&c)) != *negated
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, path: &str) -> bool {
        Glob::new(pattern).unwrap().matches(path)
    }

    /// a pattern covers a folder when it matches every path below it, at every depth, as an
    /// exclude that leaves nothing in it to list. any name or depth it leaves out, or a folder
    /// beside the one it names, is not covered.
    #[test]
    fn a_pattern_covers_a_folder_whose_every_path_it_matches() {
        for (pattern, folder, covered) in [
            ("access/**", "access", true),
            ("access/**", "access/2023", true),
            ("access/**", "", false),
            ("access/**", "archive", false),
            ("access/**", "accessible", false),
            ("access/**/*", "access", true),
            ("access/*/**", "access", true),
            ("access/*/**", "access/2023", true),
            ("access/*", "access", false),
            ("access/*.csv", "access", false),
            ("**", "", true),
            ("**", "a/b", true),
            ("**/tmp/**", "a/tmp", true),
            ("**/tmp/**", "tmp", true),
            ("**/tmp/**", "a/tmpx", false),
            ("**/tmp/**", "tmp/a", true),
            ("*/**", "a", true),
            ("*/**", "", true),
            ("*/*/**", "", false),
            ("**/*", "x", true),
            ("**/*.csv", "x", false),
            ("a?c/**", "abc", true),
            ("[ab]/**", "c", false),
            ("access", "access", false),
        ] {
            let glob = Glob::new(pattern).unwrap();
            assert_eq!(glob.covers(folder), covered, "{pattern} over {folder:?}");
            if covered {
                for below in ["x", "x/y", ".z", "a b/c.csv"] {
                    let path = if folder.is_empty() {
                        below.to_owned()
                    } else {
                        format!("{folder}/{below}")
                    };
                    assert!(glob.matches(&path), "{pattern} misses {path}");
                }
            }
        }
    }

    /// each word a shell would split or expand reads back whole from the flag, in powershell too,
    /// which ends a quoted string at a curly quote as at a straight one.
    #[test]
    fn an_exclusion_flag_keeps_shell_characters_literal() {
        for (word, _, on_windows) in crate::suggested::tests::QUOTED {
            for windows in [false, true] {
                // a word withheld on windows is never in a command there
                if windows && on_windows.is_none() {
                    continue;
                }
                let flag = exclusion_flag_for(word, windows);
                assert_eq!(
                    crate::suggested::command_words(&flag, windows),
                    Some(vec!["--exclude".to_owned(), escape(word)]),
                    "{flag}"
                );
            }
        }
    }

    #[test]
    fn an_escaped_path_matches_only_itself() {
        for path in ["data[1].csv", "a*b?.csv", "plain/name.csv", "x]y.csv"] {
            assert!(matches(&escape(path), path), "{path}");
        }
        assert!(!matches(&escape("data[1].csv"), "data1.csv"));
        assert!(!matches(&escape("a*.csv"), "abc.csv"));
    }

    /// a name beyond ascii gets a pattern of `?` in its place where that leaves out no other
    /// file, and the flag for exactly the name where it would.
    #[test]
    fn an_exclusion_among_others_leaves_out_one_file() {
        assert_eq!(
            exclusion_flag_among("a\u{200c}b.csv", &["ab.csv"]),
            "--exclude \"a?b.csv\""
        );
        assert_eq!(
            exclusion_flag_among("a\u{200c}b.csv", &["ab.csv", "aXb.csv"]),
            exclusion_flag("a\u{200c}b.csv")
        );
        assert_eq!(
            exclusion_flag_among("ab.csv", &[]),
            exclusion_flag("ab.csv")
        );
    }

    #[test]
    fn stars_stay_inside_one_folder() {
        assert!(matches("*.csv", "iris.csv"));
        assert!(!matches("*.csv", "raw/iris.csv"));
        assert!(matches("raw/*.csv", "raw/iris.csv"));
        assert!(matches("*", "anything"));
        assert!(!matches("*", "a/b"));
        assert!(matches("a*b*c", "aXXbYYc"));
        assert!(!matches("a*b*c", "aXXbYY"));
    }

    #[test]
    fn double_stars_span_folders() {
        assert!(matches("**/*.edf", "sub-01/eeg/sub-01_task-mi_eeg.edf"));
        assert!(
            matches("**/*.edf", "top.edf"),
            "** may match no folder at all"
        );
        assert!(matches("**", "a/b/c"));
        assert!(matches("data/**", "data/x/y.csv"));
        assert!(matches("a/**/z", "a/z"));
        assert!(matches("a/**/z", "a/b/c/z"));
        assert!(!matches("a/**/z", "b/z"));
        assert!(!matches("**/derivatives/**", "sub-01/eeg/x.edf"));
        assert!(matches("**/derivatives/**", "derivatives/x.edf"));
    }

    #[test]
    fn question_marks_and_sets() {
        assert!(matches("sub-0?/x", "sub-07/x"));
        assert!(!matches("sub-0?/x", "sub-7/x"));
        assert!(matches("[abc].txt", "b.txt"));
        assert!(!matches("[!abc].txt", "b.txt"));
        assert!(matches("[a-c]*.txt", "cat.txt"));
        assert!(matches("[]].txt", "].txt"));
        assert!(matches("x[a-].txt", "x-.txt"));
    }

    #[test]
    fn bad_patterns_say_why() {
        for (bad, why) in [
            ("", "cannot be empty"),
            ("a\\b", "patterns use / between folders"),
            ("a\tb", "holds the control character"),
            ("[abc", "has a [ that is never closed"),
            ("a**b", "has ** inside a name"),
            ("[z-a]", "has the range z-a, which runs backwards"),
            ("data/", "has an empty folder name"),
            ("a//b", "has an empty folder name"),
        ] {
            let Err(reason) = Glob::new(bad) else {
                panic!("{bad:?} was taken");
            };
            assert!(reason.contains(why), "{bad:?}: {reason}");
        }
    }

    #[test]
    fn a_name_without_folders_only_matches_the_top() {
        assert!(Glob::new("*.edf").unwrap().is_top_level_only());
        assert!(!Glob::new("**/*.edf").unwrap().is_top_level_only());
    }

    #[test]
    fn a_pattern_names_the_folder_its_matches_lie_in() {
        let folder = |text: &str| Glob::new(text).unwrap().folder();
        assert_eq!(folder("data/train/**").as_deref(), Some("data/train"));
        assert_eq!(folder("/data/train/*.csv").as_deref(), Some("data/train"));
        assert_eq!(folder("data/*/x.csv").as_deref(), Some("data"));
        assert_eq!(folder("data/**/x.csv").as_deref(), Some("data"));
        // what a pasted link to a file in a folder selects
        assert_eq!(
            folder(&escape("odd [1]/a*b?.csv")).as_deref(),
            Some("odd [1]")
        );
        for anywhere in ["*.csv", "x.csv", "**/x.csv", "*/x.csv", "[ab]/x.csv"] {
            assert_eq!(folder(anywhere), None, "{anywhere}");
        }
    }

    /// top-level files need the top alone, and a wildcard folder only the folders it matches.
    #[test]
    fn a_pattern_reaches_only_the_folders_its_matches_can_lie_in() {
        let reach = |text: &str, folder: &str| Glob::new(text).unwrap().may_reach(folder);
        for (text, folder, reached) in [
            ("*.tsv", "", true),
            ("*.tsv", "sub-01", false),
            ("sub-*/anat/*", "sub-01", true),
            ("sub-*/anat/*", "sub-01/anat", true),
            ("sub-*/anat/*", "sub-01/func", false),
            ("sub-*/anat/*", "sub-01/anat/old", false),
            ("**/*.json", "a/b/c", true),
            ("data/**", "data/x/y", true),
            ("data/**", "other", false),
        ] {
            assert_eq!(reach(text, folder), reached, "{text} in {folder:?}");
        }
        let holds = |text: &str, path: &str| Glob::new(text).unwrap().scope_holds(path);
        for (text, path, held) in [
            ("*.tsv", "README", true),
            ("*.tsv", "sub-01/x.tsv", false),
            ("sub-*/anat/*.nii.gz", "sub-01/anat/x.json", true),
            ("sub-*/anat/*.nii.gz", "sub-01/x.nii.gz", false),
            ("sub-*/anat/*.nii.gz", "sub-01/anat/old/x.nii.gz", false),
            ("data/**", "data/x/y.csv", true),
            ("data/**", "data", false),
        ] {
            assert_eq!(holds(text, path), held, "{text} for {path}");
        }
    }

    #[test]
    fn a_pattern_writes_the_folders_its_matches_lie_in() {
        let scope = |text: &str| Glob::new(text).unwrap().scope();
        assert_eq!(scope("*.tsv").as_deref(), Some(""));
        assert_eq!(scope("sub-*/anat/*.nii.gz").as_deref(), Some("sub-*/anat"));
        assert_eq!(scope("/data/**").as_deref(), Some("data"));
        assert_eq!(scope("a/**/z").as_deref(), Some("a"));
        assert_eq!(
            scope(&escape("odd [1]/a*b?.csv")).as_deref(),
            Some("odd [1]")
        );
        for anywhere in ["**", "**/x.csv"] {
            assert_eq!(scope(anywhere), None, "{anywhere}");
        }
    }

    /// a fixed-seed xorshift walk, so a failing case repeats.
    struct Walk(u64);

    impl Walk {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % bound as u64).unwrap()
        }

        fn joined(&mut self, words: &[&str]) -> String {
            let count = 1 + self.below(3);
            (0..count)
                .map(|_| words[self.below(words.len())])
                .collect::<Vec<_>>()
                .join("/")
        }
    }

    #[test]
    fn patterns_agree_with_globs_on_random_paths() {
        let names = ["a", "b", "ab", "a*b", "x[1]", "x?", "é.csv", "a.csv"];
        let parts = [
            "a", "b", "*", "?", "**", "a*", "[ab]", "[!a]", "[*]", "x[[]1]", "*.csv", "é.csv",
        ];
        let mut walk = Walk(0x9e37_79b9_7f4a_7c15);
        for _ in 0..400 {
            let mut globs = Vec::new();
            for _ in 0..walk.below(6) {
                let text = match walk.below(3) {
                    0 => escape(&walk.joined(&names)),
                    1 => format!("/{}", walk.joined(&parts)),
                    _ => walk.joined(&parts),
                };
                globs.extend(Glob::new(&text).ok());
            }
            let patterns = Set::new(globs.clone());
            for _ in 0..40 {
                let path = walk.joined(&names);
                let expected = globs.iter().any(|glob| glob.matches(&path));
                assert_eq!(patterns.matches(&path), expected, "{path} by {globs:?}");
                let first = globs.iter().find(|glob| glob.matches(&path));
                assert_eq!(patterns.matching(&path), first, "{path} by {globs:?}");
            }
        }
    }

    /// every folder on a match's way, the top included, may reach it, and the scope holds the match
    /// unless a `**` at the end matched no folder, as `data/**` matches a file named `data`.
    #[test]
    fn no_folder_holding_a_match_is_skipped() {
        let names = ["a", "b", "ab", "a*b", "x[1]", "é.csv", "a.csv"];
        let parts = [
            "a", "b", "*", "?", "**", "a*", "[ab]", "[!a]", "[*]", "*.csv", "é.csv",
        ];
        let mut walk = Walk(0x2545_f491_4f6c_dd1d);
        let mut matched = 0;
        for _ in 0..2_000 {
            let Ok(glob) = Glob::new(&walk.joined(&parts)) else {
                continue;
            };
            for _ in 0..20 {
                let path = walk.joined(&names);
                if !glob.matches(&path) {
                    continue;
                }
                matched += 1;
                let mut folder = String::new();
                for name in path.split('/') {
                    assert!(glob.may_reach(&folder), "{path} by {glob:?} in {folder:?}");
                    folder = if folder.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{folder}/{name}")
                    };
                }
                let (names, deep) = glob.scoped();
                if !deep || path.split('/').count() > names.len() {
                    assert!(glob.scope_holds(&path), "{path} by {glob:?}");
                }
            }
        }
        assert!(matched > 1_000, "only {matched} matches were tried");
    }

    /// exclude writes one escaped path per file it leaves out, so ten thousand cost one lookup.
    #[test]
    fn literal_patterns_are_looked_up_rather_than_tried() {
        let mut globs: Vec<Glob> = (0..10_000)
            .map(|n| Glob::new(&escape(&format!("pets/images/{n}[1]*.png"))).unwrap())
            .collect();
        globs.push(Glob::new("**/*.tmp").unwrap());
        globs.push(Glob::new("/top/README").unwrap());
        let patterns = Set::new(globs);
        assert_eq!(patterns.wild.len(), 1, "only **/*.tmp is tried in turn");
        assert!(patterns.matches("pets/images/9999[1]*.png"));
        assert!(!patterns.matches("pets/images/99991.png"));
        assert!(patterns.matches("top/README"));
        assert!(patterns.matches("x/y.tmp"));
    }

    #[test]
    fn folders_cover_every_pattern_without_nesting() {
        let globs = |texts: &[&str]| {
            texts
                .iter()
                .map(|t| Glob::new(t).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            folders(&globs(&["b/**", "a/x/*.csv", "a/**", "a-b/**"])),
            Some(vec!["a".to_owned(), "a-b".to_owned(), "b".to_owned()])
        );
        assert_eq!(folders(&globs(&["train/**", "*.json"])), None);
        assert_eq!(folders(&[]), None);
        let many: Vec<String> = (0..=MOST_FOLDERS).map(|n| format!("f{n}/**")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(folders(&globs(&many)), None);
        assert_eq!(
            folders(&globs(&many[..MOST_FOLDERS])).map(|kept| kept.len()),
            Some(MOST_FOLDERS)
        );
    }
}
