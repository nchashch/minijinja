#![cfg(feature = "fuel")]
use minijinja::value::Value;
use minijinja::{context, Environment, ErrorKind, State};

#[test]
fn test_basic() {
    let mut env = Environment::new();
    assert_eq!(env.fuel(), None);
    env.set_fuel(Some(100));
    assert_eq!(env.fuel(), Some(100));
    env.add_template("test", "{% for x in seq %}{{ x }}\n{% endfor %}")
        .unwrap();
    let t = env.get_template("test").unwrap();

    // this will still manage to run with 100 fuel
    let rv = t
        .render(context!(seq => (0..15).collect::<Vec<_>>()))
        .unwrap();
    assert_eq!(rv.lines().count(), 15);

    // this is above the limit
    let rv = t
        .render(context!(seq => (0..20).collect::<Vec<_>>()))
        .unwrap_err();
    assert_eq!(rv.kind(), ErrorKind::OutOfFuel);
}

#[cfg(feature = "macros")]
#[test]
fn test_macro_fuel() {
    let mut env = Environment::new();
    assert_eq!(env.fuel(), None);
    env.set_fuel(Some(100));
    assert_eq!(env.fuel(), Some(100));
    env.add_template(
        "test",
        "
        {% macro x() %}{% for item in range(5) %}...{% endfor %}{% endmacro %}
        {% for count in range(macros) %}{{ x() }}{% endfor %}
    ",
    )
    .unwrap();
    let t = env.get_template("test").unwrap();

    // this should succeed
    t.render(context!(macros => 3)).unwrap();

    // but running more macros should not
    let err = t.render(context!(macros => 5)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OutOfFuel);
}

#[test]
fn test_output_consumes_fuel() {
    let mut env = Environment::new();
    env.set_fuel(Some(1000));
    // 64 bytes cost one fuel, so writing 64KB needs a lot more than the
    // handful of instructions involved.
    let err = env.render_str("{{ 'x' * 65536 }}", ()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OutOfFuel);

    let tmpl = env.template_from_str("{{ x }}").unwrap();
    let rv = tmpl
        .render_captured(context! { x => "x".repeat(6400) })
        .unwrap();
    let (consumed, _) = rv.state().fuel_levels().unwrap();
    assert!((100..110).contains(&consumed), "consumed {consumed}");
}

#[test]
fn test_size_is_checked_before_allocating() {
    let mut env = Environment::new();
    env.set_fuel(Some(1000));
    // The sizes fit into a 32-bit usize, as larger ones are rejected as out
    // of range there before fuel is checked.
    for source in [
        "{{ 'x' * 1000000000 }}",
        "{{ [1]|batch(1000000000, 'x') }}",
        "{{ 'a\\nb'|indent(1000000000) }}",
        "{{ '%1000000000s'|format('x') }}",
    ] {
        let err = env.render_str(source, ()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OutOfFuel, "{source}");
    }
}

#[test]
fn test_replace_count_limits_fuel() {
    let mut env = Environment::new();
    env.set_fuel(Some(1000));
    let source = "{{ ('a' * 1000)|replace('a', 'b' * 1000, count)|length }}";
    let rv = env.render_str(source, context! { count => 1 }).unwrap();
    assert_eq!(rv, "1999");
    let err = env
        .render_str(source, context! { count => -1 })
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OutOfFuel);
}

#[test]
fn test_iteration_consumes_fuel() {
    let mut env = Environment::new();
    env.set_fuel(Some(10000));
    let infinite = Value::make_iterable(|| (0u64..).map(Value::from));
    for source in [
        "{{ items|list }}",
        "{{ items|join(',') }}",
        "{{ items|last }}",
        "{{ -1 in items }}",
        "{{ items[1000000000] }}",
    ] {
        let err = env
            .render_str(source, context! { items => infinite.clone() })
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OutOfFuel, "{source}");
    }
}

#[test]
fn test_custom_consume_fuel() {
    let mut env = Environment::new();
    env.add_function("expensive", |state: &State, n: u64| {
        state.consume_fuel(n)?;
        Ok(n)
    });
    env.set_fuel(Some(100));
    assert_eq!(env.render_str("{{ expensive(50) }}", ()).unwrap(), "50");
    let err = env.render_str("{{ expensive(500) }}", ()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OutOfFuel);

    // without fuel this does nothing
    env.set_fuel(None);
    assert_eq!(env.render_str("{{ expensive(500) }}", ()).unwrap(), "500");
}

/// Walking a container deeply (printing it, `~`, `in`, comparing it) is
/// charged before the walk: a lazily repeated sequence, or containers
/// sharing a large one, hold far more items than they cost to create.
#[test]
fn test_deep_walks_consume_fuel_first() {
    let mut env = Environment::new();
    env.set_fuel(Some(100_000));
    for source in [
        "{{ [n] * 100000000 }}",
        "{{ [n] * 100000000 ~ 'x' }}",
        "{{ [[n] * 100000] * 100000 ~ 'x' }}",
        "{{ ([[n] * 100000] * 100000) | string }}",
        "{{ [n] in [[n] * 100000] * 100000 }}",
        "{{ ([n] * 100000000) == ([n] * 100000000) }}",
        "{{ [[n] * 100000] * 100000 == [[n] * 100000] * 100000 }}",
    ] {
        env.add_template("test", source).unwrap();
        let t = env.get_template("test").unwrap();
        let started = std::time::Instant::now();
        let err = t.render(context!(n => 1)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OutOfFuel, "{source}");
        // Charged by a walk that stops when the fuel does, not by the work.
        assert!(started.elapsed().as_secs() < 2, "{source}");
    }
    // Small containers are charged a little and print as before.
    env.add_template("test", "{{ [n] * 3 }}|{{ [n, 2] ~ '' }}|{{ [n] in [[n]] }}")
        .unwrap();
    let t = env.get_template("test").unwrap();
    assert_eq!(t.render(context!(n => 1)).unwrap(), "[1, 1, 1]|[1, 2]|True");
}

#[test]
#[cfg(feature = "json")]
fn test_tojson_indent_is_bounded_by_fuel() {
    let mut env = Environment::new();
    env.set_fuel(Some(100_000));
    for source in [
        "{{ [n] | tojson(50000000000000) }}",
        "{{ {'a': [n]} | tojson(indent=18446744073709551615) }}",
        "{{ [[[n]]] | tojson(1000000) }}",
    ] {
        env.add_template("test", source).unwrap();
        let t = env.get_template("test").unwrap();
        let started = std::time::Instant::now();
        let err = t.render(context!(n => 1)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OutOfFuel, "{source}");
        assert!(started.elapsed().as_secs() < 2, "{source}");
    }
    // Ordinary indents print as before; an empty value has nothing to indent.
    env.add_template(
        "test",
        "{{ {'a': [n]} | tojson(2) }}|{{ {} | tojson(50000000000000) }}",
    )
    .unwrap();
    let t = env.get_template("test").unwrap();
    assert_eq!(
        t.render(context!(n => 1)).unwrap(),
        "{\n  \"a\": [\n    1\n  ]\n}|{}"
    );
}

#[test]
fn test_container_of_strings_serialization_fails_before_allocating() {
    // A lazily repeated list of moderate strings has few items (passing
    // deep_item_count) but serializes to tens or hundreds of megabytes.
    // Every serialization operator/filter must fail OutOfFuel *before*
    // allocating the huge string (not after via post-hoc charge_serialized).
    let mut env = Environment::new();
    env.set_fuel(Some(10_000));

    let sources = [
        "{% set s = 'x' * 50000 %}{{ (([s] * 600) ~ '') | length }}",
        "{% set s = 'x' * 50000 %}{{ ('' ~ ([s] * 600)) | length }}",
        "{% set s = 'x' * 50000 %}{{ ([s] * 600) | string | length }}",
        "{% set s = 'x' * 50000 %}{{ ([s] * 600) | pprint | length }}",
        "{% set s = 'x' * 50000 %}{{ ([s] * 600) | tojson | length }}",
        "{% set s = 'x' * 50000 %}{{ ([s] * 600) | safe | length }}",
        "{% set s = 'x' * 50000 %}{{ ([s] * 600) | escape | length }}",
        "{% set s = 'x' * 50000 %}{{ [[s] * 600] | join | length }}",
        "{% set s = 'x' * 50000 %}{{ [s] * 600 }}",
    ];
    for source in sources {
        env.add_template("test", source).unwrap();
        let t = env.get_template("test").unwrap();
        let started = std::time::Instant::now();
        let err = t.render(()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OutOfFuel, "{source}: {err}");
        assert!(
            started.elapsed() < std::time::Duration::from_millis(50),
            "{source} took {:?} — serialized before failing fuel",
            started.elapsed()
        );
    }

    // Constant folding must also decline folding a repeated container of
    // large strings at compile time.
    let fold_src = "{{ (['x' * 50000] * 1000) ~ '' }}";
    let started = std::time::Instant::now();
    env.add_template("fold", fold_src).unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_millis(50),
        "compile-time folding took {:?}",
        started.elapsed()
    );
    let err = env.get_template("fold").unwrap().render(()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OutOfFuel);

    // Small legitimate uses keep working identically.
    env.add_template(
        "ok",
        "{{ (['a', 'b'] ~ '!') }}|{{ ['a'] | safe }}|{{ ['<b>'] | escape }}|{{ [['a', 'b']] | join }}",
    )
    .unwrap();
    assert_eq!(
        env.get_template("ok").unwrap().render(()).unwrap(),
        "['a', 'b']!|['a']|[&#x27;&lt;b&gt;&#x27;]|['a', 'b']"
    );
}
