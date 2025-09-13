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

/// Matches a pattern against a single line of input.
///
/// This function supports:
/// - Positive character groups, e.g., "[abc]"
/// - Negative character groups, e.g., "[^abc]"
/// - Alternation groups, e.g., "(cat|dog)"
/// - The digit character class "\\d" (0-9)
/// - The word character class "\\w" (a-z, A-Z, 0-9, and _)
/// - A simple "ends with" pattern using ".*", e.g., ".*er"
/// - Single literal characters, e.g., "a"
#[instrument(skip(input_line), fields(pattern = %pattern))]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    if pattern.starts_with('[') && pattern.ends_with(']') {
        info!("Pattern is a character group.");
        // Extract the inner content of the brackets, e.g., "abc" or "^abc"
        let inner = &pattern[1..pattern.len() - 1];

        if let Some(negated_chars) = inner.strip_prefix('^') {
            // Handle negative character group: [^abc]
            // Matches if any character in the input is NOT in the specified set.
            info!("Negative character group, matching any char NOT in '{}'", negated_chars);
            Ok(input_line.chars().any(|c| !negated_chars.contains(c)))
        } else {
            // Handle positive character group: [abc]
            // Matches if any character in the input IS in the specified set.
            let positive_chars = inner;
            info!("Positive character group, matching any char in '{}'", positive_chars);
            Ok(input_line.chars().any(|c| positive_chars.contains(c)))
        }
    } else if pattern.starts_with('(') && pattern.ends_with(')') {
        info!("Pattern is an alternation group, checking alternatives.");
        let inner_pattern = &pattern[1..pattern.len() - 1];
        let is_match = inner_pattern.split('|').any(|alt| input_line.contains(alt));
        Ok(is_match)
    } else if pattern == "\\d" {
        info!("Pattern is '\\d', checking for any digit.");
        Ok(input_line.chars().any(|c| c.is_ascii_digit()))
    } else if pattern == "\\w" {
        info!("Pattern is '\\w', checking for any word character.");
        Ok(input_line.chars().any(|c| c.is_alphanumeric() || c == '_'))
    } else if let Some(suffix) = pattern.strip_prefix(".*") {
        info!("Pattern is '.*suffix', checking if line ends with suffix.");
        Ok(input_line.trim_end().ends_with(suffix))
    } else if pattern.chars().count() == 1 {
        info!("Pattern is a single character, checking for containment.");
        Ok(input_line.contains(pattern))
    } else {
        bail!(
            "Unhandled pattern: '{}'.",
            pattern
        )
    }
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