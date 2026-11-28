//! Workbench analysis modes, scope and truth-table panels, and data encoding.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Analysis {
    Truth,
    Timing,
}

impl Workbench {
    pub(super) fn set_analysis(&mut self, action: Analysis) {
        let mode = (self.analysis != Some(action)).then_some(action);
        self.set_analysis_mode(mode);
        if mode == Some(Analysis::Timing) && self.circuit.analog.is_some() && !self.has_selection()
        {
            self.show_analog_signals();
        }
    }

    pub(super) fn set_analysis_mode(&mut self, mode: Option<Analysis>) {
        let trace = mode == Some(Analysis::Timing);
        if trace != (self.analysis == Some(Analysis::Timing)) {
            if !trace {
                self.scope_expanded = false;
            }
            if self.circuit.analog.is_none() {
                if !trace {
                    self.timing_view.channels_changed();
                }
                self.command(Command::ShowTrace(trace));
            } else if !trace {
                self.analog_timing_view = timing::ScopeView::default();
                self.command(Command::ClearAnalogTraces);
            }
        }
        self.analysis = mode;
    }

    fn analysis_csv(&self, analysis: Analysis) -> Option<String> {
        let mut csv = String::new();
        match analysis {
            Analysis::Truth => {
                let table = self.table.as_ref()?.as_ref().ok()?;
                csv_row(&mut csv, table.inputs.iter().chain(&table.outputs));
                for (inputs, outputs) in &table.rows {
                    csv_row(
                        &mut csv,
                        inputs.iter().chain(outputs).map(|signal| signal.display()),
                    );
                }
            }
            Analysis::Timing => {
                let frame = self.timing_view.frame(&self.sample);
                if frame.trace_channels.is_empty() || frame.trace.is_empty() {
                    return None;
                }
                csv_row(
                    &mut csv,
                    std::iter::once("Update").chain(
                        frame
                            .trace_channels
                            .iter()
                            .map(|channel| channel.label.as_str()),
                    ),
                );
                let range = self.timing_view.export_range(frame.trace.len());
                let first_update = timing::first_update(frame) + range.start as u64;
                for (row, sample) in frame.trace.range(range).enumerate() {
                    csv_row(
                        &mut csv,
                        std::iter::once((first_update + row as u64).to_string())
                            .chain(sample.iter().map(|signal| signal.display())),
                    );
                }
            }
        }
        Some(csv)
    }

    fn save_analysis_csv(&mut self, analysis: Analysis) {
        let Some(csv) = self.analysis_csv(analysis) else {
            return;
        };
        let label = if analysis == Analysis::Truth {
            "truth table"
        } else {
            "timing"
        };
        self.save_analysis_file(csv, label, "CSV spreadsheet", "csv");
    }

    fn save_timing_vcd(&mut self) {
        let frame = self.timing_view.frame(&self.sample);
        let range = self.timing_view.export_range(frame.trace.len());
        if let Some(contents) = timing::vcd(frame, range) {
            self.save_analysis_file(contents, "timing", "VCD waveform", "vcd");
        }
    }

    pub(super) fn truth_panel(&mut self, ui: &mut Ui) {
        if self.table.is_none() {
            self.table = self.truth_task.poll(self.runtime.revision(), &self.circuit);
            if self.table.is_none() {
                ui.ctx().request_repaint_after(SAMPLE_INTERVAL);
            }
        }
        let can_export = self.table.as_ref().is_some_and(Result::is_ok);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Truth table").size(16.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Close").clicked() {
                    self.set_analysis_mode(None);
                }
                if ui
                    .add_enabled(can_export, egui::Button::new("Export CSV…").small())
                    .clicked()
                {
                    self.save_analysis_csv(Analysis::Truth);
                }
            });
        });
        ui.separator();
        match self.table.as_ref() {
            Some(Ok(table)) => {
                egui::ScrollArea::both()
                    .show(ui, |ui| {
                        egui::Grid::new("truth values")
                            .striped(true)
                            .min_col_width(51.0)
                            .show(ui, |ui| {
                                for name in &table.inputs {
                                    text(ui, name, 13.0, BLUE);
                                }
                                for name in &table.outputs {
                                    text(ui, name, 13.0, MINT);
                                }
                                ui.end_row();
                                for (inputs, outputs) in &table.rows {
                                    for signal in inputs.iter().chain(outputs) {
                                        ui.label(
                                            RichText::new(signal.display())
                                                .monospace()
                                                .color(signal_color(*signal)),
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                    })
                    .inner
            }
            Some(Err(message)) => text(ui, *message, 13.0, MUTED),
            None => text(ui, "Generating truth table…", 13.0, MUTED),
        }
    }

    pub(super) fn scope_panel(&mut self, ui: &mut Ui) {
        let height = ui.available_height().max(0.0);
        let max = height * 0.75;
        let min = 205.0_f32.min(height * 0.45);
        let panel = if self.scope_expanded {
            egui::Panel::bottom("scope expanded")
                .exact_size(max)
                .resizable(false)
        } else {
            egui::Panel::bottom("scope")
                .default_size((height * 0.44).clamp(min, max))
                .size_range(min..=max)
                .resizable(true)
        };
        panel.frame(panel_frame(PANEL, 13, 5)).show(ui, |ui| {
            // Keep the chosen height even before the first sample arrives.
            ui.take_available_space();
            self.scope_toolbar(ui);
            if self.circuit.analog.is_some() {
                self.analog_scope(ui);
            } else {
                self.timing_view.show(ui, &self.sample);
            }
        });
    }

    pub(super) fn scope_toolbar(&mut self, ui: &mut Ui) {
        use timing::ScopeAction;

        let analog = self.circuit.analog.is_some();
        let action = if analog {
            let live = self.sample.analog.clone().unwrap_or_default();
            self.analog_timing_view
                .toolbar(ui, &live, &mut self.scope_expanded)
        } else {
            self.timing_view
                .toolbar(ui, &self.sample, &mut self.scope_expanded)
        };
        match action {
            Some(ScopeAction::Close) => self.set_analysis_mode(None),
            Some(ScopeAction::BrowseSignals) => self.show_analog_signals(),
            Some(ScopeAction::ExportCsv) if analog => self.save_analog_scope_csv(),
            Some(ScopeAction::ExportCsv) => self.save_analysis_csv(Analysis::Timing),
            Some(ScopeAction::ExportVcd) => self.save_timing_vcd(),
            Some(ScopeAction::TraceDepth(depth)) => {
                self.timing_view.maintain_history_depth(depth);
                self.command(Command::TraceDepth(depth));
            }
            None => {}
        }
    }
}

pub(super) fn csv_row(csv: &mut String, cells: impl IntoIterator<Item = impl AsRef<str>>) {
    for (index, cell) in cells.into_iter().enumerate() {
        if index != 0 {
            csv.push(',');
        }
        let cell = cell.as_ref();
        if cell.contains([',', '"', '\r', '\n']) {
            csv.push('"');
            csv.push_str(&cell.replace('"', "\"\""));
            csv.push('"');
        } else {
            csv.push_str(cell);
        }
    }
    csv.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_exports_quote_labels_and_keep_the_retained_update_numbers() {
        let ctx = Context::default();
        let mut editor = Workbench::new(&ctx, None, None);
        let mut circuit = editor.circuit.clone();
        circuit.nodes[0].label = r#"A,"left""#.into();
        editor.load(circuit, "CSV test".into(), None);
        editor.table = Some(TruthTable::analyze(&editor.circuit));
        let mut header = String::new();
        csv_row(&mut header, [r#"A,"left""#, "B", "SUM", "CARRY"]);
        assert_eq!(header, concat!(r#""A,""left""",B,SUM,CARRY"#, "\r\n"));
        assert_eq!(
            editor.analysis_csv(Analysis::Truth).unwrap(),
            format!("{header}0,0,0,0\r\n0,1,1,0\r\n1,0,1,0\r\n1,1,0,1\r\n")
        );

        editor.set_analysis_mode(Some(Analysis::Timing));
        for _ in 0..98 {
            editor.command(Command::SetInput(1, Signal::Bits(1, 1)));
        }
        let timing = editor.analysis_csv(Analysis::Timing).unwrap();
        assert!(timing.starts_with(&format!("Update,{header}3,1,1,0,1\r\n")));
        assert!(timing.ends_with("98,1,1,0,1\r\n"));
        assert_eq!(timing.lines().count(), 97);
    }
}
