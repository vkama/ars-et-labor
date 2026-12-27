#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod theme;
mod workspace;

use gpui_kit::{component::TitleBar, *};
use workspace::Workspace;

fn main() -> anyhow::Result<()> {
    // `ars-et-labor mcp`: as mesmas funções para um cliente MCP, sem janela.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return ars_mcp::serve();
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            workspace::bind_keys(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1080.), px(740.)), cx)),
                window_min_size: Some(size(px(560.), px(420.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("Ars et Labor");
                let settings = ars_core::settings::Settings::load().unwrap_or_default();
                theme::choose(settings.appearance, window, cx);
                window.observe_window_appearance(theme::apply).detach();
                cx.new(|cx| Workspace::new(window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
