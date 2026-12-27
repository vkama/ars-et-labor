//! Identidade visual. Tudo na interface usa as cores do tema, então mudar aqui muda o app todo.

use ars_core::settings::Appearance;
use gpui_kit::{
    component::{ActiveTheme as _, Theme, ThemeMode},
    *,
};

/// Vermelho reservado para "gravando"; não aparece em mais nada.
pub fn recording() -> Hsla {
    rgb(0xe5484d).into()
}

struct Chosen(Appearance);

impl Global for Chosen {}

pub fn choose(appearance: Appearance, window: &mut Window, cx: &mut App) {
    cx.set_global(Chosen(appearance));
    apply(window, cx);
}

pub fn apply(window: &mut Window, cx: &mut App) {
    let chosen = cx
        .try_global::<Chosen>()
        .map_or(Appearance::System, |c| c.0);
    match chosen {
        Appearance::System => Theme::sync_system_appearance(Some(window), cx),
        Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
    let dark = cx.theme().is_dark();
    let pick = |light: u32, night: u32| -> Hsla { rgb(if dark { night } else { light }).into() };

    let page = pick(0xfbfcfb, 0x121615);
    let side = pick(0xf1f4f2, 0x0d100f);
    let raised = pick(0xffffff, 0x1b2120);
    let ink = pick(0x17211e, 0xe4eae7);
    let soft = pick(0x66736e, 0x8b9893);
    let line = pick(0xe0e6e3, 0x27302d);
    let hover = pick(0xe6ebe8, 0x202726);
    let green = pick(0x0c7a69, 0x4fc3ae);
    let green_hover = pick(0x0a6a5b, 0x6ad0bd);

    Theme::update(cx, |theme| {
        theme.radius = px(8.);
        theme.radius_lg = px(14.);
        let c = &mut theme.colors;
        c.background = page;
        c.title_bar = page;
        c.title_bar_border = page;
        c.sidebar = side;
        c.sidebar_border = line;
        c.popover = raised;
        c.popover_foreground = ink;
        c.foreground = ink;
        c.muted = hover;
        c.muted_foreground = soft;
        c.border = line;
        c.accent = hover;
        c.accent_foreground = ink;
        c.primary = green;
        c.primary_hover = green_hover;
        c.primary_active = green_hover;
        c.primary_foreground = pick(0xffffff, 0x08201b);
        c.button_primary = green;
        c.button_primary_hover = green_hover;
        c.button_primary_active = green_hover;
        c.button_primary_foreground = pick(0xffffff, 0x08201b);
        c.caret = green;
        c.ring = green;
        c.selection = green.opacity(0.22);
        c.progress_bar = green;
    });
}
