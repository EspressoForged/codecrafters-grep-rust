use anyhow::{bail, Context, Result};
use clap::Parser;
use std::fs::File;
use std::io::{self, BufRead};
use std::path::PathBuf;
use std::process;
use tracing::{info, instrument, Level};
use tracing_subscriber;
use walkdir::WalkDir;

/// A grep-like command tool to search for patterns in input.
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    /// The pattern to search for
    #[arg(short = 'E', long = "pattern")]
    pattern: String,

    /// The directory to search in. Reads from stdin if not provided.
    path: Option<PathBuf>,

    /// Enable recursive search through the specified directory.
    #[arg(short, long)]
    recursive: bool,
}

/// The core recursive matching engine.
///
/// Tries to match the `pattern` at the beginning of the `text`. This function now
/// handles `.` (any character), `?` (zero or one), and `+` (one or more) quantifiers.
fn match_recursive(pattern: &str, text: &str) -> bool {
    // Base case: If the pattern is empty, we have successfully matched everything.
    if pattern.is_empty() {
        return true;
    }

    // Special case: End-of-string anchor '$' only matches if the text is also empty.
    if pattern == "$" {
        return text.is_empty();
    }

    // Check for quantifiers `?` or `+`. This requires peeking ahead.
    let (unit_matches, unit_len) = match_first_unit(pattern, text);
    if unit_len > 0 { // A pattern unit was successfully identified
        let rest_of_pattern = &pattern[unit_len..];
        let quantifier = rest_of_pattern.chars().next();

        if quantifier == Some('?') {
            let pattern_after_quantifier = &rest_of_pattern[1..];
            // Two possibilities for `?`:
            // 1. Match the unit zero times: try matching the rest of the pattern against the current text.
            // 2. Match the unit one time: if the unit matched, try matching the rest of the pattern against the rest of the text.
            return match_recursive(pattern_after_quantifier, text) ||
                   (unit_matches && match_recursive(pattern_after_quantifier, &text[text.chars().next().unwrap().len_utf8()..]));
        }

        if quantifier == Some('+') {
            // For `+`, the unit MUST match at least once.
            if unit_matches {
                let text_rest = &text[text.chars().next().unwrap().len_utf8()..];
                let pattern_after_quantifier = &rest_of_pattern[1..];
                // Two possibilities after the first match:
                // 1. Consider the `+` satisfied and match the rest of the pattern.
                // 2. Try to match the `unit+` pattern again against the rest of the text.
                return match_recursive(pattern_after_quantifier, text_rest) || match_recursive(pattern, text_rest);
            }
            return false; // Did not match even once.
        }
    }

    // Default case (no quantifier): if the first unit matches, recurse.
    if unit_matches {
        let text_rest = &text[text.chars().next().unwrap().len_utf8()..];
        return match_recursive(&pattern[unit_len..], text_rest);
    }

    false
}

/// Helper to match the first "unit" of a pattern against the first char of text.
///
/// A "unit" can be a literal, `.`, `\d`, `\w`, or `[...]`.
///
/// Returns a tuple: `(bool, usize)` where the bool is whether it matched,
/// and the usize is the length of the pattern unit in bytes.
fn match_first_unit(pattern: &str, text: &str) -> (bool, usize) {
    if text.is_empty() {
        return (false, 0);
    }
    let text_char = text.chars().next().unwrap();
    let mut pattern_chars = pattern.chars();
    let pattern_char = pattern_chars.next().unwrap();

    match pattern_char {
        '.' => (true, 1),
        '\\' => {
            let escaped_char = pattern_chars.next().unwrap_or(' ');
            let matches = match escaped_char {
                'd' => text_char.is_ascii_digit(),
                'w' => text_char.is_alphanumeric() || text_char == '_',
                _ => false,
            };
            (matches, 2)
        }
        '[' => {
            if let Some(closing_idx) = pattern.find(']') {
                let inner = &pattern[1..closing_idx];
                let matches = if let Some(negated) = inner.strip_prefix('^') {
                    !negated.contains(text_char)
                } else {
                    inner.contains(text_char)
                };
                (matches, closing_idx + 1)
            } else {
                (false, 0) // Malformed pattern
            }
        }
        _ => { // Literal character
            (pattern_char == text_char, pattern_char.len_utf8())
        }
    }
}

/// Public entry point for the matching logic.
#[instrument(skip(input_line), fields(pattern = %pattern))]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    let trimmed_line = input_line.trim_end();
    
    if let Some(pat) = pattern.strip_prefix('^') {
        return Ok(match_recursive(pat, trimmed_line));
    }

    let mut text_slice = trimmed_line;
    loop {
        if match_recursive(pattern, text_slice) {
            return Ok(true);
        }
        if text_slice.is_empty() {
            break;
        }
        let char_len = text_slice.chars().next().unwrap().len_utf8();
        text_slice = &text_slice[char_len..];
    }
    
    Ok(false)
}

/// Recursively searches for a pattern in all files within a given directory.
#[instrument]
fn run_recursive_search(path: &PathBuf, pattern: &str) -> Result<bool> {
    info!(dir = %path.display(), "Starting recursive search");
    if !path.is_dir() {
        bail!("The path for recursive search must be a directory.");
    }

    let mut any_match_found = false;

    for entry in WalkDir::new(path).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let file_path = entry.path();
            let file = File::open(file_path)
                .with_context(|| format!("Failed to open file: {}", file_path.display()))?;
            let reader = io::BufReader::new(file);

            for line_result in reader.lines() {
                let line = line_result
                    .with_context(|| format!("Failed to read line from {}", file_path.display()))?;

                if match_pattern(&line, pattern)? {
                    any_match_found = true;
                    println!("{}:{}", file_path.display(), line);
                }
            }
        }
    }

    Ok(any_match_found)
}

/// Reads a single line from standard input and checks if it matches the pattern.
#[instrument]
fn run_stdin_search(pattern: &str) -> Result<bool> {
    info!("Reading from standard input");
    let mut input_line = String::new();
    io::stdin()
        .read_line(&mut input_line)
        .context("Failed to read line from standard input")?;

    info!(input = %input_line.trim(), "Read line from stdin");
    match_pattern(&input_line, pattern)
}

/// Main entry point for the command-line tool.
fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .with_writer(io::stderr)
        .init();

    let args = Cli::parse();
    info!(args = ?args, "Parsed command-line arguments");

    let match_found = if args.recursive {
        let path = args
            .path
            .context("A directory path is required for recursive search")?;
        run_recursive_search(&path, &args.pattern)?
    } else {
        run_stdin_search(&args.pattern)?
    };

    if match_found {
        info!("Match found. Exiting with status 0.");
        process::exit(0);
    } else {
        info!("No match found. Exiting with status 1.");
        process::exit(1);
    }
}