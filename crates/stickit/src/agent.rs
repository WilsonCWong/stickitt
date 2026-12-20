//! Edits from AI agents (`stickit mcp`). The running app applies them to the open note, as if
//! typed; `stickit mcp` applies them to the database itself when the app isn't running.

/// The note's text after an edit: `set` replaces it, `append` adds to the end on a new line,
/// `replace` swaps one exact occurrence of `a` for `b`.
pub fn apply(body: &str, op: &str, a: &str, b: &str) -> Result<String, String> {
    match op {
        "set" => Ok(a.to_string()),
        "append" => {
            let mut out = body.trim_end_matches('\n').to_string();
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(a);
            Ok(out)
        }
        "replace" => {
            if a.is_empty() {
                return Err("The text to find is empty.".into());
            }
            match body.matches(a).count() {
                0 => Err("That text is not in the note. Read the note first and copy the text exactly.".into()),
                1 => Ok(body.replacen(a, b, 1)),
                n => Err(format!("That text occurs {n} times in the note; include more of it so it is unique.")),
            }
        }
        _ => Err(format!("Unknown edit: {op}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits() {
        assert_eq!(apply("old", "set", "new", "").unwrap(), "new");
        assert_eq!(apply("# A\n- one\n\n", "append", "- two", "").unwrap(), "# A\n- one\n- two");
        assert_eq!(apply("", "append", "- two", "").unwrap(), "- two");
        assert_eq!(
            apply("- [ ] milk\n- [ ] eggs", "replace", "- [ ] milk", "- [x] milk").unwrap(),
            "- [x] milk\n- [ ] eggs"
        );
        assert!(apply("a a", "replace", "a", "b").unwrap_err().contains("2 times"));
        assert!(apply("abc", "replace", "z", "b").is_err());
        assert!(apply("abc", "replace", "", "b").is_err());
        assert!(apply("abc", "delete", "", "").is_err());
    }
}
