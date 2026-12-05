use super::*;
use kurbo::{Affine, Size};
use rf_model::{GridKind, LayoutGrid, NewNode, NodeKind};

fn rect_node(doc: &mut Document, parent: NodeId, r: Rect) -> NodeId {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(r.width(), r.height()));
    n.transform = Affine::translate((r.x0, r.y0));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn frame(doc: &mut Document, r: Rect) -> NodeId {
    let mut n = NewNode::new(NodeKind::Frame, "f", Size::new(r.width(), r.height()));
    n.transform = Affine::translate((r.x0, r.y0));
    let i = doc.children(doc.first_page()).len();
    doc.insert(doc.first_page(), i, n).unwrap()
}

fn xs(t: &SnapTargets) -> Vec<f64> {
    t.x.iter().map(|t| t.pos).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn targets_are_siblings_and_frame_edges_minus_dragged_hidden_and_offscreen() {
    let mut d = Document::new(1);
    let f = frame(&mut d, Rect::new(0.0, 0.0, 1000.0, 800.0));
    let dragged = rect_node(&mut d, f, Rect::new(10.0, 10.0, 20.0, 20.0));
    let _inner = rect_node(&mut d, dragged, Rect::new(12.0, 12.0, 14.0, 14.0)); // a descendant
    rect_node(&mut d, f, Rect::new(100.0, 100.0, 150.0, 200.0));
    let hidden = rect_node(&mut d, f, Rect::new(300.0, 300.0, 310.0, 310.0));
    d.get_mut(hidden).unwrap().visible = false;
    let far = rect_node(&mut d, f, Rect::new(900.0, 700.0, 950.0, 750.0));
    // A node in another frame is not a sibling.
    let other = frame(&mut d, Rect::new(2000.0, 0.0, 2100.0, 100.0));
    rect_node(&mut d, other, Rect::new(2010.0, 10.0, 2020.0, 20.0));

    let t = collect_targets(&d, f, &[dragged], None);
    assert_eq!(xs(&t), vec![0.0, 500.0, 1000.0, 100.0, 125.0, 150.0, 900.0, 925.0, 950.0]);
    assert_eq!(t.y.iter().map(|t| t.pos).collect::<Vec<_>>(), vec![0.0, 400.0, 800.0, 100.0, 150.0, 200.0, 700.0, 725.0, 750.0]);
    assert_eq!(t.boxes.len(), 2, "the frame's own box is not a spacing box");
    assert_eq!(t.x[3].span, Some((100.0, 200.0)), "a line carries its node's extent");
    // Outside the visible area: dropped.
    let t = collect_targets(&d, f, &[dragged], Some(Rect::new(0.0, 0.0, 400.0, 400.0)));
    assert!(!xs(&t).contains(&900.0), "{:?}", xs(&t));
    assert!(xs(&t).contains(&125.0));
    let _ = far;
    // Top level: the root has no edges; artboards are siblings.
    let t = collect_targets(&d, d.first_page(), &[other], None);
    assert_eq!(xs(&t), vec![0.0, 500.0, 1000.0]);
    // A rotated sibling counts by its world bounding box.
    let mut d = Document::new(1);
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "rot", Size::new(10.0, 10.0));
    n.transform = Affine::translate((50.0, 0.0)) * Affine::rotate(std::f64::consts::FRAC_PI_4);
    d.insert(d.first_page(), 0, n).unwrap();
    let t = collect_targets(&d, d.first_page(), &[], None);
    let h = 10.0 / std::f64::consts::SQRT_2;
    assert!(near(t.x[0].pos, 50.0 - h) && near(t.x[2].pos, 50.0 + h), "{:?}", xs(&t));
}

#[test]
fn nearest_target_wins_per_axis_independently() {
    let mut t = SnapTargets::default();
    t.add_box(Rect::new(100.0, 0.0, 200.0, 50.0));
    t.add_guide(Guide { axis: GuideAxis::Y, position: 303.0 });
    // The box spans 97..147 (centre 122); targets 100, 150, 200: 97 -> 100 and 147 -> 150
    // are both +3, so both lines are drawn.
    let m = Rect::new(97.0, 299.0, 147.0, 309.0);
    let s = snap_rect(m, Edges::ALL, Edges::ALL, &t, 5.0, false);
    assert!(s.x && s.y);
    assert!(near(s.offset.x, 3.0), "{s:?}");
    // Y: top 299 -> 303 (+4) vs middle 304 -> 303 (-1): the middle wins.
    assert!(near(s.offset.y, -1.0), "{s:?}");
    // Both x lines (100 and 150) are drawn, spanning the sibling and the moved box.
    let v: Vec<&Line> = s.lines.iter().filter(|l| near(l.p0.x, l.p1.x)).collect();
    assert_eq!(v.len(), 2, "{:?}", s.lines);
    assert!(v.iter().all(|l| near(l.p0.y, 0.0) && near(l.p1.y, 308.0)), "{v:?}");
    // The guide line spans the moved box only.
    let h = s.lines.iter().find(|l| near(l.p0.y, l.p1.y)).unwrap();
    assert!(near(h.p0.y, 303.0) && near(h.p0.x, 100.0) && near(h.p1.x, 150.0), "{h:?}");
    // Out of range on X: no X snap, Y still snaps.
    let s = snap_rect(m + Vec2::new(60.0, 0.0), Edges::ALL, Edges::ALL, &t, 5.0, false);
    assert!(!s.x && s.y && s.offset.x == 0.0);
}

#[test]
fn threshold_scales_with_zoom() {
    assert!(near(snap_threshold(1.0), 5.0));
    assert!(near(snap_threshold(2.0), 2.5));
    assert!(near(snap_threshold(0.1), 50.0));
    assert_eq!(snap_threshold(0.0), 0.0);
    let mut t = SnapTargets::default();
    t.add_guide(Guide { axis: GuideAxis::X, position: 104.0 });
    let m = Rect::new(100.0, 0.0, 101.0, 1.0);
    // 4 world units away: snaps at zoom 1 (4 px), not at zoom 2 (8 px).
    assert!(snap_rect(m, Edges::LO, Edges::NONE, &t, snap_threshold(1.0), false).x);
    assert!(!snap_rect(m, Edges::LO, Edges::NONE, &t, snap_threshold(2.0), false).x);
}

#[test]
fn resize_snaps_only_the_dragged_edge() {
    let mut t = SnapTargets::default();
    t.add_guide(Guide { axis: GuideAxis::X, position: 52.0 });
    t.add_guide(Guide { axis: GuideAxis::X, position: 198.0 });
    let m = Rect::new(50.0, 0.0, 196.0, 10.0);
    // Dragging the right edge: 196 -> 198; the left edge (2 from 52, nearer) is ignored.
    let s = snap_rect(m, Edges::HI, Edges::NONE, &t, 5.0, false);
    assert!(near(s.offset.x, 2.0) && !s.y, "{s:?}");
    let s = snap_rect(m, Edges::LO, Edges::NONE, &t, 5.0, false);
    assert!(near(s.offset.x, 2.0), "{s:?}");
    assert!(near(s.lines[0].p0.x, 52.0));
    assert!(!snap_rect(m, Edges::NONE, Edges::NONE, &t, 5.0, false).x);
}

#[test]
fn equal_spacing_in_a_row_and_a_column() {
    // Two 20x20 boxes in a row with a 30 gap; the dragged 20x20 box.
    let mut t = SnapTargets { boxes: vec![Rect::new(0.0, 0.0, 20.0, 20.0), Rect::new(50.0, 0.0, 70.0, 20.0)], ..Default::default() };
    let sq = |x: f64, y: f64| Rect::new(x, y, x + 20.0, y + 20.0);
    // After the pair: 70 + 30 = 100. Dragged at 97 snaps to 100.
    let s = snap_rect(sq(97.0, 0.0), Edges::ALL, Edges::NONE, &t, 5.0, true);
    assert!(near(s.offset.x, 3.0), "{s:?}");
    assert_eq!(s.gaps.len(), 2);
    assert!(s.gaps.iter().all(|g| near(g.value, 30.0)), "{:?}", s.gaps);
    assert!(near(s.gaps[1].line.p0.x, 70.0) && near(s.gaps[1].line.p1.x, 100.0));
    assert!(near(s.gaps[0].line.p0.y, 10.0), "marker at the shared middle");
    // Before the pair: -30 - 20 = -50.
    let s = snap_rect(sq(-48.0, 0.0), Edges::ALL, Edges::NONE, &t, 5.0, true);
    assert!(near(s.offset.x, -2.0), "{s:?}");
    // Between two boxes 100 apart: equal 40 gaps.
    t.boxes = vec![Rect::new(0.0, 0.0, 20.0, 20.0), Rect::new(120.0, 0.0, 140.0, 20.0)];
    let s = snap_rect(sq(58.0, 5.0), Edges::ALL, Edges::NONE, &t, 5.0, true);
    assert!(near(s.offset.x, 2.0), "{s:?}");
    assert!(s.gaps.iter().all(|g| near(g.value, 40.0)));
    // Not in the row (no vertical overlap): no spacing snap.
    assert!(!snap_rect(sq(58.0, 50.0), Edges::ALL, Edges::NONE, &t, 5.0, true).x);
    // Spacing off: nothing.
    assert!(!snap_rect(sq(58.0, 5.0), Edges::ALL, Edges::NONE, &t, 5.0, false).x);
    // A column works the same way.
    t.boxes = vec![Rect::new(0.0, 0.0, 20.0, 20.0), Rect::new(0.0, 50.0, 20.0, 70.0)];
    let s = snap_rect(sq(0.0, 104.0), Edges::NONE, Edges::ALL, &t, 5.0, true);
    assert!(s.y && near(s.offset.y, -4.0), "{s:?}");
    assert!(s.gaps.iter().all(|g| near(g.value, 30.0) && near(g.line.p0.x, 10.0)), "{:?}", s.gaps);
}

#[test]
fn alignment_wins_a_tie_with_spacing() {
    let mut t = SnapTargets::default();
    t.add_box(Rect::new(0.0, 0.0, 20.0, 20.0));
    t.add_box(Rect::new(50.0, 0.0, 70.0, 20.0));
    t.add_guide(Guide { axis: GuideAxis::X, position: 100.0 });
    let s = snap_rect(Rect::new(98.0, 0.0, 118.0, 20.0), Edges::ALL, Edges::ALL, &t, 5.0, true);
    assert!(near(s.offset.x, 2.0));
    assert!(s.gaps.is_empty() && !s.lines.is_empty());
}

#[test]
fn measurements_for_separated_overlapping_and_contained_boxes() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    // Apart on X, sharing y 50..100.
    let m = measure(a, Rect::new(130.0, 50.0, 200.0, 150.0));
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].line, Line::new((100.0, 75.0), (130.0, 75.0)));
    assert!(near(m[0].value, 30.0));
    // Apart on both axes: two gaps.
    let m = measure(a, Rect::new(150.0, 120.0, 200.0, 200.0));
    let vals: Vec<f64> = m.iter().map(|m| m.value).collect();
    assert_eq!(vals, vec![50.0, 20.0]);
    // Contained (the parent): four distances to the inner box's middle lines.
    let parent = Rect::new(-10.0, -20.0, 130.0, 160.0);
    let m = measure(a, parent);
    let vals: Vec<f64> = m.iter().map(|m| m.value).collect();
    assert_eq!(vals, vec![10.0, 30.0, 20.0, 60.0]);
    assert_eq!(m[0].line, Line::new((-10.0, 50.0), (0.0, 50.0)));
    assert_eq!(m[2].line, Line::new((50.0, -20.0), (50.0, 0.0)));
    // The other way round (selection contains the other box) gives the same distances.
    let vals: Vec<f64> = measure(parent, a).iter().map(|m| m.value).collect();
    assert_eq!(vals, vec![10.0, 30.0, 20.0, 60.0]);
    // Overlapping: matching edges; equal edges give no line.
    let m = measure(a, Rect::new(40.0, 0.0, 140.0, 100.0));
    let vals: Vec<f64> = m.iter().map(|m| m.value).collect();
    assert_eq!(vals, vec![40.0, 40.0]);
}

#[test]
fn ruler_steps_follow_1_2_5_over_six_orders_of_zoom() {
    let mut z = 0.001;
    while z <= 1000.0 {
        let s = ruler_step(z, 50.0);
        let px = s * z;
        assert!((50.0 * (1.0 - 1e-9)..125.0 + 1e-6).contains(&px), "zoom {z}: step {s} is {px} px");
        let lead = s / 10f64.powf(s.log10().floor());
        assert!([1.0, 2.0, 5.0].iter().any(|l| (lead - l).abs() < 1e-6), "zoom {z}: step {s}");
        z *= 1.37;
    }
    assert_eq!(ruler_step(1.0, 50.0), 50.0);
    assert_eq!(ruler_step(1.0, 100.0), 100.0);
    assert_eq!(ruler_step(2.0, 50.0), 50.0);
    assert_eq!(ruler_step(0.5, 50.0), 100.0);
    assert_eq!(ruler_step(256.0, 50.0), 0.2);
    assert_eq!(ruler_step(f64::NAN, 50.0), 1.0);
}

#[test]
fn grid_lines_fill_the_frame() {
    let mut t = SnapTargets::default();
    t.add_grid(Rect::new(10.0, 0.0, 50.0, 25.0), &LayoutGrid::default());
    assert_eq!(xs(&t), vec![20.0, 30.0, 40.0]);
    assert_eq!(t.y.iter().map(|t| t.pos).collect::<Vec<_>>(), vec![10.0, 20.0]);
    t.add_grid(Rect::new(0.0, 0.0, 1e9, 10.0), &LayoutGrid { cell: 1.0, ..Default::default() });
    assert_eq!(t.len(), 5, "an absurdly dense grid is ignored");
}

#[test]
fn column_and_row_grids_snap_to_both_edges_of_each_track() {
    let mut t = SnapTargets::default();
    let cols = LayoutGrid { count: Some(2), gutter: 20.0, ..LayoutGrid::tracks_of(GridKind::Columns) };
    t.add_grid(Rect::new(100.0, 0.0, 220.0, 50.0), &cols);
    assert_eq!(xs(&t), vec![100.0, 150.0, 170.0, 220.0]);
    assert!(t.y.is_empty());
    let rows = LayoutGrid { count: Some(2), gutter: 0.0, margin: 10.0, ..LayoutGrid::tracks_of(GridKind::Rows) };
    t.add_grid(Rect::new(100.0, 0.0, 220.0, 50.0), &rows);
    assert_eq!(t.y.iter().map(|t| t.pos).collect::<Vec<_>>(), vec![10.0, 25.0, 25.0, 40.0]);
    let s = snap_rect(Rect::new(151.0, 3.0, 191.0, 12.0), Edges::ALL, Edges::ALL, &t, 2.0, false);
    assert_eq!((s.x, s.y), (true, true));
    assert_eq!(Rect::new(151.0, 3.0, 191.0, 12.0) + s.offset, Rect::new(150.0, 1.0, 190.0, 10.0));
}

/// 5,000 siblings. The app collects targets once when a drag starts and snaps on every
/// pointer move, so the per-move budget (2 ms) applies to `snap_rect`; collecting gets a
/// one-off budget of 20 ms. Timed only in release builds (debug timing is meaningless);
/// every build checks the target count is linear in the node count.
#[test]
fn five_thousand_nodes_fit_the_budget() {
    use std::time::{Duration, Instant};
    let mut d = Document::new(1);
    let root = d.first_page();
    for i in 0..5000 {
        let (x, y) = ((i % 100) as f64 * 30.0, (i / 100) as f64 * 30.0);
        rect_node(&mut d, root, Rect::new(x, y, x + 20.0, y + 20.0));
    }
    let dragged = [d.children(root)[0]];
    let m = Rect::new(1503.0, 752.0, 1523.0, 772.0);
    let t = collect_targets(&d, root, &dragged, None);
    assert_eq!(t.len(), 6 * 4999);
    let s = snap_rect(m, Edges::ALL, Edges::ALL, &t, 5.0, true);
    assert!(s.x && s.y);
    if !cfg!(debug_assertions) {
        let time = |f: &dyn Fn()| {
            let start = Instant::now();
            for _ in 0..20 {
                f();
            }
            start.elapsed() / 20
        };
        let collect = time(&|| _ = std::hint::black_box(collect_targets(&d, root, &dragged, None)));
        let snap = time(&|| _ = std::hint::black_box(snap_rect(m, Edges::ALL, Edges::ALL, &t, 5.0, true)));
        println!("5,000 nodes: collect {collect:?} once per drag, snap {snap:?} per pointer move");
        assert!(snap < Duration::from_millis(2), "{snap:?}");
        assert!(collect < Duration::from_millis(20), "{collect:?}");
    }
}
