use crate::compiler::{CompilationState, LatexCompiler};
use crate::gutter_markers::LatexGutterMarkers;
use gpui::{CursorStyle, Entity, WeakEntity};
use ui::{CommonAnimationExt as _, Tooltip, prelude::*};
use workspace::{item::ItemHandle, StatusItemView};

pub struct LatexStatusIndicator {
    compiler: Option<WeakEntity<LatexCompiler>>,
    _subscription: Option<gpui::Subscription>,
    _gutter_markers: Option<Entity<LatexGutterMarkers>>,
}

impl LatexStatusIndicator {
    pub fn new() -> Self {
        Self {
            compiler: None,
            _subscription: None,
            _gutter_markers: None,
        }
    }

    pub fn set_compiler(
        &mut self,
        compiler: Entity<LatexCompiler>,
        cx: &mut Context<Self>,
    ) {
        self._subscription = Some(cx.subscribe(&compiler, |_this, _, _event, cx| {
            cx.notify();
        }));
        self.compiler = Some(compiler.downgrade());
    }

    pub fn set_gutter_markers(&mut self, gutter_markers: Entity<LatexGutterMarkers>) {
        self._gutter_markers = Some(gutter_markers);
    }
}

impl Render for LatexStatusIndicator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(compiler) = self.compiler.as_ref().and_then(|c| c.upgrade()) else {
            return h_flex().id("latex-status-indicator");
        };

        let compiler_read = compiler.read(cx);
        let state = compiler_read.state();
        let auto_enabled = compiler_read.auto_compile_enabled();

        let (icon_name, label_text, icon_color) = match state {
            CompilationState::Idle => {
                if auto_enabled {
                    (IconName::Check, "LaTeX", Color::Muted)
                } else {
                    (IconName::Check, "LaTeX (auto off)", Color::Muted)
                }
            }
            CompilationState::Compiling => {
                (IconName::ArrowCircle, "Compiling...", Color::Modified)
            }
            CompilationState::Success => {
                (IconName::Check, "Compiled", Color::Success)
            }
            CompilationState::Error => {
                (IconName::Warning, "Compile Error", Color::Error)
            }
        };

        let is_compiling = state == CompilationState::Compiling;

        let icon_element = {
            let icon = Icon::new(icon_name).size(IconSize::Small).color(icon_color);
            if is_compiling {
                icon.with_rotate_animation(2).into_any_element()
            } else {
                icon.into_any_element()
            }
        };

        h_flex()
            .id("latex-status-indicator")
            .gap_1p5()
            .child(icon_element)
            .child(Label::new(label_text).size(LabelSize::Small).color(icon_color))
            .cursor(CursorStyle::PointingHand)
            .tooltip(Tooltip::text("Click to show compile log"))
            .on_click(cx.listener(|this, _, window, cx| {
                if let Some(compiler) = this.compiler.as_ref().and_then(|c| c.upgrade()) {
                    let log = compiler.read(cx).compile_log().to_string();
                    if !log.is_empty() {
                        window.dispatch_action(
                            Box::new(zed_actions::preview::latex::ShowCompileLog),
                            cx,
                        );
                    }
                }
            }))
    }
}

impl StatusItemView for LatexStatusIndicator {
    fn set_active_pane_item(
        &mut self,
        _active_pane_item: Option<&dyn ItemHandle>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
