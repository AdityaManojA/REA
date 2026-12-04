use rf_editor::Editor;
use rf_model::{Document, ModeId, VarKind, VarValue, VariableCollection};

use super::*;

/// "Theme" (Light, Dark): `count` 2 / 5, `name` "Ann" / "Bo", `open` false / true,
/// `bg` white / black; "Other" (Default): `count` 7, `size` 10.
fn doc() -> (Document, ModeId, ModeId) {
    let mut ed = Editor::new(Document::new(1));
    let (theme, light) = ed.create_collection("Theme").unwrap();
    let dark = ed.add_mode(theme, "Dark").unwrap();
    ed.rename_mode(theme, light, "Light").unwrap();
    let vars = [
        ("count", VarValue::Number(2.0), VarValue::Number(5.0)),
        (
            "name",
            VarValue::String("Ann".into()),
            VarValue::String("Bo".into()),
        ),
        ("open", VarValue::Boolean(false), VarValue::Boolean(true)),
        (
            "bg",
            VarValue::Color(rf_model::Color {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            }),
            VarValue::Color(rf_model::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }),
        ),
    ];
    for (name, a, b) in vars {
        let v = ed.create_variable(theme, name, a.kind(), Some(a)).unwrap();
        ed.set_variable_value(v, dark, b).unwrap();
    }
    let (other, _) = ed.create_collection("Other").unwrap();
    ed.create_variable(other, "count", VarKind::Number, Some(VarValue::Number(7.0)))
        .unwrap();
    ed.create_variable(other, "size", VarKind::Number, Some(VarValue::Number(10.0)))
        .unwrap();
    (ed.doc().clone(), light, dark)
}

fn run(src: &str, mode: Option<ModeId>) -> Result<Value, String> {
    let (d, _, _) = doc();
    let f = move |c: &VariableCollection| mode.filter(|m| c.has_mode(*m));
    evaluate(src, &d, &f)
}

#[test]
fn literals_arithmetic_and_precedence() {
    assert_eq!(run("1 + 2 * 3", None), Ok(Value::Number(7.0)));
    assert_eq!(run("(1 + 2) * 3", None), Ok(Value::Number(9.0)));
    assert_eq!(run("10 / 4 - -1", None), Ok(Value::Number(3.5)));
    assert_eq!(run(".5 * 2", None), Ok(Value::Number(1.0)));
    assert_eq!(run("true", None), Ok(Value::Bool(true)));
    assert_eq!(run("'it\\'s'", None), Ok(Value::Text("it's".into())));
    assert_eq!(run("1 / 0", None), Err("division by zero".into()));
}

#[test]
fn text_joins_with_plus() {
    assert_eq!(run("\"n = \" + 3", None), Ok(Value::Text("n = 3".into())));
    assert_eq!(run("2.5 + \"x\"", None), Ok(Value::Text("2.5x".into())));
    assert_eq!(run("'a' + true", None), Ok(Value::Text("atrue".into())));
    assert_eq!(
        run("{Theme/name} + '!'", None),
        Ok(Value::Text("Ann!".into()))
    );
}

#[test]
fn booleans_and_comparisons() {
    assert_eq!(run("1 < 2 and not (3 >= 4)", None), Ok(Value::Bool(true)));
    assert_eq!(run("false or 2 == 2", None), Ok(Value::Bool(true)));
    assert_eq!(run("!true || false", None), Ok(Value::Bool(false)));
    assert_eq!(
        run("'a' != 'b' && 0.1 + 0.2 == 0.3", None),
        Ok(Value::Bool(true))
    );
    assert_eq!(run("open == false", None), Ok(Value::Bool(true)));
}

#[test]
fn variables_read_the_mode_in_use_or_the_one_named() {
    let (_, light, dark) = doc();
    assert_eq!(
        run("{Theme/count} + size", None),
        Ok(Value::Number(12.0)),
        "first mode by default"
    );
    assert_eq!(run("{Theme/count} + 1", Some(dark)), Ok(Value::Number(6.0)));
    assert_eq!(
        run("{Theme/count}[Light] + 1", Some(dark)),
        Ok(Value::Number(3.0))
    );
    assert_eq!(run("name[Dark]", Some(light)), Ok(Value::Text("Bo".into())));
    assert_eq!(run("open", Some(dark)), Ok(Value::Bool(true)));
    assert!(matches!(run("bg", None), Ok(Value::Color(_))));
    assert_eq!(run("bg == bg[Dark]", Some(dark)), Ok(Value::Bool(true)));
}

#[test]
fn errors_are_clear() {
    let (d, _, _) = doc();
    let e = |s: &str| check(s, &d).unwrap_err();
    assert_eq!(e(""), "the expression is empty");
    assert_eq!(e("nope + 1"), "no variable named `nope` (character 1)");
    assert_eq!(
        e("count + 1"),
        "`count` is in several collections (Theme, Other): write {Collection/count}"
    );
    assert_eq!(
        e("size[Dark]"),
        "collection `Other` has no mode `Dark` (it has Mode 1)"
    );
    assert_eq!(
        e("1 +"),
        "the expression ends early (after character 3): a value is missing"
    );
    assert_eq!(e("(1 + 2"), "the `(` at character 1 has no closing `)`");
    assert_eq!(e("1 2"), "unexpected number 2 at character 3");
    assert_eq!(e("size = 2"), "`=` at character 6: compare with `==`");
    assert_eq!(
        e("'abc"),
        "the text starting at character 1 has no closing '"
    );
    assert_eq!(e("open + 1"), "`+` cannot combine true/false and a number");
    assert_eq!(
        e("size and true"),
        "`and` cannot combine a number and true/false"
    );
    assert_eq!(e("not size"), "`not` needs true/false, not a number");
    assert_eq!(e("'a' < 'b'"), "`<` cannot combine text and text");
    assert_eq!(e("size # 2"), "unexpected `#` at character 6");
    assert!(check("{Theme/count} * 2 > size and not open", &d).is_ok());
    assert_eq!(kind_of("name + 1", &d), Ok(VarKind::String));
    assert_eq!(kind_of("size > 1", &d), Ok(VarKind::Boolean));
}
