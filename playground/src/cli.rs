// CLI interface for the adze playground

use crate::{PlaygroundSession, TestCase};
use anyhow::Result;
use colored::*;
use std::io::{self, Write};

/// Run interactive CLI session
pub fn run_interactive(mut session: PlaygroundSession) -> Result<()> {
    session.initialize()?;
    println!("{}", "Adze · Arithmetic playground".bright_green().bold());
    println!(
        "{}",
        "Try 'parse 1 + 2 * 3'. Type 'help' for commands or 'quit' to exit.".dimmed()
    );
    println!();

    loop {
        print!("{} ", ">".bright_blue());
        io::stdout().flush()?;

        let mut input = String::new();
        if io::stdin().read_line(&mut input)? == 0 {
            break;
        }
        let input = input.trim_end_matches(['\r', '\n']).trim_start();

        match input {
            "quit" | "exit" => break,
            "help" => print_help(),
            cmd if cmd.starts_with("parse ") => {
                let code = &cmd[6..];
                handle_parse(&session, code)?;
            }
            cmd if cmd.starts_with("test ") => {
                let parts: Vec<&str> = cmd[5..].splitn(2, ' ').collect();
                if parts.len() == 2 {
                    handle_test(&mut session, parts[0], parts[1])?;
                } else {
                    println!("{}", "Usage: test <name> <input>".red());
                }
            }
            "run" => {
                if let Err(error) = session.check_tests(false) {
                    println!("{error}");
                }
            }
            "analyze" | "stats" => println!(
                "Grammar analysis is unavailable here. Use `adze check <grammar.rs>` for your own grammar."
            ),
            cmd if cmd.starts_with("load ") => {
                let path = &cmd[5..];
                handle_load(&mut session, path.trim())?;
            }
            cmd if cmd.starts_with("save ") => {
                let path = &cmd[5..];
                handle_save(&session, path.trim())?;
            }
            "" => continue,
            _ => println!("{} {}", "Unknown command:".red(), input),
        }
    }

    println!("{}", "Goodbye!".green());
    Ok(())
}

fn print_help() {
    println!("{}", "Commands".bright_yellow());
    for (command, detail) in [
        (
            "parse <expression>",
            "Show syntax and the extracted Rust value",
        ),
        (
            "test <name> <expression>",
            "Save a test expecting a valid expression",
        ),
        ("run", "Check all saved tests"),
        ("load <file>", "Replace tests with a JSON array or session"),
        ("save <file>", "Write this session as JSON"),
        ("help", "Show this help"),
        ("quit", "Exit the playground"),
    ] {
        println!("{:<26} {detail}", command.bright_cyan());
    }
}

fn handle_parse(session: &PlaygroundSession, code: &str) -> Result<()> {
    println!("{}", "Parsing...".dimmed());

    match session.parse(code) {
        Ok(result) => {
            if result.success {
                println!("{} {}", "✓".green(), "Parse successful".green());
                if let Some(tree) = result.tree {
                    println!("Tree  {tree}");
                }
                if let Some(typed) = result.inspection.and_then(|view| view.typed) {
                    println!("Rust value  {typed}");
                }
                if let Some(time) = result.timing.total_ms {
                    println!("Total time  {time:.2} ms");
                }
            } else {
                let message = if result
                    .inspection
                    .is_some_and(|view| view.outcome == "complete")
                {
                    "Syntax complete, but value extraction failed"
                } else {
                    "Syntax error"
                };
                println!("{} {}", "✗".red(), message.red());
                for error in result.errors {
                    println!(
                        "  {} at line {}, byte {} (bytes {}..{})  {}",
                        "Error".red(),
                        error.line,
                        error.column,
                        error.offset,
                        error.offset + error.length,
                        error.message
                    );
                }
            }
        }
        Err(e) => {
            println!("{} {}", "Error:".red(), e);
        }
    }

    Ok(())
}

fn handle_test(session: &mut PlaygroundSession, name: &str, input: &str) -> Result<()> {
    if let Err(error) = session.try_add_test_case(TestCase {
        name: name.to_string(),
        input: input.to_string(),
        expected_tree: None,
        should_pass: true,
        tags: vec![],
    }) {
        println!("{error}");
        return Ok(());
    }

    println!("{} Test '{}' added", "✓".green(), name);
    Ok(())
}

fn handle_load(session: &mut PlaygroundSession, path: &str) -> Result<()> {
    match std::fs::read_to_string(path) {
        Ok(data) => match session.import(&data) {
            Ok(_) => println!("{} Loaded from {}", "✓".green(), path),
            Err(e) => println!("{} Failed to load  {e:#}", "✗".red()),
        },
        Err(e) => println!("{} Cannot read file: {}", "✗".red(), e),
    }
    Ok(())
}

fn handle_save(session: &PlaygroundSession, path: &str) -> Result<()> {
    match session.export() {
        Ok(data) => match std::fs::write(path, data) {
            Ok(_) => println!("{} Saved to {}", "✓".green(), path),
            Err(e) => println!("{} Cannot write file: {}", "✗".red(), e),
        },
        Err(e) => println!("{} Failed to export: {}", "✗".red(), e),
    }
    Ok(())
}
