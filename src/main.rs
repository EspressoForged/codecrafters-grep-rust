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

/// Helper function to match a single character against a single pattern unit.
///
/// Returns `true` if `text_char` matches the pattern unit.
fn match_char_class(text_char: char, pattern_char: char) -> bool {
    match pattern_char {
        'd' => text_char.is_ascii_digit(),
        'w' => text_char.is_alphanumeric() || text_char == '_',
        _ => false, // Should not be reached for valid backslashed patterns
    }
}

/// The core recursive matching engine.
///
/// Tries to match the `pattern` at the beginning of the `text`.
///
/// - `pattern`: The regex pattern slice to match.
/// - `text`: The text slice to match against.
///
/// Returns `true` if the pattern matches at the start of the text.
fn match_recursive(pattern: &str, text: &str) -> bool {
    // Base case: If the pattern is empty, we have successfully matched everything.
    if pattern.is_empty() {
        return true;
    }

    // Special case: End-of-string anchor '$'
    if pattern == "$" {
        return text.is_empty();
    }
    
    // If text is empty but the pattern is not, we can't match.
    if text.is_empty() {
        return false;
    }

    // Peek at the first character of the text.
    let text_char = text.chars().next().unwrap();
    // Get the rest of the text for the recursive call.
    let text_rest = &text[text_char.len_utf8()..];
    
    // --- Main Matching Logic ---
    
    // Handle backslashed character classes like \d and \w
    if pattern.starts_with('\\') && pattern.len() > 1 {
        let pattern_char = pattern.chars().nth(1).unwrap();
        if match_char_class(text_char, pattern_char) {
            // Matched a character class, recurse on the rest.
            return match_recursive(&pattern[2..], text_rest);
        }
    }
    // Handle positive and negative character groups like [abc] and [^abc]
    else if pattern.starts_with('[') && pattern.contains(']') {
        let closing_bracket_idx = pattern.find(']').unwrap();
        let inner = &pattern[1..closing_bracket_idx];
        let matched = if let Some(negated_chars) = inner.strip_prefix('^') {
            !negated_chars.contains(text_char)
        } else {
            inner.contains(text_char)
        };
        
        if matched {
            // Matched the group, recurse on pattern after the ']'
            return match_recursive(&pattern[closing_bracket_idx + 1..], text_rest);
        }
    }
    // Handle literal characters
    else {
        let pattern_char = pattern.chars().next().unwrap();
        if pattern_char == text_char {
            // Matched a literal, recurse on the rest.
            return match_recursive(&pattern[pattern_char.len_utf8()..], text_rest);
        }
    }

    // If none of the above conditions led to a match.
    false
}

/// Public entry point for the matching logic.
///
/// This function handles the high-level logic, such as start-of-line
/// anchors and iterating through the input to find a match anywhere.
#[instrument(skip(input_line), fields(pattern = %pattern))]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    // Trim potential trailing newline character from stdin.
    let trimmed_line = input_line.trim_end();
    
    // Handle the start-of-string anchor '^'
    if let Some(pat) = pattern.strip_prefix('^') {
        info!("Pattern has start anchor '^', matching only from the beginning.");
        return Ok(match_recursive(pat, trimmed_line));
    }

    // For patterns without a start anchor, we must iterate in a way that is
    // safe for multi-byte UTF-8 characters.
    let mut text_slice = trimmed_line;
    loop {
        if match_recursive(pattern, text_slice) {
            return Ok(true); // Match found.
        }
        // If the slice is empty, we've checked all possible start positions.
        if text_slice.is_empty() {
            break;
        }
        // Safely advance the slice by one full character.
        let char_len = text_slice.chars().next().unwrap().len_utf8();
        text_slice = &text_slice[char_len..];
    }
    

    // If the loop completes without finding a match.
    info!("No match found in input line.");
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