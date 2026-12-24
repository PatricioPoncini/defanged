//! Messages for the user, and file names that are safe to display.

use std::path::Path;

use defanged_ipc::FailureCode;
use defanged_supervisor::Problem;

/// Longest file name shown, in characters.
const MAX_NAME_LENGTH: usize = 60;

/// Always visible, so that opening a file is not mistaken for approving it.
pub(crate) const NOTICE: &str =
    "Files open in isolation. Defanged does not check whether they are safe.";

/// Explains a problem without including file contents or paths.
pub(crate) fn explain(problem: Problem) -> &'static str {
    match problem {
        Problem::Unreadable => {
            "This file could not be read. Check that it exists and that you can open it."
        }
        Problem::NotStarted => {
            "The isolated process could not start, so the file was not opened. Reinstall Defanged if this keeps happening."
        }
        Problem::Crashed => {
            "The isolated process stopped while handling this file, so it was closed. The file may be damaged or need too much memory."
        }
        Problem::TimedOut => "This file took too long to process, so it was closed.",
        Problem::BrokeProtocol => {
            "The isolated process behaved unexpectedly, so this file was closed. It may be malicious."
        }
        Problem::Reported(code) => match code {
            FailureCode::SandboxUnavailable => {
                "This system could not isolate the file, so it was not opened. On Linux, Defanged needs kernel 6.7 or later with Landlock enabled."
            }
            FailureCode::UnsupportedFormat => {
                "This file type is not supported. Defanged opens PDF, PNG, JPEG, GIF and WebP files."
            }
            FailureCode::MalformedDocument => "This file is damaged or incomplete.",
            FailureCode::PasswordRequired => {
                "This PDF is protected with a password. Defanged cannot open protected files yet."
            }
            FailureCode::LimitExceeded => "This file is too large or complex to open.",
            FailureCode::Internal => "Something went wrong while processing this file.",
        },
    }
}

/// Returns the last part of a path, made safe to display.
///
/// Invisible characters can disguise a name: with a right-to-left override,
/// `invoice\u{202e}fdp.exe` looks like `invoiceexe.pdf`. They are replaced with
/// a visible mark.
pub(crate) fn display_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut characters = name
        .chars()
        .map(|c| if is_deceptive(c) { '\u{fffd}' } else { c });
    let start: String = characters.by_ref().take(MAX_NAME_LENGTH).collect();
    if characters.next().is_none() {
        return start;
    }
    // Keep the end, because it has the extension.
    let end: Vec<char> = name.chars().rev().take(12).collect();
    let end: String = end
        .into_iter()
        .rev()
        .map(|c| if is_deceptive(c) { '\u{fffd}' } else { c })
        .collect();
    let start: String = start
        .chars()
        .take(MAX_NAME_LENGTH.saturating_sub(13))
        .collect();
    format!("{start}…{end}")
}

/// Control characters, and invisible ones that hide or reorder text.
fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_the_file_name() {
        assert_eq!(display_name(Path::new("/home/ana/taxes.pdf")), "taxes.pdf");
        assert_eq!(display_name(Path::new("/tmp/año 1.pdf")), "año 1.pdf");
    }

    #[test]
    fn reveals_deceptive_characters() {
        let name = display_name(Path::new("invoice\u{202e}fdp.exe"));
        assert_eq!(name, "invoice\u{fffd}fdp.exe");
        assert_eq!(
            display_name(Path::new("a\nb\u{200b}.pdf")),
            "a\u{fffd}b\u{fffd}.pdf"
        );
    }

    #[test]
    fn shortens_long_names_but_keeps_the_extension() {
        let name = display_name(Path::new(&format!("{}\u{202e}.pdf.exe", "a".repeat(300))));
        assert_eq!(name.chars().count(), MAX_NAME_LENGTH);
        assert!(name.ends_with("\u{fffd}.pdf.exe"), "{name}");
    }

    #[test]
    fn never_calls_a_file_safe() {
        for problem in [Problem::Crashed, Problem::TimedOut, Problem::BrokeProtocol] {
            assert!(!explain(problem).contains("safe"));
        }
        assert!(NOTICE.contains("does not check"));
    }
}
