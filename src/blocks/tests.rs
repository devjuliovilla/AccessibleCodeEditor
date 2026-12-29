use super::*;

/// Lo que se contrae con el cursor en `|`.
fn folded(name: &str, marked: &str) -> Option<String> {
    let at = marked.find('|').unwrap();
    let text: Vec<u16> = marked.replace('|', "").encode_utf16().collect();
    let at = marked[..at].encode_utf16().count();
    let lines = Blocks::of(name, &text)?.lines(at)?;
    Some(String::from_utf16(&text[lines]).unwrap())
}

#[track_caller]
fn check(name: &str, marked: &str, expected: &str) {
    let found = folded(name, marked);
    assert_eq!(found.as_deref(), Some(expected), "{name}: {marked}");
}

#[test]
fn braces() {
    check(
        "a.css",
        "@media print {\n  .a {\n    co|lor: \"}\"; /* } */\n  }\n}\n",
        "    color: \"}\"; /* } */\n  }\n",
    );
    check(
        "a.css",
        "@media pr|int {\n .a {\n }\n}\nb {}\n",
        " .a {\n }\n}\n",
    );
    check("a.css", ".a,\n.b|\n{\n  c: d;\n}\n", "{\n  c: d;\n}\n");
    check(
        "a.scss",
        ".a { // }\n  &:hover {\n    |x: url(http://a.b/c);\n  }\n}\n",
        "    x: url(http://a.b/c);\n  }\n",
    );
    check(
        "a.rs",
        "fn a<'a>(x: &'a str) {\n    let c = '{';|\n    r#\"}\"}\"#;\n}\n",
        "    let c = '{';\n    r#\"}\"}\"#;\n}\n",
    );
    check(
        "a.ps1",
        "function A {\n  <# } #>\n  |\"}\"\n}\n",
        "  <# } #>\n  \"}\"\n}\n",
    );
    check("a.ps1", "if ($a) {\n  $b|\n} else {\n  $c\n}\n", "  $b\n");
    check("a.go", "func a() {\n  b := `}`|\n}\n", "  b := `}`\n}\n");
    check("a.php", "<?php\nif ($a) { # }\n  |b();\n}\n", "  b();\n}\n");
    check(
        "a.java",
        "/**\n * |a {\n */\nclass A {\n}\n",
        " * a {\n */\n",
    );
    assert_eq!(folded("a.css", ".a { b: c| }\n"), None);
}

#[test]
fn the_line_before_a_block_is_not_its_header() {
    check(
        "a.go",
        "func a() {\n  b|()\n  if c {\n    d()\n  }\n}\n",
        "  b()\n  if c {\n    d()\n  }\n}\n",
    );
    check(
        "a.cpp",
        "#include <a>\nint a(\n  int |b) {\n  c;\n}\n",
        "  c;\n}\n",
    );
    assert_eq!(folded("a.cpp", "#include |<a>\nint a() {\n  c;\n}\n"), None);
}

#[test]
fn json_lists_and_objects() {
    let json =
        "{\n  \"a\": [\n    {\n      \"b\": \"]}\"\n    },\n    {\n      \"c\": 1\n    }\n  ]\n}\n";
    let at = |part: &str| json.replacen(part, &format!("|{part}"), 1);
    check("a.json", &at("\"b\""), "      \"b\": \"]}\"\n    },\n");
    // El segundo objeto no se cuelga del final del primero.
    check("a.json", &at("\"c\""), "      \"c\": 1\n    }\n");
    check(
        "a.json",
        &at("\"a\""),
        "    {\n      \"b\": \"]}\"\n    },\n    {\n      \"c\": 1\n    }\n  ]\n",
    );
}

#[test]
fn tags() {
    let html = "<!doctype html>\n<ul class=\"a>b\">\n  <li>uno\n  <li>dos<br>\n</ul>\n<!--\n<p>\n-->\n<p>\nEl don't\n</p>\n";
    let at = |part: &str| html.replacen(part, &format!("|{part}"), 1);
    check("a.html", &at("dos"), "  <li>uno\n  <li>dos<br>\n</ul>\n");
    check("a.html", &at("El"), "El don't\n</p>\n");
    check("a.html", &at("<!--"), "<p>\n-->\n");
    check(
        "a.html",
        "<script>\n  if (a < b) {\n    c|();\n  }\n</script>\n",
        "    c();\n  }\n",
    );
    check(
        "a.html",
        "<STYLE>\n.a {\n  |b: c;\n}\n</style>\n",
        "  b: c;\n}\n",
    );
    check(
        "a.xaml",
        "<Grid>\n  <Button\n    A=\"1\"|\n    B=\"2\" />\n</Grid>\n",
        "    A=\"1\"\n    B=\"2\" />\n",
    );
    check(
        "a.cshtml",
        "@if (a)\n{\n  <p>|x</p>\n}\n<div>\n</div>\n",
        "{\n  <p>x</p>\n}\n",
    );
    check(
        "a.cshtml",
        "@foreach (var a in b) {\n<div>\n  |@a\n</div>\n}\n",
        "  @a\n</div>\n",
    );
    check(
        "a.tsx",
        "const A = () => (\n  <div>\n    <p>\n      ho|la\n    </p>\n  </div>\n);\n",
        "      hola\n    </p>\n",
    );
    check(
        "a.jsx",
        "const a = (\n  <B\n    c={1}|\n    d\n  />\n);\n",
        "    c={1}\n    d\n  />\n",
    );
}

#[test]
fn indentation() {
    let python = "class A:\n    def b(self,\n          c):\n        \"\"\"Uno\nsin sangría\n        \"\"\"\n        if c:\n            return {\n                1: 2,\n            }\n\n    # fin\n    x = 1\n\n\ny = 2\n";
    let at = |part: &str| python.replacen(part, &format!("|{part}"), 1);
    check(
        "a.py",
        &at("return"),
        "                1: 2,\n            }\n",
    );
    let body =
        &python[python.find("        \"\"\"Uno").unwrap()..python.find("\n    # fin").unwrap()];
    check("a.py", &at("c):"), body);
    let class = &python[python.find("    def").unwrap()..python.find("\n\ny = 2").unwrap()];
    check("a.py", &at("class"), class);
    check(
        "a.yml",
        "a:\n  b:\n  - c: 1\n    |d: 2\n  - e\nf: 1\n",
        "    d: 2\n",
    );
    check("a.yml", "a:\n  b|:\n  - c\n  - e\nf: 1\n", "  - c\n  - e\n");
    check("a.py", "de|f a(\n    b,\n) -> int:\n    c\n", "    c\n");
    check("a.rb", "def a\n  |b\nend\nc\n", "  b\nend\n");
}

#[test]
fn words() {
    let sql = "CREATE TABLE [a(b] (\n  c int, -- (\n  d int\n)\nGO\nBEGIN TRAN\ncreate proc p as\nbegin try\n  select case when 1=1 then 'END'\n    else 2 end\nend try\nbegin catch\n  throw\nend catch\nCOMMIT\n";
    let at = |part: &str| sql.replacen(part, &format!("|{part}"), 1);
    check("a.sql", &at("c int"), "  c int, -- (\n  d int\n)\n");
    check(
        "a.sql",
        &at("begin try"),
        "  select case when 1=1 then 'END'\n    else 2 end\nend try\n",
    );
    check("a.sql", &at("throw"), "  throw\nend catch\n");
    assert_eq!(folded("a.sql", &at("BEGIN TRAN")), None);
    let bash = "if [ a ]; then\n  for x in 1; do\n    echo done \"fi\"\n  done\nfi\ncat <<FIN\nif {\nFIN\nf() {\n  g\n}\n";
    let at = |part: &str| bash.replacen(part, &format!("|{part}"), 1);
    check("a.sh", &at("echo"), "    echo done \"fi\"\n  done\n");
    check(
        "a.sh",
        &at("if ["),
        "  for x in 1; do\n    echo done \"fi\"\n  done\nfi\n",
    );
    check("a.sh", &at("g\n"), "  g\n}\n");
}

#[test]
fn titles() {
    let text = "# A\nuno\n## B\n```sh\n# no\n```\n\n## C\ntres\n# D\n";
    let at = |part: &str| text.replacen(part, &format!("|{part}"), 1);
    check("a.md", &at("## B"), "```sh\n# no\n```\n");
    check("a.md", &at("# no"), "# no\n```\n");
    check(
        "a.md",
        &at("# A"),
        "uno\n## B\n```sh\n# no\n```\n\n## C\ntres\n",
    );
    check("a.ini", "[a]\nb=1|\n\n[c]\nd=2\n", "b=1\n");
    check("a.toml", "[a]\nb = [\n  |1,\n]\n", "  1,\n]\n");
    check(
        "a.http",
        "### Uno\nPOST http://a\n\n{\n  \"b\": |1\n}\n\n### Dos\nGET x\n",
        "  \"b\": 1\n}\n",
    );
}

#[test]
fn regions_and_comments() {
    check(
        "a.cs",
        "class A {\n  #region Uno\n  int a;|\n  #endregion\n}\n",
        "  int a;\n  #endregion\n",
    );
    check("a.ts", "/*\n uno|\n*/\nlet a = [\n  1,\n];\n", " uno\n*/\n");
    check("a.ts", "let a = [\n  1,|\n];\n", "  1,\n];\n");
}

#[test]
fn edges() {
    let edge = |name: &str, marked: &str| {
        let at = marked.find('|').unwrap();
        let text: Vec<u16> = marked.replace('|', "").encode_utf16().collect();
        Blocks::of(name, &text).unwrap().edge(at)
    };
    assert_eq!(edge("a.html", "<p>|a</p>"), Some((4, false)));
    assert_eq!(edge("a.html", "<p>a|</p>"), Some((0, true)));
    assert_eq!(edge("a.html", "|<p>a</p>"), Some((4, false)));
    assert_eq!(edge("a.css", "a|b {\n c\n}"), Some((8, false)));
    assert_eq!(edge("a.css", "ab {\n c\n|}"), Some((3, true)));
    assert_eq!(edge("a.py", "if a:\n  |b\nc"), Some((9, false)));
    assert_eq!(edge("a.py", "if a:\n  b|\nc"), Some((0, true)));
    assert_eq!(edge("a.json", "|"), None);
}

#[test]
fn unknown_or_broken_files() {
    assert!(Blocks::of("a.txt", &[]).is_none());
    assert!(Blocks::of("json", &[]).is_none());
    // Nada de lo que se escriba a medias debe fallar.
    let parts = [
        "{", "}", "[", "(", ")", "<a", ">", "</a>", "<!--", "/>", "\"", "'", "\\", "\"\"\"", "#",
        "<<E", "\n", "  ", "begin", "end", "if", "fi", "@*", "<script>", "é", "```", "- a:", "/*",
        "*/", "[a]",
    ];
    let names = [
        "a.css", "a.json", "a.rs", "a.ps1", "a.sql", "a.sh", "a.py", "a.yml", "a.html", "a.cshtml",
        "a.xml", "a.md", "a.toml", "a.http", "a.rb", "a.php", "a.tsx", "a.cs",
    ];
    let mut seed = 7_u32;
    for round in 0..150 {
        let mut text = String::new();
        for _ in 0..round % 40 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            text.push_str(parts[(seed >> 16) as usize % parts.len()]);
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        for name in names {
            let blocks = Blocks::of(name, &units).unwrap();
            for b in &blocks.list {
                let in_order = b.owner <= b.open && b.open <= b.close.start;
                assert!(
                    in_order && b.close.end <= units.len(),
                    "{name} {b:?} {text:?}"
                );
            }
            for at in 0..=units.len() {
                if let Some(lines) = blocks.lines(at) {
                    assert!(
                        lines.start < lines.end && lines.end <= units.len(),
                        "{text}"
                    );
                }
                let edge = blocks.edge(at);
                assert!(edge.is_none_or(|e| e.0 <= units.len()), "{text}");
            }
        }
    }
}

/// Los archivos de `tests/ejemplos/bloques` dicen cuántas líneas se contraen.
#[test]
fn examples_say_how_many_lines_they_fold() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ejemplos/bloques");
    let mut wrong = Vec::new();
    let mut files = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let units: Vec<u16> = text.encode_utf16().collect();
        let blocks = Blocks::of(name, &units).unwrap();
        let mut start = 0;
        let mut marks = 0;
        for (index, line) in text.split('\n').enumerate() {
            if let Some((_, rest)) = line.split_once("aquí: ") {
                let expected: usize = rest.split(' ').next().unwrap().parse().unwrap();
                let hidden = blocks.lines(start);
                let count = |r: Range<usize>| units[r].iter().filter(|&&u| u == LF).count();
                let found = hidden.map_or(0, count);
                if found != expected {
                    wrong.push(format!("{name}:{}: {expected}, no {found}", index + 1));
                }
                marks += 1;
            }
            start += line.encode_utf16().count() + 1;
        }
        assert!(marks > 0, "{name}");
        files += 1;
    }
    assert!(files > 30);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
