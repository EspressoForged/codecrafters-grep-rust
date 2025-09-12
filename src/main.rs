use anyhow::{bail, Context, Result};
use clap::Parser;
use std::io;
use std::process;
use tracing::{info, instrument, Level};
use tracing_subscriber;

/// A grep-like command tool to search for patterns in input.
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    /// The pattern to search for
    #[arg(short = 'E', long = "pattern", help = "The pattern to search for")]
    pattern: String,
}

/// Matches a pattern against a single line of input.
///
/// This function supports:
/// - Alternation groups, e.g., "(cat|dog)"
/// - The digit character class "\\d"
/// - A simple "ends with" pattern using ".*", e.g., ".*er"
/// - Single literal characters, e.g., "a"
#[instrument(skip(input_line), fields(pattern = %pattern))]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    // Check for alternation pattern first due to its specific syntax.
    if pattern.starts_with('(') && pattern.ends_with(')') {
        info!("Pattern is an alternation group, checking alternatives.");
        // Strip the outer parentheses. e.g., "(cat|dog)" -> "cat|dog"
        let inner_pattern = &pattern[1..pattern.len() - 1];
        // Split the inner string by '|' and check if any alternative is contained in the input line.
        let is_match = inner_pattern.split('|').any(|alt| input_line.contains(alt));
        Ok(is_match)
    } else if pattern == "\\d" {
        info!("Pattern is '\\d', checking for any digit.");
        Ok(input_line.chars().any(|c| c.is_ascii_digit()))
    } else if pattern == "\\w" {
        info!("Pattern is '\\w', checking for any word character.");
        // `is_alphanumeric` covers a-z, A-Z, and 0-9. We also explicitly check for underscore.
        let is_match = input_line.chars().any(|c| c.is_alphanumeric() || c == '_');
        Ok(is_match)
    } else if let Some(suffix) = pattern.strip_prefix(".*") {
        info!("Pattern is '.*suffix', checking if line ends with suffix.");
        // Use trim_end to handle potential trailing newline characters.
        Ok(input_line.trim_end().ends_with(suffix))
    } else if pattern.chars().count() == 1 {
        info!("Pattern is a single character, checking for containment.");
        Ok(input_line.contains(pattern))
    } else {
        bail!(
            "Unhandled pattern: '{}'. Only single chars, '\\d', '\\w', '.*suffix', and '(alt1|alt2)' are supported.",
            pattern
        )
    }
}

/// Main entry point for the command-line tool.
///
/// Initializes logging, parses command-line arguments, reads from stdin,
/// and attempts to match the provided pattern. The program exits with status 0
/// on a successful match and 1 otherwise.
fn main() -> Result<()> {
    // Initialize the tracing subscriber for structured logging.
    tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .with_writer(io::stderr)
        .init();

    // Parse command-line arguments using clap.
    let args = Cli::parse();
    info!(pattern = %args.pattern, "Parsed command-line arguments");

    let mut input_line = String::new();

    // Read a line from standard input.
    io::stdin()
        .read_line(&mut input_line)
        .context("Failed to read line from standard input")?;

    info!(input = %input_line.trim(), "Read line from stdin");

    // Call the matching logic and handle the result.
    if match_pattern(&input_line, &args.pattern)? {
        info!("Pattern matched successfully.");
        process::exit(0);
    } else {
        info!("Pattern did not match.");
        process::exit(1);
    }
}