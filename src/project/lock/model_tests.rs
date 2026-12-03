//! generated valid locks exercise both readers instead of mostly rejecting random text.

use super::*;

/// generated values read from fixed bytes. reading past the end gives zeros, so any input works.
struct Tape<'a> {
    bytes: &'a [u8],
    next: usize,
}

impl<'a> Tape<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, next: 0 }
    }
    fn byte(&mut self) -> u8 {
        let value = self.bytes.get(self.next).copied().unwrap_or(0);
        self.next += 1;
        value
    }
    fn number(&mut self) -> u64 {
        u64::from_le_bytes(std::array::from_fn(|_| self.byte()))
    }
    fn text(&mut self) -> String {
        const CHARS: &[char] = &[
            'a', 'Z', ' ', '"', '\\', '\n', '\r', '\t', '\0', '\u{7f}', '\u{85}', 'é', '\u{301}',
            'ẞ', 'ς', '名', '🚀',
        ];
        (0..self.byte() % 24)
            .map(|_| CHARS[usize::from(self.byte()) % CHARS.len()])
            .collect()
    }
}

/// the inputs the generator reads: a few fixed edge cases, then a seeded run of random bytes.
fn inputs() -> Vec<Vec<u8>> {
    let mut cases = vec![vec![], vec![255; 128], vec![1; 128], vec![42; 256]];
    let mut random = fastrand::Rng::with_seed(0x10cc_5eed);
    for _ in 0..64 {
        let mut bytes = vec![0; 1024];
        random.fill(&mut bytes);
        cases.push(bytes);
    }
    cases
}

/// a valid lock read from `bytes`: one to three datasets of up to four files each, with awkward
/// names, sizes and text.
fn generated(bytes: &[u8]) -> Lock {
    let mut input = Tape::new(bytes);
    let mut datasets = Vec::new();
    for dataset_index in 0..=input.byte() % 3 {
        let mut files = Vec::new();
        for file_index in 0..input.byte() % 5 {
            let leaf = [
                "café.csv",
                "cafe\u{301}.csv",
                "quote\".csv",
                "名.csv",
                "x.csv",
            ][usize::from(input.byte()) % 5];
            let size = match input.byte() % 6 {
                0 => 0,
                1 => 1,
                2 => i64::MAX as u64,
                3 => u64::from(u32::MAX) + 1,
                _ => input.number() & i64::MAX as u64,
            };
            files.push(LockedFile {
                path: format!("{file_index}/{leaf}"),
                size,
                sha256: digest::sha256(input.text().as_bytes()),
                md5: (input.byte() & 1 != 0)
                    .then(|| Md5::from_hex("900150983cd24fb0d6963f7d28e17f72").unwrap()),
                url: format!("https://example.org/{}", input.text()),
                unpacks_to: (input.byte() & 1 != 0)
                    .then(|| digest::sha256(input.text().as_bytes())),
            });
        }
        let flags = input.byte();
        let (extract, web_page, decompress) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        let access = [
            Access::Public,
            Access::Login,
            Access::Terms,
            Access::Unknown,
        ][usize::from(input.byte()) % 4];
        // a reader escapes every control character but tab and line break, so those it would
        // change are left out of the generated words
        let mut optional = || {
            (input.byte() & 1 != 0)
                .then(|| input.text().replace(['\r', '\0', '\u{7f}', '\u{85}'], "?"))
        };
        let title = optional();
        let license = optional();
        let doi = optional();
        datasets.push(Locked {
            name: format!("set{dataset_index}"),
            reference: format!("https://example.org/{}", input.text()),
            spec: format!("sha256:{}", digest::sha256(bytes)),
            at: None,
            extract,
            decompress,
            web_page,
            resolved: input.text(),
            title,
            license,
            doi,
            access,
            timestamp: input.text(),
            files,
        });
    }
    Lock {
        datasets,
        stated: Vec::new(),
        waiting: Vec::new(),
    }
}

/// the most files a generated dataset lists in data.lock itself, so some keep a list beside it.
const INLINE: usize = 2;

/// writes the lists `lock` keeps beside data.lock into a project folder.
fn project(lock: &Lock) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(lists::FOLDER)).unwrap();
    for (part, text) in lock.lists_with(INLINE) {
        std::fs::write(root.path().join(part), lists::compress(&text).unwrap()).unwrap();
    }
    root
}

/// checks that `lock` renders, reads back and renders again the same through both readers.
fn compare(lock: &Lock) {
    let root = project(lock);
    let read = |text: &str| Lock::read(text, root.path()).unwrap();
    let rendered = lock.render_with(INLINE);
    let fast = canonical::read(&rendered, false);
    assert_eq!(
        fast.as_ref(),
        Some(&parse_toml(&rendered).unwrap()),
        "{rendered}"
    );
    assert_eq!(&read(&rendered), lock, "{rendered}");
    assert_eq!(
        canonical::read(&rendered.replace('\n', "\r\n"), false),
        fast
    );
    assert_eq!(&read(&format!("\u{feff}{rendered}")), lock);
    assert_eq!(read(&rendered).render_with(INLINE), rendered);
    let mut shuffled = lock.clone();
    shuffled.datasets.reverse();
    for dataset in &mut shuffled.datasets {
        dataset.files.reverse();
    }
    assert_eq!(shuffled.render_with(INLINE), rendered);
}

/// line ends, a leading byte order mark and the order a lock was built in change nothing. each
/// generated lock reads back the same through the fast reader and the general one.
#[test]
fn every_generated_lock_reads_back_alike_through_both_readers() {
    compare(&Lock::default());
    for bytes in inputs() {
        compare(&generated(&bytes));
    }
}

/// the readers agree on each change to a generated lock. a change they accept, such as other
/// spacing, line ends or a comment, reads as the same lock the round trip test reads back.
#[test]
fn lock_reader_mutations_agree() {
    for bytes in inputs() {
        let lock = generated(&bytes);
        let root = project(&lock);
        let text = lock.render_with(INLINE);
        let variants = [
            text.replacen("version = 1", "version=1", 1),
            text.replacen("version = 1", "version = 0", 1),
            text.replacen("version = 1", "version = 2", 1),
            text.replacen("size = ", "size = +", 1),
            text.replacen("size = ", "size = 0", 1),
            text.replacen("sha256 = \"", "sha256 = \"x", 1),
            text.replacen("path = \"", "path = \"../", 1),
            text.replacen(" },\n", ", unknown = 1 },\n", 1),
            text.replacen("file_count = ", "file_count = 1", 1),
            text.replacen("files_in = [", "files = [", 1),
            text.replace('\n', "\r\n"),
            text.trim_end().to_owned(),
            format!("{text}# comment\n"),
        ];
        for changed in variants {
            let generic = parse_toml(&changed);
            let normal = parse(&changed);
            assert_eq!(normal.as_ref().ok(), generic.as_ref().ok(), "{changed}");
            for comments in [false, true] {
                if let Some(fast) = canonical::read(&changed, comments) {
                    assert_eq!(generic.as_ref().ok(), Some(&fast), "{changed}");
                }
            }
            if let Ok(resolved) = normal.and_then(|parsed| resolve(parsed, Some(root.path()))) {
                assert_eq!(resolved, lock, "{changed}");
            }
        }
    }
}
