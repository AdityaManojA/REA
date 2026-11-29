//! The view tools of the running app: what the user is looking at, and moving the view.

use kurbo::{Point, Rect, Vec2};
use rf_scene::Viewport;

use crate::{check_count, check_range, coord, err, to_bounds, Ctx, FitAll, FitIn, SetViewportParams, ToolError, ToolResult, ViewHost, ViewportOut, MAX_SELECT_IDS};

/// Zoom range of the app's canvas.
const ZOOM_RANGE: (f64, f64) = (0.02, 256.0);

fn no_view() -> ToolError {
    ToolError::new("there is no canvas view here", "view tools work only with the running app")
}

fn describe(v: &ViewHost) -> ViewportOut {
    let (a, b) = (v.view.screen_to_world(v.canvas.origin()), v.view.screen_to_world(Point::new(v.canvas.x1, v.canvas.y1)));
    ViewportOut {
        visible: to_bounds(Rect::from_points(a, b)),
        zoom: crate::round3(v.view.zoom),
        canvas_w: crate::round3(v.canvas.width()),
        canvas_h: crate::round3(v.canvas.height()),
    }
}

impl Ctx<'_> {
    pub fn get_viewport(&mut self) -> ToolResult<ViewportOut> {
        self.host.view().map(|v| describe(&v)).ok_or_else(no_view)
    }

    /// Moves the view (not an undo step: the document does not change).
    pub fn set_viewport(&mut self, p: &SetViewportParams) -> ToolResult<ViewportOut> {
        let explicit = p.x.is_some() || p.y.is_some() || p.zoom.is_some();
        if p.fit.is_some() == explicit {
            return err("pass either fit, or any of x, y, zoom", "e.g. {\"fit\":\"all\"}, {\"fit\":[\"1:5\"]} or {\"x\":400,\"y\":300,\"zoom\":1}");
        }
        let target = match &p.fit {
            Some(FitIn::All(FitAll::All)) => Some(
                rf_scene::draw_order_in(self.doc(), self.ed.current_page())
                    .into_iter()
                    .filter_map(|id| rf_scene::world_bounds(self.doc(), id))
                    .reduce(|a, b| a.union(b))
                    .ok_or_else(|| ToolError::new("the document is empty", "create something first"))?,
            ),
            Some(FitIn::Ids(ids)) => {
                check_count("fit", ids.len(), MAX_SELECT_IDS)?;
                let mut r: Option<Rect> = None;
                for s in ids {
                    let id = self.node(s, false)?;
                    if let Some(b) = rf_scene::world_bounds(self.doc(), id) {
                        r = Some(r.map_or(b, |r| r.union(b)));
                    }
                }
                Some(r.ok_or_else(|| ToolError::new("those nodes have no bounds", "pass visible nodes"))?)
            }
            None => None,
        };
        let x = p.x.map(|v| coord("x", v)).transpose()?;
        let y = p.y.map(|v| coord("y", v)).transpose()?;
        let zoom = p.zoom.map(|z| check_range("zoom", z, ZOOM_RANGE.0, ZOOM_RANGE.1)).transpose()?;
        let v = self.host.view().ok_or_else(no_view)?;
        match target {
            Some(b) => {
                let fitted = (v.fit)(b, v.canvas).ok_or_else(|| ToolError::new("the canvas has no size yet", "retry in a moment"))?;
                *v.view = fitted;
            }
            None => {
                let centre = v.canvas.center();
                let now = v.view.screen_to_world(centre);
                let zoom = zoom.unwrap_or(v.view.zoom);
                let world = Point::new(x.unwrap_or(now.x), y.unwrap_or(now.y));
                *v.view = Viewport { pan: Vec2::new(centre.x - world.x * zoom, centre.y - world.y * zoom), zoom };
            }
        }
        Ok(describe(&v))
    }
}
