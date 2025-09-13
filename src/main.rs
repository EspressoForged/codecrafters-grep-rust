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

/// The core matching engine. Tries to match `pattern` at the start of `text`.
/// Returns `Some(len)` if a match is found, where `len` is the number of bytes
/// of `text` that were consumed. Returns `None` if no match.
fn match_pattern_at_start(pattern: &str, text: &str) -> Option<usize> {
    if pattern.is_empty() { return Some(0); }
    if pattern == "$" { return if text.is_empty() { Some(0) } else { None }; }

    let (unit_len, rest_of_pattern) = get_first_unit_len(pattern)?;
    let unit_pattern = &pattern[..unit_len];
    let quantifier = rest_of_pattern.chars().next();

    if quantifier == Some('?') {
        let pattern_after_quantifier = &rest_of_pattern[1..];
        // Path A (greedy): Try to match the unit once, then match the rest.
        if let Some(consumed_unit) = match_unit(unit_pattern, text) {
            if let Some(consumed_rest) = match_pattern_at_start(pattern_after_quantifier, &text[consumed_unit..]) {
                return Some(consumed_unit + consumed_rest);
            }
        }
        // Path B (backtrack): Skip the optional unit and match the rest.
        return match_pattern_at_start(pattern_after_quantifier, text);
    }
    
    if quantifier == Some('+') {
        let pattern_after_quantifier = &rest_of_pattern[1..];
        // Must match the unit at least once.
        if let Some(consumed_one) = match_unit(unit_pattern, text) {
            let text_after_one = &text[consumed_one..];
            // Path A (greedy): Try to match the whole `unit+...` pattern again.
            if let Some(consumed_more) = match_pattern_at_start(pattern, text_after_one) {
                return Some(consumed_one + consumed_more);
            }
            // Path B (backtrack): The `+` is satisfied, match the rest of the pattern.
            if let Some(consumed_rest) = match_pattern_at_start(pattern_after_quantifier, text_after_one) {
                return Some(consumed_one + consumed_rest);
            }
        }
        return None;
    }

    // No quantifier: Match one unit, then match the rest of the pattern.
    if let Some(consumed_unit) = match_unit(unit_pattern, text) {
        if let Some(consumed_rest) = match_pattern_at_start(rest_of_pattern, &text[consumed_unit..]) {
            return Some(consumed_unit + consumed_rest);
        }
    }

    None
}

/// Matches a single logical unit of a pattern (e.g., `\d`, `[abc]`, `(a|b)`).
/// Returns `Some(consumed_len)` on success.
fn match_unit(pattern: &str, text: &str) -> Option<usize> {
    if pattern.starts_with('(') {
        let inner = &pattern[1..pattern.len() - 1];
        let alternatives = split_top_level(inner, '|');
        for alt in alternatives {
            if let Some(consumed) = match_pattern_at_start(alt, text) {
                return Some(consumed);
            }
        }
        return None;
    }

    if text.is_empty() { return None; }
    let text_char = text.chars().next().unwrap();

    let matches = match pattern.chars().next().unwrap() {
        '.' => true,
        '\\' => {
            let escaped = pattern.chars().nth(1).unwrap_or('\0');
            match escaped {
                'd' => text_char.is_ascii_digit(),
                'w' => text_char.is_alphanumeric() || text_char == '_',
                _ => false,
            }
        }
        '[' => {
            let inner = &pattern[1..pattern.len() - 1];
            if let Some(negated) = inner.strip_prefix('^') {
                !negated.contains(text_char)
            } else {
                inner.contains(text_char)
            }
        }
        literal => literal == text_char,
    };

    if matches { Some(text_char.len_utf8()) } else { None }
}

/// Parses the pattern and returns the byte length of the first logical unit and the rest of the pattern.
fn get_first_unit_len(pattern: &str) -> Option<(usize, &str)> {
    if pattern.is_empty() { return None; }
    let first_char = pattern.chars().next().unwrap();
    let len = match first_char {
        '(' => find_closing_paren(pattern).map(|i| i + 1),
        '\\' => Some(2),
        '[' => pattern.find(']').map(|i| i + 1),
        _ => Some(first_char.len_utf8()),
    };
    len.map(|l| (l, &pattern[l..]))
}

/// Finds the index of the matching closing parenthesis.
fn find_closing_paren(pattern: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in pattern.char_indices().skip(1) {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 { return Some(i); }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Splits a string by a delimiter, respecting parenthesis nesting.
fn split_top_level<'a>(text: &'a str, delimiter: char) -> Vec<&'a str> {
    let mut splits = Vec::new();
    let mut depth = 0;
    let mut last_split = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if c == delimiter && depth == 0 => {
                splits.push(&text[last_split..i]);
                last_split = i + c.len_utf8();
            }
            _ => {}
        }
    }
    splits.push(&text[last_split..]);
    splits
}

/// Public entry point for the matching logic.
#[instrument(skip(input_line), fields(pattern = %pattern))]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    let trimmed_line = input_line.trim_end();
    
    if let Some(pat) = pattern.strip_prefix('^') {
        if let Some(end_pat) = pat.strip_suffix('$') {
            return Ok(match_pattern_at_start(end_pat, trimmed_line) == Some(trimmed_line.len()));
        }
        return Ok(match_pattern_at_start(pat, trimmed_line).is_some());
    }

    let mut text_slice = trimmed_line;
    loop {
        if match_pattern_at_start(pattern, text_slice).is_some() {
            return Ok(true);
        }
        if text_slice.is_empty() { break; }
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