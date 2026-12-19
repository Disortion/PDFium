//! The Android file browser, drawn with glass.
//!
//! The classic interface has its own in-app browser (`crate::ui::filepicker`,
//! egui); this is the glass edition. Both share that module's directory
//! scanning and `crate::storage`'s permission handling, so they list the
//! same folders.

use std::path::PathBuf;

use rust_glass::prelude::*;
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};

use crate::ui::filepicker::{list_dir, Entry};

/// A browser sheet over the interface, for picking a PDF. `show` draws it
/// every frame; the glass app drops it when it picked a file or the user
/// backed out ([`Browser::closed`]).
pub struct Browser {
    dir: PathBuf,
    entries: Vec<Entry>,
    problem: Option<String>,
    closed: bool,
}

impl Browser {
    /// Opens in the start folder, like the egui picker (Download).
    pub fn open() -> Self {
        let mut browser = Self {
            dir: crate::storage::start_dir(),
            entries: Vec::new(),
            problem: None,
            closed: false,
        };
        browser.rescan();
        log::info!(
            "glass: browser opened in {} — {} entries, storage access {}",
            browser.dir.display(),
            browser.entries.len(),
            crate::storage::has_access()
        );
        browser
    }

    /// Whether the user backed out without picking anything.
    pub fn closed(&self) -> bool {
        self.closed
    }

    fn rescan(&mut self) {
        match list_dir(&self.dir) {
            Ok(entries) => {
                self.entries = entries;
                self.problem = None;
            }
            Err(e) => {
                self.entries.clear();
                self.problem = Some(format!("{}: {e}", self.dir.display()));
            }
        }
    }

    fn go(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.rescan();
    }

    /// Draws the sheet; returns the PDF the user picked, if any.
    pub fn show(&mut self, ctx: &mut Context) -> Option<PathBuf> {
        let screen = ctx.screen;
        // A dim scrim that swallows every touch, so nothing below reacts
        // while the browser is up.
        let layer = ctx.layer(Id::new("glass-browser"), Order::Modal);
        ctx.interact(
            Id::new("glass-browser-block"),
            screen,
            Rect::EVERYTHING,
            layer,
            Sense::Click,
        );

        let inset = 12.0;
        let top = inset + 44.0;
        let rect = Rect::from_min_size(
            vec2(inset, top),
            vec2(
                (screen.width() - inset * 2.0).max(120.0),
                (screen.height() - top - inset).max(120.0),
            ),
        );

        let entries = self.entries.clone();
        let dir_name = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".into());
        let problem = self.problem.clone();
        let has_access = crate::storage::has_access();
        let mut picked = None;
        let mut enter: Option<PathBuf> = None;
        let mut up = false;
        let mut closed = false;

        Panel::new("glass-browser-panel", rect)
            .order(Order::Modal)
            .padding(12.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.icon_button(Icon::ChevronLeft).clicked() {
                        up = true;
                    }
                    ui.strong(&dir_name);
                    if ui.icon_button(Icon::Close).clicked() {
                        closed = true;
                    }
                });
                ui.space(4.0);
                if !has_access {
                    ui.space(10.0);
                    ui.heading("Storage access");
                    ui.space(6.0);
                    ui.secondary(
                        "ButterPDF needs access to the device's files to list \
                         PDFs. Grant it in Settings; this screen notices on \
                         its own.",
                    );
                    ui.space(10.0);
                    if ui.prominent_button("Open Settings").clicked() {
                        crate::platform_android::request_storage_access();
                    }
                } else if let Some(problem) = &problem {
                    ui.space(8.0);
                    ui.secondary(problem);
                } else {
                    // A finger drag scrolls the list; there is no wheel.
                    let (down, origin, delta) = {
                        let input = &ui.ctx.input;
                        (input.down, input.press_origin, input.delta)
                    };
                    let in_list = origin.y > rect.min.y + 48.0
                        && origin.x > rect.min.x
                        && origin.x < rect.max.x;
                    if down && in_list {
                        let off = scroll_offset(ui, "browser-list");
                        set_scroll_offset(ui, "browser-list", off - vec2(0.0, delta.y));
                    }
                    ScrollArea::new().id("browser-list").show(ui, |ui| {
                        ui.vertical(ui.available_width(), |ui| {
                            for e in &entries {
                                let button = if e.is_dir {
                                    Button::new(&e.name).icon(Icon::Folder)
                                } else {
                                    Button::new(&e.name)
                                };
                                let row = ui.add(button);
                                log::info!(
                                    "glass rect browser-row {:.0},{:.0},{:.0},{:.0} {}",
                                    row.rect.min.x,
                                    row.rect.min.y,
                                    row.rect.width(),
                                    row.rect.height(),
                                    e.name
                                );
                                if row.clicked() {
                                    if e.is_dir {
                                        enter = Some(e.path.clone());
                                    } else {
                                        picked = Some(e.path.clone());
                                    }
                                }
                            }
                            if entries.is_empty() {
                                ui.space(8.0);
                                ui.caption("No PDFs in this folder.");
                            }
                        });
                    });
                }
            });

        if let Some(path) = picked {
            return Some(path);
        }
        if let Some(dir) = enter {
            self.go(dir);
        } else if up {
            match self.dir.parent() {
                Some(parent) if parent != self.dir => self.go(parent.to_path_buf()),
                _ => closed = true,
            }
        }
        if closed {
            self.closed = true;
        }
        None
    }
}
