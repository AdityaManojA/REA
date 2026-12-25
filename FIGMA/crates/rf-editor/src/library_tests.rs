//! Libraries: importing components, styles and collections, detecting and pulling updates.

use kurbo::{Affine, Point, Size};
use rf_model::{
    AssetKind, Color, ComponentLink, Document, LibraryData, Mode, ModeId, NewNode, NodeKind, Paint, Published, Style, StyleId,
    StyleValue, VarKind, VarValue, Variable, VariableCollection, VariableId, CollectionId,
};

use super::*;
use crate::Editor;

fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

struct Lib {
    doc: Document,
    button: NodeId,
    label: NodeId,
    style: StyleId,
    collection: CollectionId,
    light: ModeId,
}

/// A published library: component "Button" (a frame with a child rectangle "Label"), a
/// fill style "Brand" and a collection "Theme" with a colour "Primary" in mode "Light".
fn library() -> Lib {
    let mut doc = Document::new(7);
    let page = doc.first_page();
    let mut f = NewNode::new(NodeKind::Frame, "Button", Size::new(100.0, 40.0));
    f.transform = Affine::translate((500.0, 300.0));
    let button = doc.insert(page, 0, f).unwrap();
    doc.get_mut(button).unwrap().link = Some(ComponentLink::Main);
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "Label", Size::new(80.0, 20.0));
    r.fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0))];
    let label = doc.insert(button, 0, r).unwrap();
    let style = StyleId(doc.alloc_id());
    let (collection, light, var) = (CollectionId(doc.alloc_id()), ModeId(doc.alloc_id()), VariableId(doc.alloc_id()));
    let data = doc.data_mut();
    data.styles.insert(style, Style { id: style, name: "Brand".into(), value: StyleValue::Paint(vec![Paint::Solid(rgb(0.0, 0.0, 1.0))]), bindings: Default::default() });
    data.variables.push(VariableCollection {
        id: collection,
        name: "Theme".into(),
        modes: vec![Mode { id: light, name: "Light".into() }],
        variables: vec![Variable {
            id: var,
            name: "Primary".into(),
            kind: VarKind::Color,
            values: [(light, VarValue::Color(rgb(0.0, 1.0, 0.0)))].into(),
            aliases: Default::default(),
            scopes: Vec::new(),
        }],
    });
    data.library.published = Some(Published { id: "lib-ui".into(), name: "UI kit".into() });
    Lib { doc, button, label, style, collection, light }
}

fn consumer() -> Editor {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "Existing", Size::new(50.0, 50.0));
    n.fills = vec![Paint::Solid(rgb(0.5, 0.5, 0.5))];
    d.insert(page, 0, n).unwrap();
    Editor::new(d)
}

fn steps(ed: &mut Editor) -> usize {
    let mut n = 0;
    while ed.undo() {
        n += 1;
    }
    for _ in 0..n {
        ed.redo();
    }
    n
}

#[test]
fn assets_list_components_styles_and_collections_with_stable_hashes() {
    let lib = library();
    let assets = library_assets(&lib.doc);
    let kinds: Vec<(AssetKind, &str)> = assets.iter().map(|a| (a.kind, a.name.as_str())).collect();
    assert_eq!(kinds, [(AssetKind::Component, "Button"), (AssetKind::Style, "Brand"), (AssetKind::Collection, "Theme")]);
    assert_eq!(library_assets(&lib.doc), assets, "hashes are stable");
    // Moving the component in the library is not a change of the asset.
    let mut moved = lib.doc.clone();
    moved.get_mut(lib.button).unwrap().transform = Affine::translate((0.0, 0.0));
    assert_eq!(asset_hash(&moved, AssetKind::Component, lib.button), Some(assets[0].hash.clone()));
    assert_eq!(library_id(&lib.doc), Some("lib-ui"));
}

#[test]
fn importing_copies_with_a_link_back_in_one_step_each() {
    let lib = library();
    let mut ed = consumer();
    let c = ed.import_library_asset(&lib.doc, AssetKind::Component, lib.button).unwrap();
    let n = ed.doc().get(c).unwrap();
    assert_eq!((n.name.as_str(), n.link, n.children.len()), ("Button", Some(ComponentLink::Main), 1));
    assert_eq!(n.parent, Some(ed.current_page()));
    assert!(n.transform.translation().x >= 150.0, "placed right of the existing content: {:?}", n.transform);
    assert_eq!(ed.selection(), [c]);
    let s = ed.import_library_asset(&lib.doc, AssetKind::Style, lib.style.0).unwrap();
    assert_eq!(ed.doc().data().style(StyleId(s)).unwrap().name, "Brand");
    let k = ed.import_library_asset(&lib.doc, AssetKind::Collection, lib.collection.0).unwrap();
    assert_eq!(ed.doc().data().collection(CollectionId(k)).unwrap().variables[0].name, "Primary");
    assert_eq!(steps(&mut ed), 3);
    let imports = &ed.library().imports;
    assert_eq!(imports.len(), 3);
    assert_eq!((imports[0].library.as_str(), imports[0].source, imports[0].local), ("lib-ui", lib.button, c));
    // Again: the copy is reused, nothing new.
    assert_eq!(ed.import_library_asset(&lib.doc, AssetKind::Component, lib.button), Ok(c));
    assert_eq!(steps(&mut ed), 3);
    assert!(ed.library_changes(&lib.doc).is_empty());
    // Errors.
    let mut unpublished = lib.doc.clone();
    unpublished.data_mut().library = LibraryData::default();
    assert_eq!(ed.import_library_asset(&unpublished, AssetKind::Style, lib.style.0), Err(LibraryError::NotALibrary));
    assert_eq!(ed.import_library_asset(&lib.doc, AssetKind::Style, lib.button), Err(LibraryError::UnknownAsset));
    // Undo takes the copy and its record away together.
    ed.undo();
    ed.undo();
    ed.undo();
    assert!(ed.library().imports.is_empty() && ed.doc().get(c).is_none());
}

#[test]
fn library_changes_are_detected_and_update_all_is_one_step() {
    let mut lib = library();
    let mut ed = consumer();
    let c = ed.import_library_asset(&lib.doc, AssetKind::Component, lib.button).unwrap();
    let s = StyleId(ed.import_library_asset(&lib.doc, AssetKind::Style, lib.style.0).unwrap());
    let k = CollectionId(ed.import_library_asset(&lib.doc, AssetKind::Collection, lib.collection.0).unwrap());
    // An instance of the copy, and a layer bound to the copied variable.
    let inst = ed.create_instance(c, Point::new(0.0, 300.0)).unwrap();
    let local_var = ed.doc().data().collection(k).unwrap().variables[0].id;
    let existing = ed.doc().children(ed.current_page())[0];
    assert_eq!(ed.bind(&[existing], rf_model::BindField::Fill(0), local_var), Ok(1));
    let before = steps(&mut ed);
    // The library changes: the label turns black, the style red, the variable white, and a
    // new mode appears.
    lib.doc.get_mut(lib.label).unwrap().fills = vec![Paint::Solid(rgb(0.0, 0.0, 0.0))];
    let data = lib.doc.data_mut();
    data.styles.get_mut(&lib.style).unwrap().value = StyleValue::Paint(vec![Paint::Solid(rgb(1.0, 0.0, 0.0))]);
    let col = data.variables.iter_mut().find(|x| x.id == lib.collection).unwrap();
    col.variables[0].values.insert(lib.light, VarValue::Color(rgb(1.0, 1.0, 1.0)));
    let dark = ModeId(rf_model::NodeId { session: 7, seq: 999 });
    col.modes.push(Mode { id: dark, name: "Dark".into() });
    col.variables[0].values.insert(dark, VarValue::Color(rgb(0.1, 0.1, 0.1)));
    let changes = ed.library_changes(&lib.doc);
    let kinds: Vec<AssetKind> = changes.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [AssetKind::Component, AssetKind::Style, AssetKind::Collection]);
    let done = ed.update_from_libraries(&[&lib.doc]).unwrap();
    assert_eq!(done.len(), 3);
    assert_eq!(steps(&mut ed), before + 1, "one undo step");
    assert!(ed.library_changes(&lib.doc).is_empty());
    let d = ed.doc();
    let label = d.children(c)[0];
    assert_eq!(d.get(label).unwrap().fills, vec![Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(d.get(c).unwrap().link, Some(ComponentLink::Main), "the copy keeps its id");
    // The instance follows its main.
    let inst_label = d.children(inst)[0];
    assert_eq!(d.get(inst_label).unwrap().fills, vec![Paint::Solid(rgb(0.0, 0.0, 0.0))]);
    assert_eq!(d.data().style(s).unwrap().value, StyleValue::Paint(vec![Paint::Solid(rgb(1.0, 0.0, 0.0))]));
    let col = d.data().collection(k).unwrap();
    assert_eq!(col.modes.len(), 2);
    assert_eq!(col.variables[0].id, local_var, "variables keep their ids, bindings keep working");
    assert!(col.is_valid());
    assert_eq!(d.get(existing).unwrap().fills, vec![Paint::Solid(rgb(1.0, 1.0, 1.0))], "the bound layer takes the new value");
    // Undo restores everything at once.
    ed.undo();
    let d = ed.doc();
    assert_eq!(d.get(d.children(c)[0]).unwrap().fills, vec![Paint::Solid(rgb(1.0, 0.0, 0.0))]);
    assert_eq!(d.data().collection(k).unwrap().modes.len(), 1);
    assert_eq!(ed.library_changes(&lib.doc).len(), 3);
    // A dropped asset is reported, and left alone by an update.
    lib.doc.data_mut().styles.clear();
    let changes = ed.library_changes(&lib.doc);
    assert!(changes.iter().any(|c| c.kind == AssetKind::Style && c.removed && c.name == "Brand"));
    let done = ed.update_from_libraries(&[&lib.doc]).unwrap();
    assert!(done.iter().all(|c| !c.removed) && ed.doc().data().style(s).is_some());
}

#[test]
fn nested_library_instances_link_to_imported_copies_else_detach() {
    let mut lib = library();
    let page = lib.doc.first_page();
    // "Card" holds an instance of "Button".
    let mut f = NewNode::new(NodeKind::Frame, "Card", Size::new(200.0, 100.0));
    f.transform = Affine::translate((0.0, 500.0));
    let card = lib.doc.insert(page, 1, f).unwrap();
    lib.doc.get_mut(card).unwrap().link = Some(ComponentLink::Main);
    let inner = lib.doc.insert(card, 0, NewNode::new(NodeKind::Frame, "Button", Size::new(100.0, 40.0))).unwrap();
    lib.doc.get_mut(inner).unwrap().link = Some(ComponentLink::Instance { main: lib.button });
    let mut ed = consumer();
    let c1 = ed.import_library_asset(&lib.doc, AssetKind::Component, card).unwrap();
    let d = ed.doc();
    assert_eq!(d.get(d.children(c1)[0]).unwrap().link, None, "detached: Button was not imported");
    let mut ed = consumer();
    let b = ed.import_library_asset(&lib.doc, AssetKind::Component, lib.button).unwrap();
    let c2 = ed.import_library_asset(&lib.doc, AssetKind::Component, card).unwrap();
    let d = ed.doc();
    assert_eq!(d.get(d.children(c2)[0]).unwrap().link, Some(ComponentLink::Instance { main: b }));
}

#[test]
fn set_library_is_one_undoable_step() {
    let mut ed = consumer();
    let mut l = ed.library().clone();
    l.links.push(rf_model::LibraryLink { id: "lib-ui".into(), name: "UI kit".into(), path: "ui.rf".into() });
    assert!(ed.set_library(l.clone()));
    assert!(!ed.set_library(l), "unchanged");
    assert_eq!(ed.library().links.len(), 1);
    ed.undo();
    assert!(ed.library().links.is_empty());
}

#[test]
fn scripts_are_saved_as_one_undoable_step_and_checked() {
    let mut ed = consumer();
    let s = rf_model::Script { name: "Grid".into(), source: "[]".into() };
    assert!(ed.set_scripts(vec![s.clone()]));
    assert_eq!(ed.scripts(), std::slice::from_ref(&s));
    assert!(!ed.set_scripts(vec![rf_model::Script { name: String::new(), source: "[]".into() }]));
    ed.undo();
    assert!(ed.scripts().is_empty());
    // Saved and loaded.
    ed.redo();
    let text = serde_json::to_string(ed.doc()).unwrap();
    let back: Document = serde_json::from_str(&text).unwrap();
    assert_eq!(back.data().scripts, [s]);
    assert!(!serde_json::to_string(consumer().doc()).unwrap().contains("scripts"));
}
