//! Page tools: list the pages, switch the current page, add one.

use crate::{check_name, err, format_id, parse_id, AddPageParams, Ctx, PageOut, PagesOut, SetPageParams, ToolError, ToolResult};

impl Ctx<'_> {
    pub fn list_pages(&self) -> PagesOut {
        let current = self.ed.current_page();
        PagesOut { pages: self.ed.pages().into_iter().map(|(id, name)| PageOut { id: format_id(id), name, current: id == current }).collect() }
    }

    /// Makes page `id` current (clears the selection; in the app the user sees it). Not an
    /// undo step.
    pub fn set_page(&mut self, p: &SetPageParams) -> ToolResult<PagesOut> {
        let id = parse_id(&p.id)?;
        if !self.doc().is_page(id) {
            return err(format!("{} is not a page", p.id), "list_pages gives the page ids");
        }
        if self.user_busy || self.ed.is_dragging() {
            return err("the user is dragging on the canvas right now", "wait a moment and retry the call");
        }
        self.ed.set_current_page(id);
        Ok(self.list_pages())
    }

    /// Adds a page after the last one and makes it current. One undo step.
    pub fn add_page(&mut self, p: &AddPageParams) -> ToolResult<PagesOut> {
        let name = p.name.as_deref().map(check_name).transpose()?;
        self.edit("Add page", |s| {
            s.ed.add_page(name.as_deref()).ok_or_else(|| ToolError::new("the document has the most pages allowed", "delete a page in the app first"))?;
            Ok(())
        })?;
        Ok(self.list_pages())
    }
}
