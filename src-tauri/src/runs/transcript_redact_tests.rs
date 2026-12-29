//! `redact` on quoted values that hold spaces and on values that end in an escaped quote.

use super::redact;

#[test]
fn redact_reads_a_quoted_value_to_its_closing_quote() {
    let cases = [
        (r#"PASSWORD="correct horse 42""#, r#"PASSWORD="[redacted]""#),
        (r#"PASSWORD="correct horse 42" && go"#, r#"PASSWORD="[redacted]" && go"#),
        ("PASSWORD='a b c'", "PASSWORD='[redacted]'"),
        (r#"--token "abc 123XYZ""#, r#"--token "[redacted]""#),
        (r#"{"cmd":"export DB_PASSWORD=\"my pass 1\""}"#, r#"{"cmd":"export DB_PASSWORD=\"[redacted]\""}"#),
        // The close may be followed by a JSON escape such as `\n`.
        (r#"{"m":"PASSWORD=\"a b 1\"\nnext"}"#, r#"{"m":"PASSWORD=\"[redacted]\"\nnext"}"#),
        (r"API_KEY=\'a b 1\'", r"API_KEY=\'[redacted]\'"),
        (r#"TOKEN=\"abc1\""#, r#"TOKEN=\"[redacted]\""#),
        // The other quote kind inside the value does not end it.
        (r#"PASSWORD="abc'def""#, r#"PASSWORD="[redacted]""#),
        // A quote after an odd run of `\` is escaped, so it does not close the value.
        (r#"PASSWORD="ab\" c 1""#, r#"PASSWORD="[redacted]""#),
        (r#"--token "abc123XYZ""#, r#"--token "[redacted]""#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_does_not_take_the_next_values_opening_quote_as_a_close() {
    // A quote followed by more of a word opens the next value: the secret after it stays hidden.
    let cases = [
        (
            r#"grep "PASSWORD=" config && export DB_PASSWORD="hunter2!x""#,
            r#"grep "PASSWORD=" config && export DB_PASSWORD="[redacted]""#,
        ),
        ("grep 'TOKEN=' app.conf; TOKEN='s3cr3t!9' ./run", "grep 'TOKEN=' app.conf; TOKEN='[redacted]' ./run"),
        (
            r#"{"cmd":"grep \"API_KEY=\" app.conf && export API_KEY=\"Zx9!kq77\""}"#,
            r#"{"cmd":"grep \"API_KEY=\" app.conf && export API_KEY=\"[redacted]\""}"#,
        ),
        (r#"--token " --password "hunter2!""#, r#"--token " --password "[redacted]""#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_hides_a_quoted_value_that_starts_with_json_punctuation() {
    let cases = [
        (r#"PASSWORD="}abc123""#, r#"PASSWORD="[redacted]""#),
        (r#"--password "]Zx9!kQ""#, r#"--password "[redacted]""#),
        (r#"TOKEN=\"}abc123\""#, r#"TOKEN=\"[redacted]\""#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_keeps_a_quoted_value_that_holds_no_secret() {
    for text in [
        r#"TOKEN="$GH_TOKEN""#,
        r#"MAX_TOKENS="4096""#,
        r#"TOKEN=\"abc\""#,
        // No closing quote: the value is the first word, letters only.
        r#"PASSWORD="abc def"#,
        // A real newline ends the search for the closing quote.
        "PASSWORD=\"ab\ncd 1\"",
        // A bare `"` ends the JSON string, so the value does not run into the next field.
        r#"{"a":"PASSWORD='abc","b":"don't 1"}"#,
        r#"{"a":"PASSWORD=\"abc","b":"x \"y 1\""}"#,
        // `\\` is an escaped backslash, so the `"` after it ends the JSON string; it is no close.
        r#"{"a":"--token \" abc\\"}"#,
    ] {
        assert_eq!(redact(text), text);
    }
}

#[test]
fn redact_keeps_the_backslash_of_an_escaped_closing_quote() {
    let cases = [
        (r#"[\"--api-key=abc123XYZ\"]"#, r#"[\"--api-key=[redacted]\"]"#),
        (r#"[\"API_KEY=abc123\"]"#, r#"[\"API_KEY=[redacted]\"]"#),
        // An even run of `\` is escaped backslashes: it stays in the value.
        (r#"{"env":"API_KEY_FILE=C:\\keys\\"}"#, r#"{"env":"API_KEY_FILE=[redacted]"}"#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_keeps_a_quoted_value_of_only_json_punctuation() {
    // After `NAME="` (or `\"`), a "value" of only `,` `}` `]` and spaces is where the JSON string
    // ended and the next field starts: nothing to hide.
    for text in [
        r#"{"msg":"set TOKEN=","n":1}"#,
        r#"{"msg":"set TOKEN="}"#,
        r#"["set TOKEN="]"#,
        r#"say TOKEN=""#,
        r#"{"a":"TOKEN=" , "b":1}"#,
        r#"{\"msg\":\"set TOKEN=\",\"n\":1}"#,
        r#"["--token ", ""]"#,
        r#"["set TOKEN=", ""]"#,
    ] {
        assert_eq!(redact(text), text);
    }
}
