//! Wave 4 preparation: the headless session measures text for the settle pass, and the four
//! tool groups are registered but offer no tools yet.

use super::*;

#[test]
fn the_session_editor_measures_text_with_rf_render() {
    let s = session();
    let p = TextProps::new("Hello", 20.0);
    let natural = s.editor().measure_text(&p, None).expect("a measurer is installed");
    assert_eq!(natural, measure_text(&p, f64::INFINITY));
    assert!(natural.width > 0.0 && natural.height > 0.0);
    assert_eq!(s.editor().measure_text(&p, Some(30.0)).unwrap().width, 30.0);
}

#[test]
fn the_wave4_tool_groups_hand_back_calls_that_are_not_theirs() {
    let mut s = session();
    let mut ctx = s.ctx();
    type Tools = fn(Mode) -> Vec<ToolSpec>;
    type Call = fn(&mut Ctx<'_>, &str, serde_json::Value) -> Result<ToolOutput, serde_json::Value>;
    let groups: [(Tools, Call); 4] = [
        (crate::layout::tools, crate::layout::call),
        (crate::styles::tools, crate::styles::call),
        (crate::components::tools, crate::components::call),
        (crate::variables::tools, crate::variables::call),
    ];
    let args = json!({"x": 1});
    for (tools, call) in groups {
        let listed = crate::dispatch::list_tools(Mode::Live);
        assert!(tools(Mode::Live).iter().all(|t| listed.iter().any(|l| l.name == t.name)), "the group's tools are listed");
        assert_eq!(call(&mut ctx, "doc_summary", args.clone()).err(), Some(args.clone()), "not theirs: the arguments come back");
    }
    // Core tools still run through the dispatcher; unknown ones are still refused.
    assert!(!call_tool(&mut ctx, Mode::Headless, "doc_summary", serde_json::Value::Null).is_error);
    assert!(call_tool(&mut ctx, Mode::Headless, "no_such_tool", serde_json::Value::Null).is_error);
    assert!(is_read_only("list_styles") && !is_read_only("create_style"));
}
