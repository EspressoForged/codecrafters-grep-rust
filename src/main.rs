// src/main.rs
use anyhow::{Context, Result};
use clap::Parser;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::PathBuf;

/// A custom implementation of a grep-like tool with a basic regex engine.
///
/// This implementation intentionally avoids using external regex crates
/// to fulfill the requirement of implementing pattern matching from scratch.
#[derive(Parser)]
#[command(name = "rust-grep")]
#[command(about = "A grep-like tool with a custom regex engine")]
struct Args {
    /// The pattern to search for
    #[arg(short = 'E', required = true)]
    pattern: String,

    /// Recursively search directories
    #[arg(short = 'r', long = "recursive")]
    recursive: bool,

    /// Paths to files or directories to search
    paths: Vec<PathBuf>,
}

// Define character sets as constants
const DIGITS: &str = "0123456789";
const WORD_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_";

type Captures = Vec<Option<String>>;
type MatchResult = HashSet<(String, Captures)>;

/// A simple regex engine that supports a subset of regex features.
#[derive(Debug)]
struct RegexEngine {
    pattern: String,
    num_groups: usize,
    group_map: HashMap<usize, usize>,
}

impl RegexEngine {
    /// Creates a new regex engine with the given pattern
    fn new(pattern: String) -> Self {
        let (num_groups, group_map) = Self::preprocess_pattern(&pattern);
        Self {
            pattern,
            num_groups,
            group_map,
        }
    }

    /// Scans the pattern to count capturing groups and map their start indices
    fn preprocess_pattern(pattern: &str) -> (usize, HashMap<usize, usize>) {
        let mut group_map = HashMap::new();
        let mut group_counter = 1;
        let mut i = 0;
        let chars: Vec<char> = pattern.chars().collect();

        while i < chars.len() {
            if chars[i] == '(' {
                group_map.insert(i, group_counter);
                group_counter += 1;
            } else if chars[i] == '[' {
                // Skip character sets to avoid misinterpreting brackets
                if let Some(end_pos) = pattern[i..].find(']') {
                    i += end_pos;
                }
            }
            i += 1;
        }

        (group_counter - 1, group_map)
    }

    /// Finds the matching closing parenthesis for an opening parenthesis
    fn find_matching_paren(s: &str, start_index: usize) -> Option<usize> {
        let chars: Vec<char> = s.chars().collect();
        if start_index >= chars.len() || chars[start_index] != '(' {
            return None;
        }

        let mut depth = 1;
        for i in (start_index + 1)..chars.len() {
            match chars[i] {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Splits a pattern by the top-level alternation operator '|'
    fn split_alternation(pattern: &str) -> Vec<String> {
        let mut parts = Vec::new();
        let mut depth = 0;
        let mut last_split = 0;
        let chars: Vec<char> = pattern.chars().collect();

        for (i, &ch) in chars.iter().enumerate() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                '|' if depth == 0 => {
                    parts.push(chars[last_split..i].iter().collect());
                    last_split = i + 1;
                }
                _ => {}
            }
        }
        parts.push(chars[last_split..].iter().collect());
        parts
    }

    /// The core stateful matching engine
    fn match_recursive(
        &self,
        pattern: &str,
        text: &str,
        captures: Captures,
        pattern_offset: usize,
    ) -> MatchResult {
        if pattern.is_empty() {
            let mut result = HashSet::new();
            result.insert((text.to_string(), captures));
            return result;
        }

        // Handle alternation
        let parts = Self::split_alternation(pattern);
        if parts.len() > 1 {
            let mut all_suffixes = HashSet::new();
            let mut part_start = 0;
            for part in &parts {
                let suffixes = self.match_recursive(
                    part,
                    text,
                    captures.clone(),
                    pattern_offset + part_start,
                );
                all_suffixes.extend(suffixes);
                part_start += part.len() + 1; // +1 for the '|'
            }
            return all_suffixes;
        }

        if pattern == "$" {
            let mut result = HashSet::new();
            if text.is_empty() {
                result.insert((text.to_string(), captures));
            }
            return result;
        }

        // Tokenize the start of the pattern
        let token_start_index = pattern_offset;
        let token_len = if pattern.starts_with('(') {
            if let Some(end_paren) = Self::find_matching_paren(pattern, 0) {
                end_paren + 1
            } else {
                1
            }
        } else if pattern.starts_with('\\') && pattern.len() > 1 {
            2
        } else if pattern.starts_with('[') {
            if let Some(end_pos) = pattern.find(']') {
                end_pos + 1
            } else {
                1
            }
        } else {
            1
        };

        let token = &pattern[..token_len];
        let chars_after_token: Vec<char> = pattern[token_len..].chars().collect();

        // Handle quantifiers
        let (quantifier, rest_of_pattern, rest_offset) = if !chars_after_token.is_empty()
            && (chars_after_token[0] == '?' || chars_after_token[0] == '+')
        {
            let q = chars_after_token[0];
            let rest: String = chars_after_token[1..].iter().collect();
            (Some(q), rest, pattern_offset + token_len + 1)
        } else {
            let rest: String = chars_after_token.iter().collect();
            (None, rest, pattern_offset + token_len)
        };

        match quantifier {
            Some('?') => {
                let one_match = self.match_token(token, text, captures.clone(), token_start_index);
                let mut one_match_results = HashSet::new();
                for (s, c) in one_match {
                    one_match_results.extend(self.match_recursive(&rest_of_pattern, &s, c, rest_offset));
                }
                let zero_match_results = self.match_recursive(&rest_of_pattern, text, captures, rest_offset);
                one_match_results.extend(zero_match_results);
                one_match_results
            }
            Some('+') => {
                let mut results = HashSet::new();
                let initial_matches = self.match_token(token, text, captures, token_start_index);
                for (s, c) in initial_matches {
                    // Match the rest of the pattern after one or more token matches
                    results.extend(self.match_recursive(&rest_of_pattern, &s, c.clone(), rest_offset));
                    // Continue matching the same token greedily
                    results.extend(self.match_recursive(pattern, &s, c, pattern_offset));
                }
                results
            }
            _ => {
                let mut results = HashSet::new();
                for (s, c) in self.match_token(token, text, captures, token_start_index) {
                    results.extend(self.match_recursive(&rest_of_pattern, &s, c, rest_offset));
                }
                results
            }
        }
    }

    /// Matches a single, non-quantified token
    fn match_token(
        &self,
        token: &str,
        text: &str,
        captures: Captures,
        token_start_index: usize,
    ) -> MatchResult {
        if token.starts_with('(') {
            if let Some(&group_number) = self.group_map.get(&token_start_index) {
                let inner_pattern = &token[1..token.len()-1];
                // Recursively match the inner pattern
                let inner_results = self.match_recursive(
                    inner_pattern,
                    text,
                    captures.clone(),
                    token_start_index + 1,
                );
                let mut final_results = HashSet::new();
                for (suffix, intermediate_captures) in inner_results {
                    let captured_string = &text[..text.len() - suffix.len()];
                    let mut captures_list = intermediate_captures;
                    if group_number < captures_list.len() {
                        captures_list[group_number] = Some(captured_string.to_string());
                    }
                    final_results.insert((suffix, captures_list));
                }
                return final_results;
            }
        }

        if token.starts_with('\\') && token.len() > 1 {
            if let Some(group_char) = token.chars().nth(1) {
                if group_char.is_ascii_digit() {
                    let group_num = group_char.to_digit(10).unwrap() as usize;
                    if group_num < captures.len() {
                        if let Some(captured_text) = &captures[group_num] {
                            if text.starts_with(captured_text) {
                                let mut result = HashSet::new();
                                result.insert((text[captured_text.len()..].to_string(), captures));
                                return result;
                            }
                        }
                    }
                    return HashSet::new();
                }
            }
        }

        if text.is_empty() {
            return HashSet::new();
        }

        let chars: Vec<char> = text.chars().collect();
        let ch = chars[0];
        let suffix: String = chars[1..].iter().collect();

        let matches = match token {
            r"\d" => DIGITS.contains(ch),
            r"\w" => WORD_CHARS.contains(ch),
            "." => true,
            _ if token.starts_with("[^") && token.len() > 3 => {
                let char_set = &token[2..token.len()-1];
                !char_set.contains(ch)
            }
            _ if token.starts_with('[') && token.len() > 2 => {
                let char_set = &token[1..token.len()-1];
                char_set.contains(ch)
            }
            _ => token.chars().next() == Some(ch),
        };

        let mut result = HashSet::new();
        if matches {
            result.insert((suffix, captures));
        }
        result
    }

    /// Checks if the configured pattern matches the given line of text
    fn is_match(&self, line: &str) -> bool {
        let initial_captures = vec![None; self.num_groups + 1];

        if self.pattern.starts_with('^') {
            let results = self.match_recursive(&self.pattern[1..], line, initial_captures, 1);
            return !results.is_empty();
        }

        // If not anchored, try to match at every position in the line
        let chars: Vec<char> = line.chars().collect();
        for i in 0..=chars.len() {
            let suffix: String = chars[i..].iter().collect();
            if !self.match_recursive(&self.pattern, &suffix, initial_captures.clone(), 0).is_empty() {
                return true;
            }
        }
        false
    }
}

/// Yields lines of text from files, directories, or stdin
fn get_input_lines(args: &Args) -> Result<Vec<(String, String)>> {
    let mut lines = Vec::new();

    if args.recursive {
        if args.paths.is_empty() {
            anyhow::bail!("Error: -r/--recursive requires a directory path.");
        }
        let directory = &args.paths[0];
        for entry in walkdir::WalkDir::new(directory)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            match fs::File::open(entry.path()) {
                Ok(file) => {
                    let reader = BufReader::new(file);
                    for line in reader.lines() {
                        match line {
                            Ok(content) => {
                                lines.push((entry.path().display().to_string(), content));
                            }
                            Err(_) => continue, // Ignore lines that can't be read
                        }
                    }
                }
                Err(_) => continue, // Ignore files that can't be opened
            }
        }
    } else if !args.paths.is_empty() {
        for path in &args.paths {
            if !path.exists() {
                eprintln!("grep: {}: No such file or directory", path.display());
                continue;
            }
            if path.is_dir() {
                eprintln!("grep: {}: Is a directory", path.display());
                continue;
            }
            match fs::File::open(path) {
                Ok(file) => {
                    let reader = BufReader::new(file);
                    for line in reader.lines() {
                        match line {
                            Ok(content) => {
                                lines.push((path.display().to_string(), content));
                            }
                            Err(e) => {
                                eprintln!("grep: {}: {}", path.display(), e);
                                break;
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("grep: {}: {}", path.display(), e);
                }
            }
        }
    } else {
        // Read from standard input
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(content) => {
                    lines.push(("<stdin>".to_string(), content));
                }
                Err(e) => {
                    eprintln!("Error reading from stdin: {}", e);
                    break;
                }
            }
        }
    }

    Ok(lines)
}

fn main() -> Result<()> {
    let args = Args::parse();

    let engine = RegexEngine::new(args.pattern.clone());
    
    let lines = get_input_lines(&args)
        .with_context(|| "Failed to read input")?;

    let mut found_any_match = false;
    let print_prefix = args.paths.len() > 1 || args.recursive;

    for (source, line_content) in lines {
        if engine.is_match(&line_content) {
            found_any_match = true;
            if print_prefix && source != "<stdin>" {
                println!("{}:{}", source, line_content);
            } else {
                println!("{}", line_content);
            }
        }
    }

    std::process::exit(if found_any_match { 0 } else { 1 });
}