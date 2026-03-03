use crate::compiler::{CompilerEvent, LatexCompiler};
use gpui::{App, Entity, EventEmitter, FocusHandle, Focusable, WeakEntity};
use ui::prelude::*;
use workspace::dock::{DockPosition, Panel, PanelEvent};

pub struct CompileLogPanel {
    compiler: WeakEntity<LatexCompiler>,
    focus_handle: FocusHandle,
    width: Option<Pixels>,
    _subscription: gpui::Subscription,
}

impl CompileLogPanel {
    pub fn new(
        compiler: Entity<LatexCompiler>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let subscription = cx.subscribe(&compiler, |_this, _, _event: &CompilerEvent, cx| {
            cx.notify();
        });

        Self {
            compiler: compiler.downgrade(),
            focus_handle,
            width: None,
            _subscription: subscription,
        }
    }
}

impl Render for CompileLogPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let log_content = self
            .compiler
            .upgrade()
            .map(|compiler| compiler.read(cx).compile_log().to_string())
            .unwrap_or_else(|| "No compilation output yet.".to_string());

        v_flex()
            .id("compile-log-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .p_2()
            .bg(cx.theme().colors().panel_background)
            .child(
                div()
                    .id("compile-log-content")
                    .text_sm()
                    .font_family("monospace")
                    .text_color(cx.theme().colors().text)
                    .overflow_y_scroll()
                    .size_full()
                    .child(log_content),
            )
    }
}

impl Focusable for CompileLogPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for CompileLogPanel {}

impl Panel for CompileLogPanel {
    fn persistent_name() -> &'static str {
        "CompileLogPanel"
    }

    fn panel_key() -> &'static str {
        "compile_log"
    }

    fn position(&self, _window: &Window, _cx: &App) -> DockPosition {
        DockPosition::Bottom
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Bottom | DockPosition::Right)
    }

    fn set_position(
        &mut self,
        _position: DockPosition,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn size(&self, _window: &Window, _cx: &App) -> Pixels {
        self.width.unwrap_or(px(300.0))
    }

    fn set_size(
        &mut self,
        size: Option<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.width = size;
    }

    fn icon(&self, _window: &Window, _cx: &App) -> Option<IconName> {
        Some(IconName::FileCode)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("LaTeX Compile Log")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(zed_actions::preview::latex::ShowCompileLog)
    }

    fn activation_priority(&self) -> u32 {
        3
    }
}
