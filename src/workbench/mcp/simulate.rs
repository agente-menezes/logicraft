//! Tools that run the simulation, drive its inputs, and read its signals.
use super::{
    Args, Reply, flag, index_or, indices, integer, integration_id, kernel_id, node_index,
    signal_value, text,
};
use crate::analog::{Integration, Settings, TraceTarget, format_quantity};
use crate::circuit::{ButtonMode, Kind, Point, Signal, mask};
use crate::runtime::Command;
use crate::sim::Kernel;
use crate::terminal::KeyboardMode;
use crate::workbench::{Workbench, keycapture};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const MAX_STEPS: usize = 100_000;

impl Workbench {
    fn simulation_summary(&mut self) -> Value {
        self.settle();
        let mut summary = json!({"running": self.running, "updates": self.sample.updates});
        if let Some(settings) = self.circuit.analog {
            summary["step_ns"] = json!(settings.step_ns);
            summary["integration"] = json!(integration_id(settings.integration));
            if let Some(sample) = &self.sample.analog {
                summary["time_s"] = json!(sample.time);
                summary["solver_error"] = json!(sample.error);
            }
        } else {
            summary["kernel"] = json!(kernel_id(self.kernel));
            summary["oscillating"] = json!(self.sample.signals.oscillating);
        }
        summary
    }

    pub(super) fn tool_set_simulation(&mut self, a: &Args) -> Reply {
        if let Some(kernel) = text(a, "kernel")? {
            if self.circuit.analog.is_some() {
                return Err("`kernel` applies to digital circuits".into());
            }
            let kernel = match kernel {
                "changedSignals" => Kernel::Dirty,
                "combinationalPlan" => Kernel::Planned,
                "fullScan" => Kernel::FullScan,
                other => {
                    return Err(format!(
                        "kernel must be changedSignals, combinationalPlan or fullScan, not `{other}`"
                    ));
                }
            };
            if kernel != self.kernel {
                self.kernel = kernel;
                self.command(Command::SetKernel(kernel));
            }
        }
        let integration = text(a, "integration")?;
        let step = a.get("step_ns").filter(|value| !value.is_null());
        if integration.is_some() || step.is_some() {
            self.root_editable()?;
            let mut settings = self
                .circuit
                .analog
                .ok_or("`integration` and `step_ns` apply to analog circuits")?;
            if let Some(integration) = integration {
                settings.integration = match integration {
                    "trapezoidal" => Integration::Trapezoidal,
                    "backwardEuler" => Integration::BackwardEuler,
                    "hybrid" => Integration::ExactRcRl,
                    other => {
                        return Err(format!(
                            "integration must be trapezoidal, backwardEuler or hybrid, not `{other}`"
                        ));
                    }
                };
            }
            if let Some(step) = step {
                let range = Settings::STEP_RANGE;
                settings.step_ns = u32::try_from(integer(step, "`step_ns`")?)
                    .ok()
                    .filter(|step| range.contains(step))
                    .ok_or_else(|| {
                        format!("step_ns must be {} to {}", range.start(), range.end())
                    })?;
            }
            if Some(settings) != self.circuit.analog {
                self.edit(|circuit| circuit.analog = Some(settings));
            }
        }
        if let Some(running) = a.get("running").and_then(Value::as_bool)
            && running != self.running
        {
            self.toggle_run();
        }
        if flag(a, "restart") {
            self.rebuild(false, None);
        }
        Ok(self.simulation_summary())
    }

    pub(super) fn tool_step(&mut self, a: &Args) -> Reply {
        let count = index_or(a, "count", 1)?.clamp(1, MAX_STEPS);
        for _ in 0..count {
            self.step();
        }
        let mut summary = self.simulation_summary();
        summary["steps"] = json!(count);
        Ok(summary)
    }

    fn source_signal(&self, index: usize, value: &Value) -> Result<Signal, String> {
        let node = &self.visible_circuit().nodes[index];
        let bits = node.bits;
        let number = match value {
            Value::String(text) if text.eq_ignore_ascii_case("z") => {
                if !node.can_float() {
                    return Err(format!("component {index} cannot be disconnected (Z)"));
                }
                return Ok(Signal::Z);
            }
            Value::String(text) => {
                crate::circuit::number(text).ok_or_else(|| format!("`{text}` is not a number"))?
            }
            Value::Bool(level) => u64::from(*level),
            other => other.as_u64().ok_or_else(|| {
                format!(
                    "a value is a non-negative integer, a number as text, or \"Z\", not {other}"
                )
            })?,
        };
        if number & !mask(bits) != 0 {
            return Err(format!(
                "{number} does not fit the {bits} bit(s) of component {index}"
            ));
        }
        Ok(Signal::Bits(number, bits))
    }

    /// For W writes, P public ports, B bytes of parsed and formatted strings,
    /// and instance depth D, planning and serialization use expected
    /// O(W + P + B + D) time and space. Propagation is handled by the worker.
    pub(super) fn tool_set_inputs(&mut self, a: &Args) -> Reply {
        if self.circuit.analog.is_some() {
            return Err("set_inputs drives digital inputs. Use press for analog switches and update_component for source values.".into());
        }
        let values = a
            .get("values")
            .and_then(Value::as_array)
            .ok_or("`values` must be an array of {component, value}")?;
        let circuit = self.visible_circuit();
        let in_instance = self.module_view().is_some();
        let public_inputs: HashSet<_> = self
            .module_view()
            .into_iter()
            .flat_map(|view| &view.module.ports)
            .filter(|port| !port.output)
            .map(|port| port.node)
            .collect();
        let mut writes = Vec::with_capacity(values.len());
        for entry in values {
            let index = node_index(
                entry
                    .get("component")
                    .ok_or("each entry needs `component`")?,
                circuit.nodes.len(),
            )?;
            let kind = circuit.nodes[index].kind;
            if !matches!(kind, Kind::Input | Kind::DipSwitch) {
                return Err(format!(
                    "component {index} is a {}; set_inputs takes inputs and DIP switches",
                    kind.name()
                ));
            }
            if public_inputs.contains(&index) {
                return Err(format!("The parent drives component {index} through its public input."));
            }
            let value = entry.get("value").ok_or("each entry needs `value`")?;
            writes.push((index, self.source_signal(index, value)?));
        }
        let mut instance_values = HashMap::new();
        if in_instance {
            if !self.settle() || self.view_scope().is_none() {
                return Err("The active subcircuit has no current simulation frame.".into());
            }
            instance_values.extend(writes.iter().copied());
            self.queue_instance_inputs(
                writes.iter().map(|&(index, signal)| (index, Some(signal))).collect(),
            );
        } else {
            for &(index, signal) in &writes {
                self.set_live_input(index, signal);
            }
        }
        let sample_current = self.settle();
        let circuit = self.visible_circuit();
        let unsaved = writes.iter().any(|&(index, signal)| {
            let node = &circuit.nodes[index];
            signal != Signal::Bits(node.initial & mask(node.bits), node.bits)
        });
        let mut reply = json!({
            "set": writes
                .iter()
                .map(|&(index, _)| json!({
                    "component": index,
                    "label": circuit.nodes[index].label,
                    "value": sample_current.then(|| signal_value(if in_instance {
                        instance_values[&index]
                    } else {
                        self.sample.signals.source_value(index)
                    })),
                }))
                .collect::<Vec<_>>(),
            "running": self.running,
            "sample_current": sample_current,
        });
        if in_instance && !writes.is_empty() {
            reply["note"] = json!("These values are live in the instance. Edit the definition to change startup values.");
        } else if unsaved {
            reply["note"] = json!(
                "Live values are not saved with the circuit. To store a starting value, set the \
                 `initial` property with update_component."
            );
        }
        Ok(reply)
    }

    pub(super) fn tool_press(&mut self, a: &Args) -> Reply {
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            self.visible_circuit().nodes.len(),
        )?;
        let action = text(a, "action")?.unwrap_or("click");
        if !matches!(action, "click" | "press" | "release") {
            return Err(format!(
                "action must be click, press or release, not `{action}`"
            ));
        }
        let node = &self.visible_circuit().nodes[index];
        let kind = node.kind;
        let bit = a
            .get("bit")
            .filter(|value| !value.is_null())
            .map(|value| integer(value, "`bit`"))
            .transpose()?
            .map(|bit| u8::try_from(bit).map_err(|_| "`bit` is out of range".to_owned()))
            .transpose()?;
        if self.module_view().is_some() && kind == Kind::Input {
            return self.press_instance_input(index, action);
        }
        self.root_editable()?;
        let did = match kind {
            Kind::Analog(part) if node.analog.toggle_positions(part) > 0 => {
                match action {
                    "click" => self.command(Command::ToggleAnalogSwitch(index)),
                    held => self.command(Command::AnalogSwitchPressed(index, held == "press")),
                }
                "switch"
            }
            Kind::Clock => {
                self.pulse_clock(index);
                "clock pulse"
            }
            Kind::DigitKeypad if node.keypad_mode == crate::keypad::KeypadMode::Tone => {
                return Err(
                    "Tone-mode keypad keys are not available through press. Bus-mode keypads are."
                        .into(),
                );
            }
            Kind::DipSwitch | Kind::DigitKeypad => {
                let bit = bit.ok_or("name the switch or key with `bit`")?;
                let limit = if kind == Kind::DipSwitch {
                    node.bits
                } else {
                    16
                };
                if bit >= limit {
                    return Err(format!("`bit` must be below {limit}"));
                }
                if kind == Kind::DipSwitch && node.remember_dip {
                    let value = (node.initial ^ (1 << bit)) & mask(node.bits);
                    self.set_live_input(index, Signal::Bits(value, node.bits));
                } else {
                    self.command(Command::ToggleBit(index, bit));
                }
                "toggle"
            }
            Kind::Input => {
                self.command(Command::ToggleInput(index));
                "toggle"
            }
            kind if kind.button() => {
                let hold = node.button.mode == ButtonMode::Hold;
                match action {
                    "click" => {
                        self.command(Command::ButtonPressed(index, true));
                        if hold {
                            self.settle();
                            self.command(Command::ButtonPressed(index, false));
                        }
                    }
                    held => self.command(Command::ButtonPressed(index, held == "press")),
                }
                "button"
            }
            other => {
                return Err(format!(
                    "component {index} is a {}; press works on buttons, clocks, inputs, DIP switches, keypads and analog switches",
                    other.name()
                ));
            }
        };
        self.settle();
        let mut reply = json!({"component": index, "did": did, "action": action});
        if self.circuit.analog.is_none() {
            reply["value"] = signal_value(self.signal(index));
        } else if let Some(position) = self
            .sample
            .analog
            .as_ref()
            .and_then(|sample| sample.switches.get(index).copied().flatten())
        {
            reply["position"] = json!(position);
        }
        Ok(reply)
    }

    fn press_instance_input(&mut self, index: usize, action: &str) -> Reply {
        if action != "click" {
            return Err("Use `click` to toggle a one-bit input.".into());
        }
        let node = &self.visible_circuit().nodes[index];
        if self.module_view().is_some_and(|view| view.drives_from_parent(index)) {
            return Err(format!("The parent drives component {index} through its public input."));
        }
        if node.bits != 1 {
            return Err("Use `set_inputs` to drive an input wider than one bit.".into());
        }
        let (_, output) = node
            .positioned_pins()
            .find(|(pin, _)| pin.output)
            .ok_or("The input has no output pin.")?;
        if !self.settle() || self.view_scope().is_none() {
            return Err("The active subcircuit has no current simulation frame.".into());
        }
        self.queue_instance_inputs(vec![(index, None)]);
        let sample_current = self.settle();
        let mut reply = json!({
            "component": index, "did": "toggle", "action": action, "sample_current": sample_current,
        });
        if sample_current {
            reply["value"] = signal_value(self.visible_signal(output));
        }
        Ok(reply)
    }

    pub(super) fn tool_type_text(&mut self, a: &Args) -> Reply {
        self.root_editable()?;
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            self.circuit.nodes.len(),
        )?;
        let node = &self.circuit.nodes[index];
        let mode = match node.kind {
            Kind::Terminal if node.terminal.tx => KeyboardMode::Uart,
            Kind::Keyboard => node.terminal.keyboard_mode,
            Kind::Terminal => {
                return Err(format!(
                    "terminal {index} has no transmit pin; set `tx` to true to type into it"
                ));
            }
            other => {
                return Err(format!(
                    "component {index} is a {}; type_text takes a keyboard or a terminal",
                    other.name()
                ));
            }
        };
        let typed = text(a, "text")?.ok_or("missing `text`")?;
        self.release_keyboard();
        let mut capture = keycapture::Capture::new(index, mode, egui::Rect::EVERYTHING);
        let mut sent = 0;
        if mode == KeyboardMode::Uart {
            let output = capture.handle(
                &[egui::Event::Text(typed.to_owned())],
                egui::Modifiers::NONE,
            );
            sent = output.bytes.len();
            self.send_keys(index, output);
        } else {
            // A key matrix or PS/2 port sees each key go down and up.
            for character in typed.chars() {
                let Some((key, shift)) = key_for(character) else {
                    return Err(format!(
                        "`{character}` has no key on this keyboard; UART keyboards accept any ASCII text"
                    ));
                };
                let modifiers = if shift {
                    egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                for pressed in [true, false] {
                    let event = egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    };
                    let held = if pressed {
                        modifiers
                    } else {
                        egui::Modifiers::NONE
                    };
                    let output = capture.handle(&[event], held);
                    sent += output.bytes.len();
                    self.send_keys(index, output);
                    self.settle();
                }
            }
        }
        let output = capture.release();
        self.send_keys(index, output);
        self.settle();
        Ok(json!({"component": index, "characters": typed.chars().count(), "bytes_sent": sent}))
    }

    fn node_reading(&self, index: usize) -> Value {
        let node = &self.circuit.nodes[index];
        let mut reading = json!({
            "component": index,
            "kind": crate::format::kind_id(node.kind),
            "label": node.label,
        });
        if let Some(sample) = &self.sample.analog {
            if let Some((unit, value)) = sample.part_reading(index, node) {
                reading["reading"] =
                    json!({"value": value, "unit": unit, "text": format_quantity(value, unit)});
            }
            if let Some(current) = sample.measurement(TraceTarget::Current(index)) {
                reading["current_a"] = json!(current);
            }
            if let Some(position) = sample.switches.get(index).copied().flatten() {
                reading["position"] = json!(position);
            }
            reading["pins"] = node
                .positioned_pins()
                .map(|(pin, at)| {
                    json!({
                        "name": node.pin_name(&pin),
                        "at": [at.0, at.1],
                        "voltage": sample.voltage(at),
                    })
                })
                .collect();
        } else {
            let signal = self.signal(index);
            reading["value"] = signal_value(signal);
            if matches!(signal, Signal::Bits(_, _)) {
                reading["shown"] = json!(node.format_signal(signal));
            }
        }
        reading
    }

    fn point_reading(&self, at: Point) -> Value {
        let mut reading = json!({"at": [at.0, at.1]});
        if let Some(sample) = &self.sample.analog {
            reading["voltage"] = json!(sample.voltage(at));
            return reading;
        }
        let Some(scope) = self.view_scope() else {
            return reading;
        };
        match self.sample.signals.read_net(scope, at) {
            Some(net) => {
                reading["value"] = signal_value(net.signal());
                reading["net"] = json!(net.index);
                let widths: Vec<u8> = net.widths().collect();
                reading["widths"] = json!(widths);
                if let Some(issue) = net.issue() {
                    reading["issue"] = json!(issue);
                }
            }
            None => reading["note"] = json!("No pin or wire carries a signal at this point."),
        }
        reading
    }

    pub(super) fn tool_read_signals(&mut self, a: &Args) -> Reply {
        self.settle();
        let listed = indices(a, "components", self.circuit.nodes.len())?;
        let points = a
            .get("points")
            .and_then(Value::as_array)
            .map(|points| {
                points
                    .iter()
                    .map(|value| self.endpoint(value))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let analog = self.circuit.analog.is_some();
        let nodes = match listed {
            Some(nodes) => nodes,
            None if !points.is_empty() => Vec::new(),
            None if analog => (0..self.circuit.nodes.len())
                .filter(|&index| {
                    self.sample.analog.as_ref().is_some_and(|sample| {
                        sample
                            .part_reading(index, &self.circuit.nodes[index])
                            .is_some()
                    })
                })
                .collect(),
            None => self.scene.signals.clone(),
        };
        let mut reply = json!({
            "running": self.running,
            "updates": self.sample.updates,
            "components": nodes.iter().map(|&index| self.node_reading(index)).collect::<Vec<_>>(),
        });
        if !points.is_empty() {
            reply["points"] = points.iter().map(|&at| self.point_reading(at)).collect();
        }
        if let Some(sample) = &self.sample.analog {
            reply["time_s"] = json!(sample.time);
            if let Some(error) = sample.error {
                reply["solver_error"] = json!(error);
            }
        } else if self.sample.signals.oscillating {
            reply["oscillating"] = json!(true);
        }
        Ok(reply)
    }

    pub(super) fn tool_read_display(&mut self, a: &Args) -> Reply {
        self.settle();
        let circuit = self.visible_circuit();
        let index = node_index(
            a.get("component").ok_or("missing `component`")?,
            circuit.nodes.len(),
        )?;
        let node = &circuit.nodes[index];
        if node.kind == Kind::Analog(crate::analog::Part::CrtDisplay) {
            let [width, height] = node.analog.crt_size();
            let mut reply = json!({
                "component": index, "kind": "crt", "width": width, "height": height,
            });
            let row = a.get("row").filter(|value| !value.is_null());
            let row = row.map(|value| node_index(value, height)).transpose()?;
            let Some(frame) = self
                .sample
                .analog
                .as_ref()
                .and_then(|sample| sample.raster(index))
                .filter(|frame| frame.size == [width, height])
            else {
                reply["ready"] = json!(false);
                return Ok(reply);
            };
            reply["ready"] = json!(true);
            if let Some(row) = row {
                reply["row"] = json!(row);
            }
            let pixels = row.map_or(&frame.pixels[..], |row| {
                &frame.pixels[row * width..(row + 1) * width]
            });
            reply["lit_pixels"] = json!(pixels.iter().filter(|&&pixel| pixel != 0).count());
            if flag(a, "colors") && pixels.len() <= 16_384 {
                reply["rgb"] = json!(
                    pixels
                        .iter()
                        .map(|pixel| format!("{pixel:06x}"))
                        .collect::<Vec<_>>()
                );
            } else if flag(a, "colors") {
                reply["note"] = json!("Specify a row to read RGB values from this frame.");
            }
            return Ok(reply);
        }
        let scope = self
            .view_scope()
            .ok_or("this subcircuit is not simulated")?;
        let signals = &self.sample.signals;
        if let Some(terminal) = signals.terminal(scope, index) {
            let screen = &terminal.screen;
            let lines: Vec<String> = screen
                .cells
                .chunks(screen.columns.max(1))
                .map(|row| {
                    row.iter()
                        .map(|cell| match cell.byte {
                            byte @ 0x20..=0x7e => char::from(byte),
                            _ => ' ',
                        })
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect();
            let used = lines
                .iter()
                .rposition(|line| !line.is_empty())
                .map_or(0, |last| last + 1);
            return Ok(json!({
                "component": index,
                "kind": "terminal",
                "columns": screen.columns,
                "rows": screen.rows,
                "cursor": [screen.column, screen.row],
                "lines": lines[..used],
            }));
        }
        if let Some(pixels) = signals.matrix_pixels(scope, index) {
            let width = usize::from(node.matrix.width).max(1);
            let lit = pixels
                .iter()
                .filter(|&&pixel| pixel & 0x00ff_ffff != 0)
                .count();
            let mut reply = json!({
                "component": index,
                "kind": "matrix",
                "width": node.matrix.width,
                "height": node.matrix.height,
                "lit_pixels": lit,
            });
            if width <= 128 && pixels.len() <= 128 * 128 {
                reply["rows"] = pixels
                    .chunks(width)
                    .map(|row| {
                        row.iter()
                            .map(|&pixel| if pixel & 0x00ff_ffff != 0 { '#' } else { '.' })
                            .collect::<String>()
                    })
                    .collect();
            }
            if flag(a, "colors") {
                reply["rgb"] = pixels
                    .iter()
                    .map(|pixel| format!("{:06x}", pixel & 0x00ff_ffff))
                    .collect();
            }
            return Ok(reply);
        }
        if node.kind == Kind::MatrixDisplay {
            return Ok(json!({
                "component": index,
                "kind": "matrix",
                "width": node.matrix.width,
                "height": node.matrix.height,
                "lit_pixels": 0,
                "note": "The display shows no frame yet.",
            }));
        }
        if self.module_view().is_some() {
            return Err("Switch to the main tab to read this component.".into());
        }
        let mut reading = self.node_reading(index);
        reading["note"] = json!("This part has no screen; its value is shown instead.");
        Ok(reading)
    }

    pub(super) fn tool_list_issues(&mut self) -> Reply {
        self.settle();
        let mut issues = Vec::new();
        for (index, node) in self.circuit.nodes.iter().enumerate() {
            let problem = if let Some(error) = &node.module_error {
                Some(error.clone())
            } else if node.kind == Kind::Other {
                Some(format!("unsupported part `{}`", node.original_id))
            } else if node.kind == Kind::Subcircuit && !node.module_usable() {
                Some("the subcircuit definition is unusable".into())
            } else if node.library_options_unsupported() {
                Some("the part uses unsupported options".into())
            } else {
                None
            };
            if let Some(problem) = problem {
                issues.push(json!({"component": index, "label": node.label, "issue": problem}));
            }
        }
        if let Some(sample) = &self.sample.analog {
            if let Some(error) = sample.error {
                issues.push(json!({"issue": error}));
            }
            if sample.floating > 0 {
                issues.push(json!({
                    "issue": format!("{} node(s) have no path to ground", sample.floating),
                }));
            }
        } else {
            let signals = &self.sample.signals;
            let mut seen = std::collections::HashSet::new();
            let mut note = |at: Point| {
                if let Some(issue) = signals.issue_at(at)
                    && signals.scoped_net(0, at).is_none_or(|net| seen.insert(net))
                {
                    issues.push(json!({"at": [at.0, at.1], "issue": issue}));
                }
            };
            for at in signals.visible_conflict_points() {
                note(at);
            }
            for node in &self.circuit.nodes {
                for (_, at) in node.positioned_pins() {
                    note(at);
                }
            }
            if signals.oscillating {
                issues.push(json!({"issue": "The circuit is oscillating."}));
            }
            if signals.hierarchy_truncated {
                issues.push(
                    json!({"issue": "The subcircuit hierarchy is too deep and was cut off."}),
                );
            }
        }
        Ok(json!({"count": issues.len(), "issues": issues}))
    }
}

/// The key and shift state that types `character` on a US layout.
fn key_for(character: char) -> Option<(egui::Key, bool)> {
    use egui::Key;
    let plain = |key| Some((key, false));
    match character {
        'a'..='z' | 'A'..='Z' => {
            let name = character.to_ascii_uppercase().to_string();
            Key::from_name(&name).map(|key| (key, character.is_ascii_uppercase()))
        }
        '0'..='9' => Key::from_name(&character.to_string()).map(|key| (key, false)),
        ' ' => plain(Key::Space),
        '\n' | '\r' => plain(Key::Enter),
        '\t' => plain(Key::Tab),
        '\u{8}' => plain(Key::Backspace),
        '\u{1b}' => plain(Key::Escape),
        ',' => plain(Key::Comma),
        '.' => plain(Key::Period),
        '-' => plain(Key::Minus),
        '=' => plain(Key::Equals),
        ';' => plain(Key::Semicolon),
        '/' => plain(Key::Slash),
        '\\' => plain(Key::Backslash),
        '[' => plain(Key::OpenBracket),
        ']' => plain(Key::CloseBracket),
        '`' => plain(Key::Backtick),
        '\'' => plain(Key::Quote),
        _ => None,
    }
}
