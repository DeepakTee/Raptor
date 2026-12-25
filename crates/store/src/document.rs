//! The user's own files. Nothing here may lose text: a save either finishes or
//! leaves the old file as it was.

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::files::{self, Flush, Like};

/// More than this is not a file of queries, and would make the editor crawl.
const LARGEST: u64 = 64 * 1024 * 1024;
const MARK: &str = "\u{feff}";

/// Tells one content of a file from another (FIL-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    length: u64,
    sum: u64,
}

impl Stamp {
    /// The stamp of a file with these bytes.
    pub fn of(bytes: &[u8]) -> Self {
        Self { length: bytes.len() as u64, sum: files::sum(bytes) }
    }

    /// The stamp of a file as it is now. `None` if there is none.
    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        Ok(files::read(path)?.map(|bytes| Self::of(&bytes)))
    }
}

/// How the lines of a file end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    /// `\n`, or there is only one line.
    #[default]
    Unix,
    /// `\r\n` everywhere. The text in memory has `\n` instead.
    Windows,
    /// Not the same everywhere. The text in memory has them as they are.
    Mixed,
}

/// What must be put back when a file is written (FIL-4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFormat {
    /// It starts with a byte-order mark.
    pub mark: bool,
    /// How its lines end.
    pub line_ending: LineEnding,
}

impl TextFormat {
    fn decode(text: &str) -> (String, Self) {
        let bare = text.strip_prefix(MARK);
        let mark = bare.is_some();
        let text = bare.unwrap_or(text);
        let windows = text.matches("\r\n").count();
        let all = text.matches('\n').count();
        // A lone `\r` must also survive.
        let returns = text.matches('\r').count();
        let (text, line_ending) = match (windows, returns) {
            (_, 0) => (text.to_owned(), LineEnding::Unix),
            (w, r) if w == all && w == r => (text.replace("\r\n", "\n"), LineEnding::Windows),
            _ => (text.to_owned(), LineEnding::Mixed),
        };
        (text, Self { mark, line_ending })
    }

    /// The bytes to write for a text.
    pub fn encode(self, text: &str) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(text.len() + 3);
        if self.mark {
            bytes.extend(MARK.as_bytes());
        }
        match self.line_ending {
            // Pasted text may have brought its own `\r\n`.
            LineEnding::Windows => {
                bytes.extend(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
            }
            _ => bytes.extend(text.as_bytes()),
        }
        bytes
    }
}

/// An open file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    /// Its text, as the editor needs it.
    pub text: String,
    /// What must be put back when it is written.
    pub format: TextFormat,
    /// The content it was read from.
    pub stamp: Stamp,
    /// It is not UTF-8, so `text` is only our best reading of it. Never write it
    /// back over the file.
    pub converted: bool,
}

impl fmt::Debug for Document {
    /// Leaves out the text, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("format", &self.format)
            .field("converted", &self.converted)
            .finish_non_exhaustive()
    }
}

impl Document {
    /// Reads a file. Never changes it.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let about = fs::metadata(path).map_err(OpenError::Io)?;
        if !about.is_file() {
            return Err(OpenError::NotAFile);
        }
        if about.len() > LARGEST {
            return Err(OpenError::TooLarge);
        }
        let bytes = fs::read(path).map_err(OpenError::Io)?;
        let stamp = Stamp::of(&bytes);
        let (text, converted) = match String::from_utf8(bytes) {
            Ok(text) => (text, false),
            Err(error) => (convert(error.as_bytes()), true),
        };
        let (text, format) = TextFormat::decode(&text);
        Ok(Self { text, format, stamp, converted })
    }
}

/// Reads bytes that are not UTF-8: as UTF-16 if they say so, else as Latin-1,
/// which gives every byte a letter, so that nothing disappears.
fn convert(bytes: &[u8]) -> String {
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| read(*pair)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => bytes.iter().copied().map(char::from).collect(),
    }
}

/// Why a file cannot be opened.
#[derive(Debug)]
pub enum OpenError {
    /// It is a folder or a device.
    NotAFile,
    /// It has more than 64 MB.
    TooLarge,
    /// The operating system refused.
    Io(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFile => f.write_str("This is not a file."),
            Self::TooLarge => f.write_str("The file has more than 64 MB."),
            Self::Io(error) => write!(f, "The file cannot be read: {}.", error.kind()),
        }
    }
}

impl std::error::Error for OpenError {}

/// What a save may replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Replaces {
    /// Only the content that was read, so that nobody else's work is lost.
    Only(Stamp),
    /// Whatever is there. The user has agreed.
    Anything,
}

/// How a save writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    /// Into a new file, which then takes the place of the old one.
    #[default]
    Safely,
    /// Over the old content. If this breaks off, the file is damaged, so ask
    /// first and keep a backup until it is done.
    InPlace,
}

/// Why a save did not happen. The file is as it was, except where noted.
#[derive(Debug)]
pub enum SaveError {
    /// Somebody else has changed or deleted it. Ask which version to keep.
    ChangedOutside,
    /// No file can be made beside it. Offer [`How::InPlace`].
    FolderNotWritable,
    /// The file is write-protected.
    FileNotWritable,
    /// The operating system refused. With [`How::InPlace`] the file may be damaged.
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedOutside => f.write_str("Another program has changed this file."),
            Self::FolderNotWritable => f.write_str("No new file can be made in this folder."),
            Self::FileNotWritable => f.write_str("The file is write-protected."),
            Self::Io(error) => write!(f, "The file cannot be written: {}.", error.kind()),
        }
    }
}

impl std::error::Error for SaveError {}

/// Writes a text to the user's file and flushes it to the disk (FIL-2). Follows
/// links, and keeps permissions, access lists and extended attributes (FIL-3).
pub fn save(
    path: &Path,
    text: &str,
    format: TextFormat,
    replaces: Replaces,
    how: How,
) -> Result<Stamp, SaveError> {
    let bytes = format.encode(text);
    let target = follow(path).map_err(SaveError::Io)?;
    let old = files::read(&target).map_err(SaveError::Io)?;
    if let Replaces::Only(stamp) = replaces
        && old.as_deref().map(Stamp::of) != Some(stamp)
    {
        return Err(SaveError::ChangedOutside);
    }
    let exists = old.is_some();
    drop(old);
    if exists {
        // Replacing would get around the protection.
        OpenOptions::new().write(true).open(&target).map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                SaveError::FileNotWritable
            }
            _ => SaveError::Io(error),
        })?;
    }
    match how {
        How::InPlace => over(&target, &bytes).map_err(SaveError::Io)?,
        How::Safely => {
            let like = if exists { Like::File(&target) } else { Like::Usual };
            files::replace_like(&target, &bytes, like, Flush::Yes).map_err(
                |error| match error {
                    files::Problem::NoNewFile(error)
                        if exists && error.kind() == io::ErrorKind::PermissionDenied =>
                    {
                        SaveError::FolderNotWritable
                    }
                    files::Problem::NoNewFile(error) | files::Problem::Later(error) => {
                        SaveError::Io(error)
                    }
                },
            )?;
        }
    }
    Ok(Stamp::of(&bytes))
}

fn over(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Where a path really leads. The last part need not exist, also not behind a
/// link.
fn follow(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    // As many links as macOS itself follows.
    for _ in 0..32 {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_owned();
        let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
        let folder = fs::canonicalize(folder.unwrap_or(Path::new(".")))?;
        let here = folder.join(name);
        match fs::read_link(&here) {
            Ok(link) => path = folder.join(link),
            Err(_) => return Ok(here),
        }
    }
    Err(io::Error::other("too many links"))
}

/// Whether two paths lead to the same file, for focusing the tab that has it.
pub fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if a == b {
        return true;
    }
    match (File::open(a).and_then(|f| f.metadata()), File::open(b).and_then(|f| f.metadata())) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use proptest::prelude::*;

    use super::*;
    use crate::files::{FAIL_AT, Step};

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn write(path: &Path, text: &str) -> Result<Stamp, SaveError> {
        save(path, text, TextFormat::default(), Replaces::Anything, How::Safely)
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        let mut names: Vec<_> =
            entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_failure_at_any_step_leaves_the_old_file_whole() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        fs::write(&path, "old").unwrap();
        for kind in [io::ErrorKind::StorageFull, io::ErrorKind::PermissionDenied] {
            for at in [Step::Make, Step::Copy, Step::Write, Step::Flush, Step::Rename] {
                FAIL_AT.set(Some((at, kind)));
                let result = write(&path, "new");
                FAIL_AT.set(None);
                match result {
                    Err(SaveError::FolderNotWritable) => {
                        assert_eq!((at, kind), (Step::Make, io::ErrorKind::PermissionDenied));
                    }
                    Err(SaveError::Io(error)) => assert_eq!(error.kind(), kind),
                    other => panic!("{other:?}"),
                }
                assert_eq!(fs::read_to_string(&path).unwrap(), "old", "{at:?}");
                assert_eq!(names(folder.path()), ["a.sql"], "{at:?}");
            }
        }
        write(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn a_folder_that_is_not_writable_gives_a_choice() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        fs::write(&path, "old").unwrap();
        let mode = |mode| fs::set_permissions(folder.path(), PermissionsExt::from_mode(mode));
        mode(0o500).unwrap();
        let refused = write(&path, "new");
        let kept = fs::read_to_string(&path).unwrap();
        let agreed = save(&path, "new", TextFormat::default(), Replaces::Anything, How::InPlace);
        mode(0o700).unwrap();
        assert!(matches!(refused, Err(SaveError::FolderNotWritable)));
        assert_eq!(kept, "old");
        assert_eq!(agreed.unwrap(), Stamp::of(b"new"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn a_write_protected_file_stays() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, PermissionsExt::from_mode(0o444)).unwrap();
        assert!(matches!(write(&path, "new"), Err(SaveError::FileNotWritable)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    }

    #[test]
    fn links_stay_links() {
        let folder = folder();
        let real = folder.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("a.sql"), "old").unwrap();
        let link = folder.path().join("link.sql");
        symlink("second.sql", &link).unwrap();
        symlink("real/a.sql", folder.path().join("second.sql")).unwrap();
        write(&link, "new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(real.join("a.sql")).unwrap(), "new");
        assert!(same_file(&link, &real.join("a.sql")));

        let dangling = folder.path().join("dangling.sql");
        symlink("real/not-yet.sql", &dangling).unwrap();
        write(&dangling, "made").unwrap();
        assert_eq!(fs::read_to_string(real.join("not-yet.sql")).unwrap(), "made");

        let ring = folder.path().join("ring.sql");
        symlink("ring.sql", &ring).unwrap();
        assert!(matches!(write(&ring, "x"), Err(SaveError::Io(_))));
    }

    /// Runs one of macOS's own tools.
    fn tool(name: &str, arguments: &[&str], path: &Path) -> String {
        let output = std::process::Command::new(name).args(arguments).arg(path).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn permissions_attributes_and_access_lists_survive() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, PermissionsExt::from_mode(0o640)).unwrap();
        tool("/usr/bin/xattr", &["-w", "com.example.tag", "blue"], &path);
        tool("/bin/chmod", &["+a", "everyone deny delete"], &path);
        // The file may not be deleted, but its folder allows replacing it.
        let result = write(&path, "new");
        if result.is_err() {
            tool("/bin/chmod", &["-N"], &path);
            tool("/bin/chmod", &["+a", "everyone allow read"], &path);
            write(&path, "new").unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(tool("/usr/bin/xattr", &["-p", "com.example.tag"], &path).trim(), "blue");
        assert!(tool("/bin/ls", &["-le"], &path).contains("everyone"));
        tool("/bin/chmod", &["-N"], &path);
    }

    #[test]
    fn a_new_file_is_not_private() {
        let folder = folder();
        let (ours, usual) = (folder.path().join("a.sql"), folder.path().join("b"));
        write(&ours, "x").unwrap();
        fs::write(&usual, "x").unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode(&ours), mode(&usual));
    }

    #[test]
    fn changes_by_others_are_noticed_by_content() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        fs::write(&path, "one").unwrap();
        let document = Document::open(&path).unwrap();
        // Written again, but the same.
        fs::write(&path, "one").unwrap();
        let only = |stamp| save(&path, "mine", document.format, Replaces::Only(stamp), How::Safely);
        let stamp = only(document.stamp).unwrap();
        assert_eq!(Stamp::read(&path).unwrap(), Some(stamp));
        fs::write(&path, "two").unwrap();
        assert!(matches!(only(stamp), Err(SaveError::ChangedOutside)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        fs::remove_file(&path).unwrap();
        assert!(matches!(only(stamp), Err(SaveError::ChangedOutside)));
    }

    #[test]
    fn files_that_are_not_utf8_are_converted_and_marked() {
        let folder = folder();
        let path = folder.path().join("a.sql");
        for (bytes, expected) in [
            (&b"SELECT '\xe4'"[..], "SELECT 'ä'"),
            (b"\xff\xfeS\0Q\0\xe4\0", "SQä"),
            (b"\xfe\xff\0S\0Q\0\xe4", "SQä"),
        ] {
            fs::write(&path, bytes).unwrap();
            let document = Document::open(&path).unwrap();
            assert!(document.converted);
            assert_eq!(document.text, expected);
        }
        fs::write(&path, "ä").unwrap();
        assert!(!Document::open(&path).unwrap().converted);
        assert!(matches!(Document::open(folder.path()), Err(OpenError::NotAFile)));
        assert!(matches!(Document::open(&folder.path().join("no")), Err(OpenError::Io(_))));
    }

    #[test]
    fn line_endings_and_the_mark_come_back() {
        for (bytes, text, line_ending, mark) in [
            ("a\nb\n", "a\nb\n", LineEnding::Unix, false),
            ("a\r\nb\r\n", "a\nb\n", LineEnding::Windows, false),
            ("\u{feff}a\r\nb", "a\nb", LineEnding::Windows, true),
            ("a\r\nb\n", "a\r\nb\n", LineEnding::Mixed, false),
            ("a\rb\r\n", "a\rb\r\n", LineEnding::Mixed, false),
            ("", "", LineEnding::Unix, false),
        ] {
            let (found, format) = TextFormat::decode(bytes);
            assert_eq!((&*found, format), (text, TextFormat { mark, line_ending }));
            assert_eq!(format.encode(&found), bytes.as_bytes());
        }
    }

    proptest! {
        #[test]
        fn opening_and_saving_changes_no_byte(text in "[a\r\n\u{feff}é]{0,20}") {
            let (found, format) = TextFormat::decode(&text);
            prop_assert_eq!(format.encode(&found), text.as_bytes());
        }
    }
}
