use super::{Lexer, Token, guess, highlight};
use Token::*;

/// The coloured parts of a text, each with its kind.
fn parts<'a>(lang: &str, code: &'a str) -> Vec<(&'a str, Token)> {
    highlight(code, &mut Lexer::new(lang).expect(lang))
        .into_iter()
        .map(|(range, token)| (&code[range], token))
        .collect()
}

#[test]
fn rust_names_strings_and_comments() {
    let code = "/// A map.\n#[derive(Debug)]\npub fn count<'a>(text: &'a str) -> HashMap<u8, usize> {\n    \
                let n = 0x1f + 1_000u32; // here\n    println!(\"{n} \\\" {}\", 'x');\n    for i in 0..9 { s.match_all(r#\"a\"b\"#) }\n}";
    assert_eq!(
        parts("rust", code),
        [
            ("/// A map.", Comment),
            ("#[derive(Debug)]", Comment),
            ("pub", Keyword),
            ("fn", Keyword),
            ("str", Type),
            ("HashMap", Type),
            ("u8", Type),
            ("usize", Type),
            ("let", Keyword),
            ("0x1f", Number),
            ("1_000u32", Number),
            ("// here", Comment),
            ("println", Function),
            ("\"{n} \\\" {}\"", Str),
            ("'x'", Str),
            ("for", Keyword),
            ("in", Keyword),
            ("0", Number),
            ("9", Number),
            ("match_all", Function),
            ("r#\"a\"b\"#", Str),
        ]
    );
}

#[test]
fn what_a_line_leaves_open_goes_on_in_the_next() {
    let code = "x = \"\"\"one\n# two\n\"\"\"  # three\ny = 1";
    assert_eq!(
        parts("py", code),
        [("\"\"\"one", Str), ("# two", Str), ("\"\"\"", Str), ("# three", Comment), ("1", Number)]
    );
    let code = "def f():\n    \"\"\"Says\n    what.\"\"\"\n    return 1";
    let says = [("def", Keyword), ("f", Function), ("\"\"\"Says", Comment), ("    what.\"\"\"", Comment)];
    assert_eq!(parts("py", code)[..4], says);
    assert_eq!(parts("c", "/* a\nint b */ int c;"), [("/* a", Comment), ("int b */", Comment), ("int", Type)]);
    let code = "`a ${f({b: `c`})}\n'd` + /x'y/g";
    let found = [("`a ${", Str), ("f", Function), ("`c`", Str), ("}", Str), ("'d`", Str), ("/x'y/g", Str)];
    assert_eq!(parts("js", code), found);
}

#[test]
fn a_text_that_grows_reads_as_the_whole_does() {
    let code = "fn main() {\n    let s = \"a\n b\"; /* c\n */ run();\n}\n";
    let mut lexer = Lexer::new("rs").unwrap();
    let (mut out, mut at) = (vec![], 0);
    for line in code.lines() {
        lexer.line(line, at, &mut out);
        at += line.len() + 1;
    }
    assert_eq!(out, highlight(code, &mut Lexer::new("rs").unwrap()));
}

#[test]
fn numbers_in_front_of_the_lines_are_no_code() {
    let code = "9\t/* a\r\n10\tb */ let c";
    let found = highlight(code, &mut Lexer::new("rs").unwrap().numbered());
    let found = found.into_iter().map(|(range, token)| (&code[range], token)).collect::<Vec<_>>();
    assert_eq!(found, [("9", Comment), ("/* a", Comment), ("10", Comment), ("b */", Comment), ("let", Keyword)]);
}

#[test]
fn an_apostrophe_opens_no_string() {
    assert_eq!(parts("jsx", "<p>it isn't</p> // it's"), [("// it's", Comment)]);
    assert!(parts("bash", "echo it's").iter().all(|(_, token)| *token != Str));
    assert_eq!(parts("sql", "select 'it''s' from T"), [("select", Keyword), ("'it''s'", Str), ("from", Keyword)]);
}

#[test]
fn keys_and_values() {
    assert_eq!(
        parts("json", r#"{"a": "b", "c": [1.5e3, true]}"#),
        [("\"a\"", Function), ("\"b\"", Str), ("\"c\"", Function), ("1.5e3", Number), ("true", Keyword)]
    );
    assert_eq!(
        parts("yaml", "name: x # y\n- run: \"z\"\n  url: http://a.b/#c"),
        [("name", Function), ("# y", Comment), ("run", Function), ("\"z\"", Str), ("url", Function)]
    );
    assert_eq!(
        parts("yaml", "on: ubuntu-24.04 # x\nat: 3e5f@4a\nn: 12"),
        [("on", Function), ("# x", Comment), ("at", Function), ("n", Function), ("12", Number)]
    );
    assert_eq!(parts("yaml", "a: ${{ b.c }}")[1], ("${{ b.c }}", Type));
    assert_eq!(parts("toml", "[a.b]\nkey = 'v'"), [("[a.b]", Type), ("key", Function), ("'v'", Str)]);
}

#[test]
fn a_page_with_a_script_and_a_style() {
    let code = "<!-- a -->\n<div class=\"b\">it's 1</div>\n<style>\n.c { color: #fff }\n</style><script>\nlet d = '<p>'\n</script><p>";
    assert_eq!(
        parts("html", code),
        [
            ("<!-- a -->", Comment),
            ("div", Function),
            ("class", Type),
            ("\"b\"", Str),
            ("div", Function),
            ("style", Function),
            (".c", Type),
            ("color", Type),
            ("#fff", Number),
            ("style", Function),
            ("script", Function),
            ("let", Keyword),
            ("'<p>'", Str),
            ("script", Function),
            ("p", Function)
        ]
    );
}

#[test]
fn commands_and_variables_of_a_shell() {
    assert_eq!(
        parts("bash", "cd $HOME && make -j4 | tee \"a b\" # log"),
        [
            ("cd", Function),
            ("$HOME", Type),
            ("make", Function),
            ("tee", Function),
            ("\"a b\"", Str),
            ("# log", Comment)
        ]
    );
}

#[test]
fn a_file_is_known_by_its_name_and_a_block_by_its_text() {
    for (name, code) in [("src/main.rs", "fn"), (r"C:\a\b.PY", "def"), ("Makefile", "ifdef"), ("a/Dockerfile", "FROM")]
    {
        let mut lexer = Lexer::of_file(name).expect(name);
        assert_eq!(highlight(code, &mut lexer), [(0..code.len(), Keyword)], "{name}");
    }
    assert!(Lexer::of_file("notes.txt").is_none() && Lexer::new("").is_none());
    assert_eq!(guess("fn main() {\n    let mut a = 1;\n}"), Some("rust"));
    assert_eq!(guess("{\"a\": 1}"), Some("json"));
    assert_eq!(guess("#include <stdio.h>\nint main() {}"), Some("cpp"));
    assert_eq!(guess("Just a few words, nothing else."), None);
}

/// Any text is read without a panic, and its parts lie in it in order.
#[test]
fn odd_texts_are_read_in_order() {
    let odd = [
        "\"",
        "'",
        "`",
        "r#\"",
        "/*",
        "é\"ü\\",
        "🚲'🚲",
        "<a b='",
        "</",
        "#",
        "$",
        "${",
        "@",
        "0x",
        "1.",
        "..",
        "\\",
        "*/",
        "--[[",
        "'''",
    ];
    for lang in super::langs::LANGS {
        let name = lang.names.split(' ').next().unwrap();
        for a in odd {
            for b in odd {
                let code = format!("{a}{b} x\n{b} é {a}\n{a}");
                let spans = highlight(&code, &mut Lexer::new(name).unwrap());
                let mut end = 0;
                for (range, _) in spans {
                    assert!(range.start >= end && range.end <= code.len(), "{name}: {code}");
                    assert!(code.get(range.clone()).is_some(), "{name}: {code}");
                    end = range.end;
                }
            }
        }
    }
}
