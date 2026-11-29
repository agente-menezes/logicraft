"use strict";

const select = (selector) => document.querySelector(selector);
const data = (id) => JSON.parse(select(id).textContent);

for (const adder of document.querySelectorAll("[data-adder]")) {
  const inputs = adder.querySelector("fieldset");
  const inputA = adder.querySelector('[data-input="a"]');
  const inputB = adder.querySelector('[data-input="b"]');
  const rows = adder.querySelectorAll("tbody tr");
  const readout = adder.querySelector("[data-adder-result]");

  function updateAdder() {
    const a = Number(inputA.checked);
    const b = Number(inputB.checked);
    const sum = a ^ b;
    const carry = a & b;
    const bits = carry ? "10" : String(sum);
    for (const [name, value] of Object.entries({ a, b, sum, carry })) {
      adder.querySelector(`[data-net="${name}"]`).classList.toggle("high", Boolean(value));
    }
    rows.forEach((row, index) => row.toggleAttribute("data-active", index === 2 * a + b));
    readout.textContent = `${a} + ${b} = ${bits}₂ · Sum ${sum} · Carry ${carry}`;
  }

  inputs.addEventListener("change", updateAdder);
  inputs.disabled = false;
  updateAdder();
}

function chart(canvas, xTicks, yTicks) {
  const context = canvas.getContext("2d");
  if (!context) return null;
  const left = 55;
  const top = 18;
  const width = canvas.width - left - 27;
  const height = canvas.height - top - 37;
  const xMax = xTicks.at(-1);
  const yMin = yTicks[0];
  const yMax = yTicks.at(-1);
  const px = (value) => left + value * width / xMax;
  const py = (value) => top + (yMax - value) * height / (yMax - yMin);

  function grid() {
    context.clearRect(0, 0, canvas.width, canvas.height);
    const compact = canvas.clientWidth < 460;
    const tickSize = compact ? Math.max(22, 12 * canvas.width / canvas.clientWidth) : 17;
    context.font = `${tickSize}px system-ui`;
    context.fillStyle = "#d1ded7";
    context.strokeStyle = "#52665d";
    context.lineWidth = 1;
    context.beginPath();
    context.textAlign = "center";
    for (const [index, x] of xTicks.entries()) {
      context.moveTo(px(x), top);
      context.lineTo(px(x), top + height);
      if (!compact || index % 2 === 0 || index === xTicks.length - 1) {
        context.fillText(x, px(x), top + height + 25);
      }
    }
    context.textAlign = "right";
    for (const y of yTicks) {
      context.moveTo(left, py(y));
      context.lineTo(left + width, py(y));
      context.fillText(y, left - 9, py(y) + 6);
    }
    context.stroke();
  }

  function curve(valueAt, color, dash = []) {
    context.strokeStyle = color;
    context.lineWidth = 3;
    context.setLineDash(dash);
    context.beginPath();
    context.moveTo(px(0), py(valueAt(0)));
    for (let i = 1; i <= width; i++) {
      const x = i * xMax / width;
      context.lineTo(px(x), py(valueAt(x)));
    }
    context.stroke();
    context.setLineDash([]);
  }

  function samples(values, color) {
    context.fillStyle = color;
    const radius = values.length > 100 ? 2 : 4.5;
    for (const [x, y] of values) {
      context.beginPath();
      context.arc(px(x), py(y), radius, 0, 2 * Math.PI);
      context.fill();
    }
  }

  return { grid, curve, samples };
}

const waveform = select("#waveform");
if (waveform) {
  const plot = chart(waveform, [0, 10, 20, 30, 40, 50], [-5, -2.5, 0, 2.5, 5]);
  const frequency = select("#frequency");
  const controls = select("#rc-controls");

  function drawWaveform() {
    const hz = Number(frequency.value);
    const ratio = 2 * Math.PI * hz * 1000 * 10e-6;
    const gain = 1 / Math.hypot(1, ratio);
    const lag = Math.atan(ratio);
    const description = `Output ${(10 * gain).toFixed(2)} V peak-to-peak · ${(100 * gain).toFixed(1)}% of input · ${(lag * 180 / Math.PI).toFixed(1)}° behind`;
    select("#rc-result").textContent = description;
    waveform.setAttribute("aria-label", `Input and output voltage across 50 milliseconds at ${hz} Hz. ${description}.`);
    const angle = (milliseconds) => 2 * Math.PI * hz * milliseconds / 1000;
    plot.grid();
    plot.curve((t) => 5 * Math.sin(angle(t)), "#d9f1a9");
    plot.curve((t) => 5 * gain * Math.sin(angle(t) - lag), "#ffc18b", [8, 5]);
  }

  if (plot) {
    waveform.hidden = false;
    waveform.nextElementSibling.hidden = false;
    controls.disabled = false;
    frequency.addEventListener("change", drawWaveform);
    window.addEventListener("resize", drawWaveform);
    drawWaveform();
  }
}

function setPressed(buttons, active) {
  buttons.forEach((button) => button.setAttribute("aria-pressed", String(button === active)));
}

const stepChart = select("#step-chart");
if (stepChart) {
  const plot = chart(stepChart, [0, 5, 10, 15, 20, 25, 30, 35, 40], [0, 1, 2, 3, 4, 5, 6]);
  const recorded = data("#step-data");
  const analytical = (microseconds) => -5 * Math.expm1(-microseconds);

  let activeSamples = [];
  function drawStep() {
    plot.grid();
    plot.curve(analytical, "#d9f1a9");
    plot.samples(activeSamples, "#ffc18b");
  }

  if (plot) {
    stepChart.hidden = false;
    stepChart.nextElementSibling.hidden = false;
    select("#step-replay fieldset").disabled = false;
    const buttons = document.querySelectorAll("[data-series]");
    buttons.forEach((button) => button.addEventListener("click", () => {
      const samples = recorded[button.dataset.series];
      const [time, voltage] = samples.reduce((peak, point) => point[1] > peak[1] ? point : peak);
      const response = voltage > 5 + 1e-10 ? "overshoots the supply" : "stays within the supply";
      const description = `Peak ${voltage.toFixed(3)} V at ${Number(time.toFixed(2))} µs · ${response} · ${samples.length} samples`;
      setPressed(buttons, button);
      select("#step-result").textContent = description;
      stepChart.setAttribute("aria-label", `${button.textContent}. ${description}. Analytical reference and recorded sample dots.`);
      activeSamples = samples;
      drawStep();
    }));
    window.addEventListener("resize", drawStep);
    drawStep();
  }
}

const cpu = select("#cpu-replay");
if (cpu) {
  const cycles = data("#cpu-data");
  const explanations = {
    20: "The last operand byte arrives from ROM. The trace can now display the full instruction.",
    21: "The processor reads the old counter value from RAM.",
    22: "The processor writes the old value back to the same address. The stored byte is unchanged.",
    23: "The processor writes the incremented value to RAM. The next instruction reads it back.",
  };
  const buttons = cpu.querySelectorAll("[data-cycle]");
  buttons.forEach((button) => button.addEventListener("click", () => {
    const row = cycles[button.dataset.cycle];
    select("#cpu-cycle").textContent = `Cycle ${row.cycle}`;
    select("#cpu-instruction").textContent = row.instruction;
    select("#cpu-bus").textContent = `${row.operation} $${row.data} at $${row.address}`;
    select("#cpu-ram").textContent = `$${row.ram_before} → $${row.ram_after}`;
    select("#cpu-ram").classList.toggle("changed", row.ram_before !== row.ram_after);
    select("#cpu-explanation").textContent = explanations[row.cycle];
    setPressed(buttons, button);
  }));
  cpu.querySelector("fieldset").disabled = false;
}
