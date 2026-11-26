use super::{
    Capture,
    acquisition::{Edge, Mode, Trigger},
};
use crate::{
    paint::{MINT, MINT_BG, MUTED},
    runtime::MAX_HISTORY_LENGTH,
    ui::{quantity_drag, segments, settings_group, settings_row, settings_window},
};
use eframe::egui::{self, Align, Context, Id, Layout, Rect, RichText, Stroke, Ui, pos2};

const WIDTH: f32 = 310.0;

pub(super) fn show<T: Capture>(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    open: &mut bool,
    trigger: &mut Trigger,
    live: &T,
    armed: bool,
) -> bool {
    let bounds = ctx.content_rect();
    let x = (anchor.right() - WIDTH).clamp(
        bounds.left(),
        (bounds.right() - WIDTH - 20.0).max(bounds.left()),
    );
    let y = (anchor.top() - 400.0).max(bounds.top() + 40.0);
    settings_window(
        ctx,
        id,
        "Trigger settings",
        pos2(x, y),
        WIDTH,
        open,
        |_| (),
        |ui| form(ui, trigger, live, armed),
    )
    .is_some_and(|(_, rearm)| rearm)
}

fn form<T: Capture>(ui: &mut Ui, trigger: &mut Trigger, live: &T, armed: bool) -> bool {
    settings_group(ui, "Acquisition", |ui| {
        let modes = [
            (Mode::Live, Mode::Live.label(), "Scroll continuously"),
            (
                Mode::Auto,
                Mode::Auto.label(),
                "Use triggers when available and scroll while waiting",
            ),
            (
                Mode::Normal,
                Mode::Normal.label(),
                "Hold the last triggered sweep",
            ),
            (
                Mode::Single,
                Mode::Single.label(),
                "Capture one new sweep after arming",
            ),
        ];
        segments(ui, &mut trigger.mode, &modes);
    });

    let sources: Vec<_> = live
        .channels()
        .filter(|(channel, _)| live.trigger_unit(*channel).is_some())
        .collect();
    if !sources
        .iter()
        .any(|(channel, _)| *channel == trigger.channel)
        && let Some((channel, _)) = sources.first()
    {
        trigger.channel = *channel;
        trigger.level = 0.0;
        trigger.hysteresis = 0.0;
    }

    let active = trigger.mode != Mode::Live;
    ui.add_enabled_ui(active, |ui| {
        settings_group(ui, "Edge trigger", |ui| {
            settings_row(ui, "Source", |ui| {
                let width = ui.available_width() - 1.0;
                let name = sources
                    .iter()
                    .find(|(channel, _)| *channel == trigger.channel)
                    .map_or("Add a signal", |(_, name)| *name);
                ui.add_enabled_ui(!sources.is_empty(), |ui| {
                    egui::ComboBox::from_id_salt("source")
                        .width(width)
                        .truncate()
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for &(channel, name) in &sources {
                                if ui
                                    .selectable_value(&mut trigger.channel, channel, name)
                                    .changed()
                                {
                                    trigger.level = 0.0;
                                    trigger.hysteresis = 0.0;
                                }
                            }
                        });
                });
            });
            settings_row(ui, "Slope", |ui| {
                segments(
                    ui,
                    &mut trigger.edge,
                    &[
                        (Edge::Rising, "Rising", "Trigger on a rising edge"),
                        (Edge::Falling, "Falling", "Trigger on a falling edge"),
                        (Edge::Either, "Either", "Trigger on either edge"),
                    ],
                );
            });
            if let Some(unit) = live
                .trigger_unit(trigger.channel)
                .filter(|unit| !unit.is_empty())
            {
                settings_row(ui, "Level", |ui| {
                    quantity_drag(
                        ui,
                        "Trigger level",
                        &mut trigger.level,
                        unit,
                        f64::NEG_INFINITY..=f64::INFINITY,
                        0.01,
                    );
                });
                settings_row(ui, "Hysteresis", |ui| {
                    quantity_drag(
                        ui,
                        "Trigger hysteresis",
                        &mut trigger.hysteresis,
                        unit,
                        0.0..=1e6,
                        0.01,
                    );
                });
            }
        });

        settings_group(ui, "Time window", |ui| {
            settings_row(ui, "Record length", |ui| {
                let width = ui.available_width() - 1.0;
                let samples = if trigger.samples == 0 {
                    T::DEFAULT_SWEEP
                } else {
                    trigger.samples
                };
                egui::ComboBox::from_id_salt("record length")
                    .width(width)
                    .truncate()
                    .selected_text(format!("{samples} samples"))
                    .show_ui(ui, |ui| {
                        let choices: &[usize] = if T::SUPPORTS_VCD {
                            &[
                                4,
                                8,
                                16,
                                32,
                                64,
                                96,
                                128,
                                256,
                                512,
                                1024,
                                MAX_HISTORY_LENGTH,
                            ]
                        } else {
                            &[64, 128, 256, 512, 1024, 1536]
                        };
                        for &samples in choices
                            .iter()
                            .filter(|&&samples| samples <= live.capacity())
                        {
                            ui.selectable_value(
                                &mut trigger.samples,
                                samples,
                                format!("{samples} samples"),
                            );
                        }
                    });
            });
            settings_row(ui, "Pre-trigger", |ui| {
                let width = ui.available_width() - 1.0;
                ui.spacing_mut().slider_width = (width - 49.0).max(44.0);
                ui.add(egui::Slider::new(&mut trigger.pretrigger, 0..=90).show_value(false))
                    .on_hover_text("Share of the record before the trigger");
                ui.label(
                    RichText::new(format!("{}%", trigger.pretrigger))
                        .monospace()
                        .size(12.0),
                );
            });
            settings_row(ui, "Holdoff", |ui| {
                quantity_drag(
                    ui,
                    "Trigger holdoff",
                    &mut trigger.holdoff_ms,
                    "ms",
                    0.0..=60_000.0,
                    0.1,
                );
            });
        });
    });

    if trigger.mode == Mode::Single {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if armed {
                    "Waiting for an edge"
                } else {
                    "Sweep captured"
                })
                .size(11.5)
                .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(
                    !sources.is_empty(),
                    egui::Button::new(RichText::new("Arm trigger").color(MINT))
                        .fill(MINT_BG)
                        .stroke(Stroke::new(1.0, MINT.gamma_multiply(0.4))),
                )
                .clicked()
            })
            .inner
        })
        .inner
    } else {
        false
    }
}
