//! Application state shared by every widget, and the single entry point for edits.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use toml_edit::{Table, Value};
use umbriel_config_core::session::Session;
use umbriel_config_core::KeySegment;
pub use umbriel_settings_model::state::{Current, State};
pub use umbriel_settings_model::values::{display_name, literal};

pub type Ctx = Rc<Context>;

pub struct Context {
    this: Weak<Context>,
    pub state: RefCell<State>,
    /// Set while widgets are being refreshed from the model, so their change signals are ignored.
    pub updating: Cell<bool>,
    refreshers: RefCell<Vec<Box<dyn Fn()>>>,
    toasts: adw::ToastOverlay,
    on_changed: RefCell<Option<Box<dyn Fn()>>>,
    rebuild: RefCell<Option<Box<dyn Fn()>>>,
}

impl Context {
    pub fn new(state: State, toasts: adw::ToastOverlay) -> Ctx {
        Rc::new_cyclic(|this| Context {
            this: this.clone(),
            state: RefCell::new(state),
            updating: Cell::new(false),
            refreshers: RefCell::new(Vec::new()),
            toasts,
            on_changed: RefCell::new(None),
            rebuild: RefCell::new(None),
        })
    }

    /// Called after every successful edit (dirty indicators, banners).
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.on_changed.borrow_mut() = Some(Box::new(f));
    }

    /// Rebuilds the visible page; used after edits that add or remove rows.
    pub fn connect_rebuild(&self, f: impl Fn() + 'static) {
        *self.rebuild.borrow_mut() = Some(Box::new(f));
    }

    pub fn register_refresh(&self, f: impl Fn() + 'static) {
        self.refreshers.borrow_mut().push(Box::new(f));
    }

    pub fn clear_refreshers(&self) {
        self.refreshers.borrow_mut().clear();
    }

    pub fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(message).timeout(4).build());
    }

    pub fn set(&self, path: &[KeySegment], value: Value) {
        let result = self.state.borrow_mut().session.set(path, value);
        self.finish(result, false);
    }

    /// Like `set`, but for edits that change which rows exist.
    pub fn set_structural(&self, path: &[KeySegment], value: Value) {
        let result = self.state.borrow_mut().session.set(path, value);
        self.finish(result, true);
    }

    pub fn remove(&self, path: &[KeySegment]) {
        let result = self.state.borrow_mut().session.remove(path);
        self.finish(result, true);
    }

    pub fn append(&self, collection: &[KeySegment], entry: Table) {
        let result = self.state.borrow_mut().session.append(collection, entry);
        self.finish(result, true);
    }

    /// Runs `f` on the session and reports like an edit.
    pub fn edit(&self, structural: bool, f: impl FnOnce(&mut Session) -> Result<(), String>) {
        let result = f(&mut self.state.borrow_mut().session);
        self.finish(result, structural);
    }

    fn finish(&self, result: Result<(), String>, structural: bool) {
        if let Err(e) = result {
            self.toast(&e);
            // Put widgets back to what the model holds.
            self.refresh();
            return;
        }
        if structural {
            self.request_rebuild();
        } else {
            self.refresh();
        }
        if let Some(f) = self.on_changed.borrow().as_ref() {
            f();
        }
    }

    pub fn request_rebuild(&self) {
        // Rebuilding destroys the widget that is emitting the signal; do it from the main loop.
        let this = self.this.clone();
        gtk::glib::idle_add_local_once(move || {
            if let Some(ctx) = this.upgrade() {
                if let Some(f) = ctx.rebuild.borrow().as_ref() {
                    f();
                }
            }
        });
    }

    pub fn refresh(&self) {
        self.updating.set(true);
        for f in self.refreshers.borrow().iter() {
            f();
        }
        self.updating.set(false);
    }
}

pub fn current(ctx: &Context, path: &[KeySegment]) -> Current {
    ctx.state.borrow().current(path)
}
