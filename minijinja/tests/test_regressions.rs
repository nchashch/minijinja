#![cfg(feature = "builtins")]

use minijinja::{context, Environment};

#[test]
fn test_constant_logical_operators_preserve_operands() {
    let env = Environment::new();
    assert_eq!(env.render_str("{{ 7 and 0 }}", ()).unwrap(), "0");
    assert_eq!(env.render_str("{{ 0 and 7 }}", ()).unwrap(), "0");
    assert_eq!(env.render_str("{{ 0 or 7 }}", ()).unwrap(), "7");
    assert_eq!(env.render_str("{{ 7 or 0 }}", ()).unwrap(), "7");
}

#[test]
fn test_repeated_sequence_size_limit() {
    let err = Environment::new()
        .render_str("{{ [0] * 2**30 }}", ())
        .unwrap_err();
    assert!(err.to_string().contains("repeated sequence is too large"));
}

#[test]
fn test_upper_and_lower_reject_non_strings() {
    let env = Environment::new();
    assert_eq!(
        env.render_str(
            "{{ missing is upper }}|{{ 1 is upper }}|{{ missing is lower }}|{{ 1 is lower }}",
            (),
        )
        .unwrap(),
        "False|False|False|False"
    );
    assert_eq!(
        env.render_str(
            "{{ 'FOO 1' is upper }}|{{ 'foo 1' is lower }}|{{ '' is upper }}|{{ 'Aǅ' is upper }}|{{ 'aǅ' is lower }}",
            ()
        )
        .unwrap(),
        "True|True|False|False|False"
    );
}

#[test]
fn test_undefined_is_a_sequence() {
    let env = Environment::new();
    assert_eq!(
        env.render_str("{{ missing is iterable }}|{{ missing is sequence }}", ())
            .unwrap(),
        "True|True"
    );
}

#[test]
fn test_booleans_are_numbers() {
    let env = Environment::new();
    assert_eq!(
        env.render_str(
            "{{ true is number }}|{{ [true, 1]|select('number')|list }}|{{ [true, true]|sum }}",
            (),
        )
        .unwrap(),
        "True|[True, 1]|2"
    );
}

#[test]
fn test_booleans_compare_like_numbers() {
    let env = Environment::new();
    assert_eq!(
        env.render_str(
            "{{ true < 1 }}|{{ 0 < true }}|{{ [3, true, 0]|sort }}|{{ [true, 1]|unique }}|{{ {true: 'x'}[1] }}",
            (),
        )
        .unwrap(),
        "False|True|[0, True, 3]|[True]|x"
    );
}

#[test]
fn test_division_by_zero_errors() {
    let env = Environment::new();
    for source in ["{{ 1 / 0 }}", "{{ -1 / 0 }}", "{{ 0 / 0 }}"] {
        assert!(env.render_str(source, ()).is_err(), "{source}");
    }
}

#[test]
fn test_round_uses_bankers_rounding() {
    let env = Environment::new();
    assert_eq!(
        env.render_str("{{ 2.5|round }}|{{ 2.675|round(2) }}|{{ -2.5|round }}", ())
            .unwrap(),
        "2.0|2.67|-2.0"
    );
    assert_eq!(
        env.render_str(
            "{{ 250.0|round(-2) }}|{{ 350.0|round(-2) }}|{{ 9.5e22|round(-22) }}",
            (),
        )
        .unwrap(),
        "200.0|400.0|90000000000000000000000.0"
    );
    assert_eq!(
        env.render_str(
            "{{ positive|round(-309) }}|{{ negative|round(-309) }}",
            context!(positive => f64::INFINITY, negative => f64::NEG_INFINITY),
        )
        .unwrap(),
        "inf|-inf"
    );
    assert!(env
        .render_str("{{ value|round(-308) }}", context!(value => 1.7e308))
        .is_err());
}

#[cfg(feature = "multi_template")]
#[test]
fn test_super_in_included_template() {
    let mut env = Environment::new();
    env.add_template("p", "{% block a %}P{% endblock %}")
        .unwrap();
    env.add_template("i", "[{{ super() }}]").unwrap();
    env.add_template(
        "c",
        "{% extends 'p' %}{% block a %}C{% include 'i' %}{% endblock %}",
    )
    .unwrap();
    let err = env.get_template("c").unwrap().render(()).unwrap_err();
    let source = std::error::Error::source(&err).unwrap().to_string();
    assert!(source.contains("cannot super outside of block"), "{source}");
}

#[cfg(feature = "multi_template")]
#[test]
fn test_loop_recursion_from_other_instructions() {
    let mut env = Environment::new();
    env.add_template("i", "{{ loop(x[1:] if x is sequence else []) }}")
        .unwrap();
    env.add_template(
        "i_filtered",
        "{{ loop(x[1:] if x is sequence else [])|upper }}",
    )
    .unwrap();
    // included templates and blocks can recurse the loop like in Jinja2
    // (where blocks need to be scoped).
    for (name, source) in [
        (
            "include",
            "{% for x in [[1,[2]]] recursive %}<{{ x }}{% include 'i' %}>{% endfor %}!",
        ),
        (
            "include_filtered",
            "{% for x in [[1,[2]]] recursive %}<{{ x }}{% include 'i_filtered' %}>{% endfor %}!",
        ),
        (
            "block",
            "{% for x in [[1,[2]]] recursive %}<{{ x }}\
             {% block b %}{{ loop(x[1:] if x is sequence else []) }}{% endblock %}>{% endfor %}!",
        ),
        // recursing an outer loop from within the same template
        (
            "outer",
            "{% for x in [[1,[2]]] recursive %}{% set outer = loop %}<{{ x }}\
             {% for y in [1] %}{{ outer(x[1:] if x is sequence else []) }}{% endfor %}>{% endfor %}!",
        ),
    ] {
        env.add_template(name, source).unwrap();
        assert_eq!(
            env.get_template(name).unwrap().render(()).unwrap(),
            "<[1, [2]]<[2]>>!",
            "{name}"
        );
    }

    // the recursion uses the auto escaping of the loop
    env.add_template(
        "escape.html",
        "{% for x in [['<', ['&']]] recursive %}{{ x[0] }}{% include 'i' %}{% endfor %}",
    )
    .unwrap();
    assert_eq!(
        env.get_template("escape.html").unwrap().render(()).unwrap(),
        "&lt;&amp;"
    );

    // macros run in their own context and cannot recurse loops
    env.add_template(
        "macro",
        "{% macro m(l, x) %}{{ l(x[1:] if x is sequence else []) }}{% endmacro %}\
         {% for x in [[1,[2]]] recursive %}<{{ x }}{{ m(loop, x) }}>{% endfor %}",
    )
    .unwrap();
    let err = env.get_template("macro").unwrap().render(()).unwrap_err();
    assert!(
        err.to_string()
            .contains("cannot recurse outside of recursive loop"),
        "{err}"
    );

    // errors and infinite recursion
    env.add_template("i_bad", "{{ loop(42) }}").unwrap();
    env.add_template(
        "bad",
        "{% for x in [1] recursive %}{% include 'i_bad' %}{% endfor %}",
    )
    .unwrap();
    let err = env.get_template("bad").unwrap().render(()).unwrap_err();
    let source = std::error::Error::source(&err).unwrap().to_string();
    assert!(
        source.contains("cannot recurse because of non-iterable value"),
        "{source}"
    );
    env.add_template("i_inf", "{{ loop([1]) }}").unwrap();
    env.add_template(
        "inf",
        "{% for x in [1] recursive %}{% include 'i_inf' %}{% endfor %}",
    )
    .unwrap();
    assert!(env.get_template("inf").unwrap().render(()).is_err());
}

/// Compiles `source` on a thread with a 2 MiB stack (the default for
/// spawned threads), returning the compile result as text.  A stack
/// overflow would abort the whole test process.
fn compile_on_small_stack(source: String) -> Result<(), String> {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let env = Environment::new();
            env.template_from_str(&source)
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
        .unwrap()
        .join()
        .unwrap()
}

/// Every kind of chain (`a + b + …`, `a ~ b ~ …`, `a and b and …`,
/// `a.b.c…`, `a[0][0]…`, `f()()…`, `a|f|g…`, `a is t is t…`, `not not …`,
/// `- - …`) builds one tree level per link.  The parser bounds the tree's
/// depth, so a long chain is a syntax error instead of a stack overflow
/// when the tree is compiled.
#[test]
fn test_long_chains_fail_instead_of_overflowing_the_stack() {
    let n = 10_000;
    let chains = [
        format!("{{{{ 1{} }}}}", "+1".repeat(n)),
        format!("{{{{ 'a'{} }}}}", "~'a'".repeat(n)),
        format!("{{{{ true{} }}}}", " and true".repeat(n)),
        format!("{{{{ x{} }}}}", ".y".repeat(n)),
        format!("{{{{ x{} }}}}", "[0]".repeat(n)),
        format!("{{{{ f{} }}}}", "()".repeat(n)),
        format!("{{{{ 1{} }}}}", "|string".repeat(n)),
        format!("{{{{ 1{} }}}}", " is number".repeat(n)),
        format!("{{{{ {}true }}}}", "not ".repeat(n)),
        format!("{{{{ {}1 }}}}", "- ".repeat(n)),
    ];
    for chain in chains {
        let err = compile_on_small_stack(chain.clone()).unwrap_err();
        assert!(
            err.contains("maximum recursion limits"),
            "{}: {err}",
            &chain[..40]
        );
    }
}

/// Chains well inside the bound still compile, also inside expressions
/// nested close to the nesting limit, and evaluate as before.
#[test]
fn test_long_chains_within_the_bound_compile() {
    for source in [
        format!("{{{{ 1{} }}}}", "+1".repeat(300)),
        format!("{{{{ 1{} }}}}", "|string".repeat(300)),
        format!("{{{{ x{} }}}}", ".y".repeat(300)),
        format!(
            "{{{{ {}1{}{} }}}}",
            "(".repeat(60),
            "+1".repeat(300),
            ")".repeat(60)
        ),
        // Nesting alone is bounded as before (the nesting limit).
        format!("{{{{ {}1{} }}}}", "(".repeat(70), ")".repeat(70)),
    ] {
        compile_on_small_stack(source.clone())
            .unwrap_or_else(|err| panic!("{}: {err}", &source[..30]));
    }
    let env = Environment::new();
    let source = format!("{{{{ 0{} }}}}", "+1".repeat(300));
    assert_eq!(env.render_str(&source, ()).unwrap(), "300");
}

#[test]
#[cfg(feature = "builtins")]
fn test_format_key_with_non_ascii_characters() {
    let env = Environment::new();
    let render = |source: &str| env.render_str(source, ());
    // an unterminated key whose next character is multi-byte
    assert!(render(r#"{{ "%(é" | format(1) }}"#).is_err());
    assert!(render(r#"{{ "%(aé" | format(1) }}"#).is_err());
    // a terminated non-ASCII key looks the name up
    assert_eq!(
        render(r#"{{ "%(é)s" | format({"é": 1}) }}"#).unwrap(),
        "1"
    );
    assert_eq!(
        render(r#"{{ "%(名前)s!" | format({"名前": "x"}) }}"#).unwrap(),
        "x!"
    );
}

#[test]
#[cfg(feature = "builtins")]
fn test_format_integer_with_a_large_precision() {
    let env = Environment::new();
    // past u16::MAX, which Rust's formatting machinery refuses
    let rv = env
        .render_str(r#"{{ "%.70000f" | format(1) }}"#, ())
        .unwrap();
    assert_eq!(rv.len(), 70002);
    assert!(rv.starts_with("1.000") && rv.ends_with("000"));
    assert_eq!(
        env.render_str(r#"{{ "%.3f|%.0f" | format(7, 7) }}"#, ())
            .unwrap(),
        "7.000|7"
    );
}
