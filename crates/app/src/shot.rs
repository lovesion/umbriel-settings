//! `--screenshot DIR`: renders every page to `DIR/NN-<page>.png` (the window) and
//! `DIR/NN-<page>-full.png` (the whole scrolled page), then quits.

use crate::app::Ctx;
use adw::prelude::*;
use gtk::{gdk, glib, graphene};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

fn capture(window: &adw::ApplicationWindow, widget: &gtk::Widget, file: &Path) -> Result<(), String> {
    let (width, height) = (widget.width() as f32, widget.height() as f32);
    let snapshot = gtk::Snapshot::new();
    snapshot.append_color(&gdk::RGBA::new(0.98, 0.98, 0.98, 1.0), &graphene::Rect::new(0.0, 0.0, width, height));
    gtk::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, width as f64, height as f64);
    let node = snapshot.to_node().ok_or("nothing was drawn")?;
    let renderer = window.renderer().ok_or("the window has no renderer")?;
    renderer.render_texture(node, None).save_to_png(file).map_err(|e| e.to_string())
}

/// The content of the widest scrolled area on screen: the current page, not the sidebar.
fn page_content(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if !widget.is_mapped() {
        return None;
    }
    let mut best = widget.downcast_ref::<gtk::Viewport>().and_then(|v| v.child());
    let mut child = widget.first_child();
    while let Some(w) = child {
        if let Some(found) = page_content(&w) {
            if best.as_ref().is_none_or(|b| found.width() > b.width()) {
                best = Some(found);
            }
        }
        child = w.next_sibling();
    }
    best
}

fn expand_all(widget: &gtk::Widget) {
    if let Some(expander) = widget.downcast_ref::<adw::ExpanderRow>() {
        expander.set_expanded(true);
    }
    let mut child = widget.first_child();
    while let Some(w) = child {
        expand_all(&w);
        child = w.next_sibling();
    }
}

pub fn run(ctx: Ctx, window: adw::ApplicationWindow, sidebar: gtk::ListBox, dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("{}: {e}", dir.display());
    }
    let ids: Rc<Vec<String>> = Rc::new(ctx.state.borrow().meta.page.iter().map(|p| p.id.clone()).collect());
    step(window, sidebar, dir, ids, 0);
}

fn step(window: adw::ApplicationWindow, sidebar: gtk::ListBox, dir: PathBuf, ids: Rc<Vec<String>>, index: usize) {
    if index >= ids.len() {
        window.application().inspect(|app| app.quit());
        return;
    }
    if let Some(row) = sidebar.row_at_index(index as i32) {
        sidebar.select_row(Some(&row));
    }
    // Show what collections contain, then give the page time to lay out and draw.
    glib::timeout_add_local_once(Duration::from_millis(300), {
        let window = window.clone();
        move || expand_all(window.upcast_ref())
    });
    glib::timeout_add_local_once(Duration::from_millis(900), move || {
        let name = format!("{:02}-{}", index + 1, ids[index]);
        let mut shots = vec![(dir.join(format!("{name}.png")), window.clone().upcast::<gtk::Widget>())];
        if let Some(content) = page_content(window.upcast_ref()) {
            shots.push((dir.join(format!("{name}-full.png")), content));
        }
        for (file, widget) in shots {
            match capture(&window, &widget, &file) {
                Ok(()) => println!("{}", file.display()),
                Err(e) => eprintln!("{}: {e}", file.display()),
            }
        }
        step(window, sidebar, dir, ids, index + 1);
    });
}
