use std::{borrow::Cow, time::Duration};

use gpui::{
    App, AppContext, Application, Bounds, Context, Div, Entity, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_component::{
    Disableable, IndexPath, Root, Sizable, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    select::{Select, SelectItem, SelectState},
};

use crate::{
    native::{self, Run, STOP_SHORTCUT, Target},
    settings::{self, Settings, UNITS},
};

const APP_TITLE: &str = concat!("Random Utils v", env!("CARGO_PKG_VERSION"));
const BUILD_DETAILS: &str = concat!(
    "About · v",
    env!("CARGO_PKG_VERSION"),
    " · Built ",
    env!("RANDOM_UTILS_BUILD_DATE")
);
const AUTHOR_URL: &str = "https://chinoman10.com/";
const MUTED: u32 = 0xaebccc;

struct Icons;

impl gpui::AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let lines = match path {
            "icons/chevron-down.svg" => "M6 9l6 6 6-6",
            "icons/check.svg" => "M5 12l4 4 10-10",
            "icons/inbox.svg" => "M3 15l3-9h12l3 9v5H3z M3 15h6l1 2h4l1-2h6",
            _ => return Ok(None),
        };
        Ok(Some(Cow::Owned(format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><path d='{lines}' fill='none' stroke='black' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'/></svg>"
        ).into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub(crate) fn launch() {
    Application::new().with_assets(Icons).run(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(654.), px(680.)),
                    cx,
                ))),
                window_min_size: Some(size(px(560.), px(660.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| RandomUtils::new(window, cx));
                let closing = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = closing.update(cx, |view, _| drop(view.run.take()));
                    true
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        if let Err(error) = opened {
            let message: Vec<u16> = format!("Could not open Random Utils: {error}")
                .encode_utf16()
                .chain([0])
                .collect();
            let title: Vec<u16> = APP_TITLE.encode_utf16().chain([0]).collect();
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR,
                );
            }
            cx.quit();
            return;
        }
        cx.on_window_closed(|cx| cx.quit()).detach();
    });
}

impl SelectItem for Target {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.title.clone().into()
    }

    fn value(&self) -> &Self {
        self
    }
}

struct TimeField {
    value: Entity<InputState>,
    unit: Entity<SelectState<Vec<&'static str>>>,
}

impl TimeField {
    fn new(value: &str, unit: usize, window: &mut Window, cx: &mut Context<RandomUtils>) -> Self {
        Self {
            value: cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned())),
            unit: cx.new(|cx| {
                SelectState::new(
                    UNITS.map(|(label, _)| label).to_vec(),
                    Some(IndexPath::new(unit)),
                    window,
                    cx,
                )
            }),
        }
    }

    fn read(&self, field: &str, cx: &App) -> Result<u64, String> {
        let unit = self.unit.read(cx).selected_index(cx).map_or(0, |i| i.row);
        settings::milliseconds(&self.value.read(cx).value(), unit, field)
    }

    fn render(&self, label: &'static str, disabled: bool) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_shrink_0()
            .child(hint(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&self.value)
                            .w(px(92.))
                            .flex_shrink_0()
                            .disabled(disabled),
                    )
                    .child(
                        // Select fills its parent, so size the wrapper rather than the select.
                        div()
                            .w(px(132.))
                            .h_8()
                            .flex_shrink_0()
                            .child(Select::new(&self.unit).disabled(disabled)),
                    ),
            )
    }
}

struct RandomUtils {
    target: Entity<SelectState<Vec<Target>>>,
    keys: Entity<InputState>,
    times: [TimeField; 4],
    duration: TimeField,
    forever: bool,
    pause_on_focus_loss: bool,
    run: Option<Run>,
    stopping: bool,
    status: String,
    error: bool,
}

impl RandomUtils {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let windows = native::windows();
        Self {
            target: cx.new(|cx| SelectState::new(windows, None, window, cx)),
            keys: cx.new(|cx| InputState::new(window, cx).default_value("W, A, S, D")),
            times: [("250", 0), ("900", 0), ("60", 0), ("180", 0)]
                .map(|(value, unit)| TimeField::new(value, unit, window, cx)),
            duration: TimeField::new("30", 1, window, cx),
            forever: false,
            pause_on_focus_loss: true,
            run: None,
            stopping: false,
            status: "Choose a target window to start.".into(),
            error: false,
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.target.read(cx).selected_value().cloned();
        let windows = native::windows();
        let index = current.and_then(|target| windows.iter().position(|item| item == &target));
        self.status = if windows.is_empty() {
            "No windows found. Open your test window, then refresh."
        } else if index.is_some() {
            "Ready. Start will focus the selected window."
        } else {
            "Choose a target window to start."
        }
        .into();
        self.error = false;
        self.target.update(cx, |state, cx| {
            state.set_items(windows, window, cx);
            state.set_selected_index(index.map(IndexPath::new), window, cx);
        });
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.run.is_some() {
            return;
        }
        let start =
            || {
                let target =
                    self.target.read(cx).selected_value().cloned().ok_or(
                        "Choose a target window first. If it isn't listed, click Refresh.",
                    )?;
                let keys = settings::keys(&self.keys.read(cx).value())?;
                let [a, b, c, d] = &self.times;
                let times = [
                    a.read("Minimum interval", cx)?,
                    b.read("Maximum interval", cx)?,
                    c.read("Minimum hold", cx)?,
                    d.read("Maximum hold", cx)?,
                ];
                let duration = if self.forever {
                    None
                } else {
                    Some(self.duration.read("Run length", cx)?)
                };
                let settings = Settings::new(keys, times, duration, self.pause_on_focus_loss)?;
                let title = target.title.clone();
                Ok::<_, String>((title, native::start(target, settings)?))
            };
        match start() {
            Ok((title, run)) => {
                self.run = Some(run);
                self.error = false;
                self.status = format!("Running — sending only to {title}");
                let executor = cx.background_executor().clone();
                cx.spawn(async move |view, cx| {
                    loop {
                        executor.timer(Duration::from_millis(50)).await;
                        let pending = view.update(cx, |view, cx| {
                            if let Some(status) = view.run.as_mut().and_then(Run::poll) {
                                view.status = status;
                                view.run = None;
                                view.stopping = false;
                                cx.notify();
                            }
                            view.run.is_some()
                        });
                        if !matches!(pending, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                self.error = true;
                self.status = error;
            }
        }
        cx.notify();
    }
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(rgb(0x17212d))
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x2c3c50))
}

fn hint(text: &'static str) -> Div {
    div().text_sm().text_color(rgb(MUTED)).child(text)
}

fn label(text: &'static str) -> Div {
    div().font_weight(gpui::FontWeight::SEMIBOLD).child(text)
}

impl Render for RandomUtils {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.run.is_some();
        let status_color: Hsla = rgb(if self.error {
            0xffabab
        } else if running {
            0x98efd3
        } else {
            MUTED
        })
        .into();
        div().id("settings").size_full().overflow_y_scroll().bg(rgb(0x101822)).text_color(rgb(0xf0f5fc))
            .child(div().flex().flex_col().gap_2().p_4().mx_auto().max_w(px(740.))
                .child(card()
                    .child(label("Target window"))
                    .child(div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w_0().h_8()
                            .child(Select::new(&self.target).placeholder("Select a window").disabled(running)))
                        .child(Button::new("refresh").label("Refresh").outline().tab_stop(true).disabled(running)
                            .on_click(cx.listener(|view, _, window, cx| view.refresh(window, cx)))))
                    .child(label("Keys to randomize"))
                    .child(Input::new(&self.keys).disabled(running))
                    .child(hint("Separate keys with spaces or commas. Letters, digits, arrow keys, Space, Enter, and F1–F12 are supported.")))
                .child(card()
                    .child(label("Timing"))
                    .child(div().flex().gap_4()
                        .child(self.times[0].render("Minimum interval", running))
                        .child(self.times[1].render("Maximum interval", running)))
                    .child(div().flex().gap_4()
                        .child(self.times[2].render("Minimum hold", running))
                        .child(self.times[3].render("Maximum hold", running)))
                    .child(hint("Intervals are measured from one key-down to the next."))
                    .child(div().flex().gap_4().items_end()
                        .child(self.duration.render("Run length", running || self.forever))
                        .child(div().flex().flex_col().items_start().gap_1()
                            .child(Checkbox::new("forever").label("Run forever").checked(self.forever)
                                .disabled(running).tab_stop(true).on_click(cx.listener(|view, checked, _, cx| {
                                    view.forever = *checked;
                                    cx.notify();
                                })))
                            .child(Checkbox::new("pause-on-focus-loss").label("Pause when target loses focus")
                                .checked(self.pause_on_focus_loss).disabled(running).tab_stop(true)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    view.pause_on_focus_loss = *checked;
                                    cx.notify();
                                })))))
                    .child(hint("Unchecked: keep sending to the selected window in the background.")))
                .child(div().flex().items_center().gap_3()
                    .child(Button::new("start").label("Start").primary().tab_stop(true).disabled(running)
                        .on_click(cx.listener(|view, _, _, cx| view.start(cx))))
                    .child(Button::new("stop").label("Stop").outline().tab_stop(true).disabled(!running || self.stopping)
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(run) = &mut view.run {
                                run.stop();
                                view.stopping = true;
                                view.status = "Stopping…".into();
                                cx.notify();
                            }
                        })))
                    .child(div().ml_auto().text_sm().text_color(rgb(MUTED)).child(format!("Global stop: {STOP_SHORTCUT}"))))
                .child(div().text_sm().text_color(status_color).child(self.status.clone()))
                .child(div().flex().items_center().justify_between().gap_2()
                    .border_t_1().border_color(rgb(0x2c3c50)).pt_1()
                    .child(hint(BUILD_DETAILS))
                    .child(Button::new("author-website").label("by Chinoman10").link().xsmall().tab_stop(true)
                        .on_click(|_, _, cx| cx.open_url(AUTHOR_URL)))))
    }
}
