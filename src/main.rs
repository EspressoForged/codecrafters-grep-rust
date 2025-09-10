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
/// - Single literal characters (e.g., "a")
/// - The digit character class "\\d" (matches any digit)
#[instrument]
fn match_pattern(input_line: &str, pattern: &str) -> Result<bool> {
    info!("Attempting to match pattern");
    if pattern == "\\d" {
        // The `any` iterator method efficiently checks if any character meets the condition.
        // `char::is_ascii_digit` is a straightforward way to check for '0'-'9'.
        info!("Pattern is '\\d', checking for any digit.");
        let found_match = input_line.chars().any(|c| c.is_ascii_digit());
        Ok(found_match)
    } else if pattern.chars().count() == 1 {
        info!("Pattern is a single character, checking for containment.");
        Ok(input_line.contains(pattern))
    } else {
        // Updated the error message to reflect the currently supported patterns.
        bail!(
            "Unhandled pattern: '{}'. Only single characters and '\\d' are supported.",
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