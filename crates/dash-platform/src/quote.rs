//! One Windows command line from separate arguments, by the rules of Microsoft's C runtime.
//! Kept apart from the Windows code so that its tests run everywhere.

pub fn command_line<'a>(args: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for arg in args {
        if !out.is_empty() {
            out.push(' ');
        }
        quote(arg, &mut out);
    }
    out
}

fn quote(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes count double only before a quote, and the quote needs one more.
                out.extend(std::iter::repeat_n('\\', backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', backslashes));
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::command_line;

    #[test]
    fn quoting_follows_the_runtime() {
        let cases = [
            (r"C:\a\b.exe", r"C:\a\b.exe"),
            (r"C:\my dir\", r#""C:\my dir\\""#),
            (r#"{"a": 1}"#, r#""{\"a\": 1}""#),
            (r#"x\"y"#, r#""x\\\"y""#),
            ("", r#""""#),
        ];
        for (arg, line) in cases {
            assert_eq!(command_line([arg]), line);
        }
        assert_eq!(command_line(["a", "b c", "-1"]), "a \"b c\" -1");
    }
}
