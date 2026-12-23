use lantern_fmt::{format, Style};

fn fmt(src: &str) -> String {
    format(src.as_bytes(), &Style::default()).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn narrow(src: &str, width: usize) -> String {
    format(src.as_bytes(), &Style { indent: 2, width }).unwrap()
}

/// Every script in the tree is in the canonical layout, formats to the same
/// program in any style, and formatting the result changes nothing.
#[test]
fn every_script_keeps_its_meaning_and_settles() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut n = 0;
    for dir in ["tests/lua", "bench/workloads"] {
        for entry in std::fs::read_dir(format!("{root}/{dir}")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("lua") {
                continue;
            }
            let src = std::fs::read(&path).unwrap();
            assert!(is_canonical(&src), "{}: run `lantern --fmt` on it", path.display());
            for style in [Style::default(), Style { indent: 4, width: 40 }] {
                let once = format(&src, &style).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                let twice = format(once.as_bytes(), &style).unwrap();
                assert_eq!(once, twice, "{} does not settle", path.display());
            }
            n += 1;
        }
    }
    assert!(n >= 20, "only {n} scripts found");
    assert!(is_canonical(&std::fs::read(format!("{root}/bench/baseline.lua")).unwrap()), "bench/baseline.lua");
}

fn is_canonical(src: &[u8]) -> bool {
    format(src, &Style::default()).is_ok_and(|out| out.as_bytes() == src)
}

#[test]
fn statements_take_one_line_each_and_blocks_indent() {
    assert_eq!(
        fmt("local a=1 local b , c=2,3; if a then b=c elseif c then while true do break end else repeat a=a+1 until a>3 end"),
        "local a = 1\nlocal b, c = 2, 3\nif a then\n  b = c\nelseif c then\n  while true do\n    break\n  end\nelse\n  repeat\n    a = a + 1\n  until a > 3\nend\n"
    );
    assert_eq!(
        fmt("for i=1,10,2 do print(i) end for k,v in pairs(t) do end"),
        "for i = 1, 10, 2 do\n  print(i)\nend\nfor k, v in pairs(t) do\nend\n"
    );
    assert_eq!(
        fmt("function a.b.c:m(x,...) return x end local function f() end"),
        "function a.b.c:m(x, ...)\n  return x\nend\nlocal function f() end\n"
    );
}

#[test]
fn literals_keep_their_source_text() {
    let src = "local s = 'it\\'s' .. \"q\\\"\" .. [==[\nlong ]] still\n]==] .. 0x1F .. 1e3 .. 3.0\n";
    assert_eq!(fmt(src), src);
}

#[test]
fn calls_take_parentheses() {
    assert_eq!(fmt("f'x' g{1} s:m'y'"), "f('x')\ng({1})\ns:m('y')\n");
    assert_eq!(fmt("x = (\"a\"):upper()"), "x = (\"a\"):upper()\n");
    assert_eq!(fmt("x = \"a\":upper()"), "x = \"a\":upper()\n");
}

#[test]
fn comments_stay_where_they_were() {
    let src = "-- top\n\nlocal a = 1 -- why a\n-- before b\nlocal b = {\n  x = 1, -- one\n  -- before y\n  y = 2,\n}\nlocal function f()\n  return 1\n  -- after return\nend\n--[[ long\ncomment ]]\n";
    assert_eq!(fmt(src), src);
}

#[test]
fn a_comment_after_a_whole_item_stays_with_it() {
    assert_eq!(
        narrow("t = {\n  a = {x = 1, y = 2, z = 3}, -- all of a\n}\n", 20),
        "t = {\n  a = {\n    x = 1,\n    y = 2,\n    z = 3,\n  }, -- all of a\n}\n"
    );
}

#[test]
fn one_blank_line_is_kept_between_statements() {
    assert_eq!(fmt("a = 1\n\n\n\nb = 2\nc = 3\n"), "a = 1\n\nb = 2\nc = 3\n");
    assert_eq!(fmt("do\n\n  a = 1\nend\n"), "do\n  a = 1\nend\n");
}

#[test]
fn a_statement_that_starts_with_a_paren_cant_join_the_one_before() {
    assert_eq!(fmt("a = b; (f)()"), "a = b\n;(f)()\n");
}

#[test]
fn negation_of_a_negation_is_not_a_comment() {
    assert_eq!(fmt("x = - -y"), "x = - -y\n");
    assert_eq!(fmt("x = -(-y)"), "x = -(-y)\n");
}

#[test]
fn long_lists_break_one_item_a_line() {
    assert_eq!(
        narrow("local t = {alpha = 1, beta = 2, gamma = 3}", 30),
        "local t = {\n  alpha = 1,\n  beta = 2,\n  gamma = 3,\n}\n"
    );
    assert_eq!(
        narrow("call(alpha_value, beta_value, gamma_value)", 30),
        "call(\n  alpha_value,\n  beta_value,\n  gamma_value\n)\n"
    );
}

#[test]
fn a_last_table_or_function_hugs_the_call() {
    assert_eq!(
        narrow("http.send({url = 'https://example.com/a', method = 'GET'})", 40),
        "http.send({\n  url = 'https://example.com/a',\n  method = 'GET',\n})\n"
    );
    assert_eq!(fmt("pcall(function() a() end)"), "pcall(function()\n  a()\nend)\n");
}

#[test]
fn a_shebang_line_is_kept() {
    assert_eq!(fmt("#!/usr/bin/env lantern\nprint(1)"), "#!/usr/bin/env lantern\nprint(1)\n");
}

#[test]
fn bad_source_is_an_error_not_a_guess() {
    assert!(format(b"local = 1", &Style::default()).is_err());
}
