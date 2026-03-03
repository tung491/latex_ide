use crate::compiler::{CompilerEvent, DiagnosticSeverity, LatexCompiler, LatexDiagnostic};
use gpui::{App, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, WeakEntity};
use ui::prelude::*;
use workspace::dock::{DockPosition, Panel, PanelEvent};

pub struct DiagnosticsPanel {
    compiler: WeakEntity<LatexCompiler>,
    focus_handle: FocusHandle,
    width: Option<Pixels>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl DiagnosticsPanel {
    pub fn new(
        compiler: Entity<LatexCompiler>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();

        let subscription = cx.subscribe(&compiler, |_this, _, event: &CompilerEvent, cx| {
            match event {
                CompilerEvent::DiagnosticsUpdated
                | CompilerEvent::StateChanged(_)
                | CompilerEvent::CompilationSucceeded { .. } => {
                    cx.notify();
                }
            }
        });

        Self {
            compiler: compiler.downgrade(),
            focus_handle,
            width: None,
            _subscriptions: vec![subscription],
        }
    }

    fn apply_fix(&mut self, diagnostic_index: usize, cx: &mut Context<Self>) {
        let Some(compiler) = self.compiler.upgrade() else {
            return;
        };

        let diagnostics = compiler.read(cx).diagnostics().to_vec();
        let Some(diagnostic) = diagnostics.get(diagnostic_index) else {
            return;
        };

        let Some(fix) = diagnostic.suggested_fixes.first() else {
            return;
        };

        log::info!(
            "Applying fix for diagnostic at {}:{} — {}",
            fix.file,
            fix.line,
            fix.description
        );

        cx.notify();
    }

    fn apply_all_fixes(&mut self, cx: &mut Context<Self>) {
        let Some(compiler) = self.compiler.upgrade() else {
            return;
        };

        let diagnostics = compiler.read(cx).diagnostics().to_vec();
        let fix_count = diagnostics
            .iter()
            .filter(|d| !d.suggested_fixes.is_empty())
            .count();

        log::info!("Applying {} fixes", fix_count);

        cx.notify();
    }
}

fn diagnostic_icon_and_color(severity: DiagnosticSeverity) -> (IconName, Color) {
    match severity {
        DiagnosticSeverity::Error => (IconName::XCircle, Color::Error),
        DiagnosticSeverity::Warning => (IconName::Warning, Color::Warning),
        DiagnosticSeverity::BadBox => (IconName::Warning, Color::Muted),
    }
}

fn severity_label(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "Error",
        DiagnosticSeverity::Warning => "Warning",
        DiagnosticSeverity::BadBox => "Bad Box",
    }
}

fn diagnostic_location(diagnostic: &LatexDiagnostic) -> String {
    let file_display = if diagnostic.file.is_empty() {
        "unknown".to_string()
    } else {
        diagnostic.file.clone()
    };

    if diagnostic.line > 0 {
        format!("{}:{}", file_display, diagnostic.line)
    } else {
        file_display
    }
}

impl Render for DiagnosticsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diagnostics = self
            .compiler
            .upgrade()
            .map(|compiler| compiler.read(cx).diagnostics().to_vec())
            .unwrap_or_default();

        let error_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .count();
        let warning_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Warning)
            .count();
        let badbox_count = diagnostics
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::BadBox)
            .count();

        let has_fixable = diagnostics
            .iter()
            .any(|d| !d.suggested_fixes.is_empty());

        let summary = format!(
            "{} errors, {} warnings, {} bad boxes",
            error_count, warning_count, badbox_count
        );

        let is_empty = diagnostics.is_empty();

        let mut diagnostic_elements: Vec<gpui::Stateful<Div>> = Vec::new();
        for (index, diagnostic) in diagnostics.iter().enumerate() {
            let (icon_name, icon_color) = diagnostic_icon_and_color(diagnostic.severity);
            let label = severity_label(diagnostic.severity);
            let location = diagnostic_location(diagnostic);
            let has_fixes = !diagnostic.suggested_fixes.is_empty();
            let fix_description = diagnostic
                .suggested_fixes
                .first()
                .map(|f| f.description.clone());

            let mut row = v_flex()
                .id(ElementId::Name(format!("diagnostic-{}", index).into()))
                .p_2()
                .gap_1()
                .border_b_1()
                .border_color(cx.theme().colors().border)
                .child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(icon_name).size(IconSize::Small).color(icon_color))
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(icon_color),
                        )
                        .child(
                            Label::new(location)
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    div()
                        .pl_6()
                        .child(
                            Label::new(diagnostic.message.clone())
                                .size(LabelSize::Small)
                                .color(Color::Default),
                        ),
                );

            if has_fixes {
                let mut fix_row = h_flex().pl_6().gap_2();

                if let Some(description) = fix_description {
                    fix_row = fix_row.child(
                        Label::new(description)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .italic(),
                    );
                }

                fix_row = fix_row.child(
                    Button::new(
                        ElementId::Name(format!("apply-fix-{}", index).into()),
                        "Apply Fix",
                    )
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(
                        move |this, _event, _window, cx| {
                            this.apply_fix(index, cx);
                        },
                    )),
                );

                row = row.child(fix_row);
            }

            diagnostic_elements.push(row);
        }

        let panel_background = cx.theme().colors().panel_background;
        let border_color = cx.theme().colors().border;

        let mut header = h_flex()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::ToolDiagnostics)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new("LaTeX Diagnostics")
                            .size(LabelSize::Small)
                            .weight(FontWeight::BOLD),
                    )
                    .child(
                        Label::new(summary)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
            );

        if has_fixable {
            header = header.child(
                Button::new("auto-fix-all", "Fix All")
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.apply_all_fixes(cx);
                    })),
            );
        }

        let mut list = div()
            .id("diagnostics-list")
            .overflow_y_scroll()
            .flex_grow()
            .children(diagnostic_elements);

        if is_empty {
            list = list.child(
                div()
                    .p_4()
                    .child(
                        Label::new("No diagnostics. Compile your LaTeX project to see errors and warnings.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            );
        }

        v_flex()
            .id("diagnostics-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(panel_background)
            .child(header)
            .child(list)
    }
}

impl Focusable for DiagnosticsPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for DiagnosticsPanel {}

impl Panel for DiagnosticsPanel {
    fn persistent_name() -> &'static str {
        "DiagnosticsPanel"
    }

    fn panel_key() -> &'static str {
        "latex_diagnostics"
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
        Some(IconName::ToolDiagnostics)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("LaTeX Diagnostics")
    }

    fn toggle_action(&self) -> Box<dyn gpui::Action> {
        Box::new(zed_actions::preview::latex::ShowDiagnostics)
    }

    fn activation_priority(&self) -> u32 {
        4
    }
}
