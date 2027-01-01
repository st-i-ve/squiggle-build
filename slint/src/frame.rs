//! The window has no title bar of Windows. Moving, resizing and the three buttons still go through
//! Windows, so snapping to an edge and Win with the arrow keys work as everywhere.

use slint::ComponentHandle;
use slint::winit_030::{WinitWindowAccessor, winit};
use winit::dpi::PhysicalPosition;

use crate::ui::{App, Frame};
use crate::with_app;

pub fn connect(app: &App) {
    let frame = app.global::<Frame>();
    frame.set_bare(crate::win::in_browser());
    frame.on_drag(|| {
        with_app(|app| {
            app.window().with_winit_window(|window| drop(window.drag_window()));
        });
    });
    frame.on_menu(|| {
        with_app(|app| {
            app.window().with_winit_window(|window| {
                #[cfg(windows)]
                window.show_window_menu(PhysicalPosition::new(8, 36));
            });
        });
    });
    frame.on_minimise(|| {
        with_app(|app| app.window().set_minimized(true));
    });
    frame.on_maximise(|| {
        with_app(|app| {
            let window = app.window();
            window.set_maximized(!window.is_maximized());
        });
    });
    frame.on_close(|| {
        // The same way as Alt+F4, so that everything is saved first.
        with_app(|app| drop(app.window().dispatch_event_with_result(slint::platform::WindowEvent::CloseRequested)));
    });
}

/// After the window was made, and whenever its size changed.
pub fn resized(app: &App) {
    app.global::<Frame>().set_maximised(app.window().is_maximized());
}
