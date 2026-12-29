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

#[test]
fn redact_ends_a_bare_value_at_the_next_secret_assignment() {
    // A bare value stops before a later secret name whose value is quoted, so that value is hidden too.
    let cases = [
        (
            r#"sed -i 's/PASSWORD=.*/PASSWORD="n3w!pass"/' cfg"#,
            r#"sed -i 's/PASSWORD=[redacted]PASSWORD="[redacted]"/' cfg"#,
        ),
        (
            r#"{"cmd":"sed -i 's/PASSWORD=.*/PASSWORD=\"n3w!pass\"/' cfg"}"#,
            r#"{"cmd":"sed -i 's/PASSWORD=[redacted]PASSWORD=\"[redacted]\"/' cfg"}"#,
        ),
        (r#"TOKEN=abc1;PASSWORD="a b 1" go"#, r#"TOKEN=[redacted]PASSWORD="[redacted]" go"#),
        ("--token abc1,API_KEY='k 3y'", "--token [redacted],API_KEY='[redacted]'"),
        (r#"--token=a/--password="n3w!" x"#, r#"--token=[redacted]--password="[redacted]" x"#),
        (r#"--password=.*/--password=\"n3w!\"/"#, r#"--password=[redacted]--password=\"[redacted]\"/"#),
        // The JSON `\n` before the name stays whole.
        (
            r#"{"e":"TOKEN=abc123\nDB_PASSWORD=\"p@ss w0rd\"\n"}"#,
            r#"{"e":"TOKEN=[redacted]\nDB_PASSWORD=\"[redacted]\"\n"}"#,
        ),
        (r#"--token=abc1\n--password=\"a b\" "#, r#"--token=[redacted]\n--password=\"[redacted]\" "#),
        // A quoted value without its closing quote reads as a bare one.
        (r#"TOKEN="abc;PASSWORD="x1" go"#, r#"TOKEN="[redacted]PASSWORD="[redacted]" go"#),
        // The `\` of a JSON `\"` stays when a quoted value has no close.
        (r#"{"a":"PASSWORD='ab1\"x"}"#, r#"{"a":"PASSWORD='[redacted]\"x"}"#),
        // A JSON-escaped value may start with JSON punctuation.
        (r#"TOKEN=a1/PASSWORD=\"]Zx9!kQ\""#, r#"TOKEN=[redacted]PASSWORD=\"[redacted]\""#),
        // The value before the name may be empty: the name is then no hit of its own.
        (r#"export TOKEN=PASSWORD="x y 1""#, r#"export TOKEN=PASSWORD="[redacted]""#),
        (r"TOKEN=t1;API_KEY='PASSWORD=\'x9!pw", r"TOKEN=[redacted]API_KEY='PASSWORD=\'[redacted]"),
        // A later value with no close stops before a flag glued to it, as a bare one does.
        (
            r#"{"cmd":"TOKEN=t1,PASSWORD=\"x1;--token s3cr3t9\";"}"#,
            r#"{"cmd":"TOKEN=[redacted]PASSWORD=\"[redacted]--token [redacted]\";"}"#,
        ),
        ("TOKEN=t0k3n;PASSWORD='x1;--token s3cr3t9", "TOKEN=[redacted]PASSWORD='[redacted]--token [redacted]"),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_reads_on_over_a_name_with_no_quoted_value() {
    let cases = [
        // A bare value after the name is hidden with the value before it.
        ("TOKEN=abc1;PASSWORD=x9!", "TOKEN=[redacted]"),
        // A `"` before `,` `:` `}` `]` or the end closes the JSON string: nothing follows the name.
        (r#"{"a":"TOKEN=a1/PASSWORD=","b":1}"#, r#"{"a":"TOKEN=[redacted]","b":1}"#),
        (r#"{"TOKEN=a1/PASSWORD=":1}"#, r#"{"TOKEN=[redacted]":1}"#),
        (r#"["TOKEN=a1/PASSWORD="]"#, r#"["TOKEN=[redacted]"]"#),
        (r#"{"a":"PASSWORD=x1;TOKEN="}"#, r#"{"a":"PASSWORD=[redacted]"}"#),
        (r#"PASSWORD=x1;TOKEN=""#, r#"PASSWORD=[redacted]""#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_ends_a_bare_value_before_a_flag_or_bearer_token_glued_to_it() {
    // The loop reads the flag or `Bearer` on its own, so the value after the space is hidden too.
    let cases = [
        ("PASSWORD=x1;--token s3cr3t9", "PASSWORD=[redacted]--token [redacted]"),
        (r#"PASSWORD="x1;--token s3cr3t9"#, r#"PASSWORD="[redacted]--token [redacted]"#),
        ("API_KEY=a1,Bearer abcdefghij0123456789", "API_KEY=[redacted]Bearer [redacted]"),
        (r#"{"m":"PASSWORD=x1\n--token s3cr3t9"}"#, r#"{"m":"PASSWORD=[redacted]\n--token [redacted]"}"#),
        ("TOKEN=--password s3cr3t1", "TOKEN=--password [redacted]"),
        // A `"` before `,` `:` `}` `]` or the end closes the JSON string: no value follows the flag.
        (r#"{"a":"PASSWORD=x1;--token ","b":1}"#, r#"{"a":"PASSWORD=[redacted] ","b":1}"#),
        // So a name inside the flag's value shows a value that starts that way: reading it breaks valid JSON.
        (r#"TOKEN=a1;--token API_KEY="]Zx9!kQ" go"#, r#"TOKEN=[redacted]--token [redacted]"]Zx9!kQ" go"#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_reads_a_key_right_after_a_json_escape() {
    let cases = [
        (r#"{"m":"line\nsk-ant-api03-AbCdEf0123456789xyz"}"#, r#"{"m":"line\n[redacted]"}"#),
        (r#"{"m":"see\tghp_abcdefghijklmnopqrstuvwxyz0123456789"}"#, r#"{"m":"see\t[redacted]"}"#),
        (
            r#"{"m":"t\neyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"}"#,
            r#"{"m":"t\n[redacted]"}"#,
        ),
        (r#"{"h":"Accept: */*\r\nBearer abcdefghij0123456789"}"#, r#"{"h":"Accept: */*\r\nBearer [redacted]"}"#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_hides_a_value_that_starts_inside_a_token() {
    // Read on its own, the loop hides that value; a token that takes its name hides it too.
    let cases = [
        ("Authorization: Bearer abc.def-1234567890/TOKEN=x1,y2", "Authorization: Bearer [redacted]"),
        ("Authorization: Bearer abcdefghij0123456789/--password s3cr3t9", "Authorization: Bearer [redacted]"),
        // A quoted value keeps its closing quote, as `assignment` keeps it.
        (r#"Bearer abcdefghij0123456789/TOKEN="x y 1" go"#, r#"Bearer [redacted]" go"#),
        (
            "Authorization: Bearer abcdefghij0123456789.Bearer klmnopqrst0123456789/TOKEN=x1,y2",
            "Authorization: Bearer [redacted]",
        ),
        // A `"` that closes a JSON string opens no value.
        (r#"{"Bearer abcdefghij0123456789TOKEN=":{"b":""}}"#, r#"{"Bearer [redacted]":{"b":""}}"#),
        // The last name holds no secret: the one before it still reads on.
        ("Bearer abcdefghij0123456789/TOKEN=a1/TOKEN=$HOME;x9", "Bearer [redacted]"),
        // A flag leaves out the `;` at its end; the name before it does not.
        ("Bearer abcdefghij0123456789/TOKEN=a1/--token=b2;", "Bearer [redacted]"),
        // A JSON-escaped quoted value runs on past the quote that ended the hit.
        (r#"PASSWORD='a/TOKEN=\"x' y\" go"#, r#"PASSWORD='[redacted]\" go"#),
    ];
    for (input, want) in cases {
        assert_eq!(redact(input), want, "{input}");
    }
}

#[test]
fn redact_hides_a_long_token_up_to_its_last_inner_value() {
    // The token and each value in it stop at their length caps: the last value in it runs furthest,
    // and the values in that one run on again.
    let text = format!("Bearer {}", "TOKEN=b1/a".repeat(1000));
    assert_eq!(redact(&text), "Bearer [redacted]");
}

#[test]
fn redact_hides_a_key_cut_by_the_length_cap() {
    // The value stops at its length cap inside the key; read on its own, the key is hidden whole.
    let text = format!("TOKEN={}sk-{}", "a/".repeat(2045), "b1".repeat(20));
    assert_eq!(redact(&text), "TOKEN=[redacted]");
    let text = format!("TOKEN={}eyJabcdefghi.ijklmnop.qrstuvwx", "a/".repeat(2042));
    assert_eq!(redact(&text), "TOKEN=[redacted]");
}
