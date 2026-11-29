"use strict";

const adder = document.querySelector("#adder-inputs");
const inputA = document.querySelector("#input-a");
const inputB = document.querySelector("#input-b");
const adderResult = document.querySelector("#adder-result");
const truthRows = Array.from(document.querySelectorAll("#truth-table tbody tr"));

function updateAdder() {
  const a = Number(inputA.checked);
  const b = Number(inputB.checked);
  adderResult.textContent = `Sum = ${a ^ b} · Carry = ${a & b}`;
  truthRows.forEach((row, index) => {
    row.toggleAttribute("data-active", index === 2 * a + b);
  });
}

adder.addEventListener("change", updateAdder);
adder.disabled = false;
updateAdder();

const controls = document.querySelector("#rc-controls");
const frequency = document.querySelector("#frequency");
const rcResult = document.querySelector("#rc-result");
const waveform = document.querySelector("#waveform");
const plot = waveform.getContext("2d");

function drawWaveform() {
  const ratio = Number(frequency.value);
  const gain = 1 / Math.hypot(1, ratio);
  const lag = Math.atan(ratio);
  const degrees = lag * 180 / Math.PI;
  const description = `Output amplitude ${(100 * gain).toFixed(1)}% · phase lag ${degrees.toFixed(1)}°`;
  rcResult.textContent = description;
  waveform.setAttribute(
    "aria-label",
    `Two periods of the input and output sine waves at ${ratio} times cutoff. ${description}.`,
  );

  const left = 24;
  const top = 20;
  const width = waveform.width - 2 * left;
  const height = waveform.height - 2 * top;
  const midpoint = top + height / 2;

  plot.clearRect(0, 0, waveform.width, waveform.height);
  plot.strokeStyle = "#43554f";
  plot.lineWidth = 1;
  plot.beginPath();
  for (let division = 0; division <= 8; division += 1) {
    const x = left + division * width / 8;
    plot.moveTo(x, top);
    plot.lineTo(x, top + height);
  }
  for (let division = 0; division <= 4; division += 1) {
    const y = top + division * height / 4;
    plot.moveTo(left, y);
    plot.lineTo(left + width, y);
  }
  plot.stroke();

  function trace(amplitude, phase, color, dash) {
    plot.strokeStyle = color;
    plot.lineWidth = 3;
    plot.setLineDash(dash);
    plot.beginPath();
    plot.moveTo(left, midpoint - Math.sin(-phase) * amplitude * height * 0.43);
    for (let x = 1; x <= width; x += 1) {
      const angle = 4 * Math.PI * x / width - phase;
      plot.lineTo(left + x, midpoint - Math.sin(angle) * amplitude * height * 0.43);
    }
    plot.stroke();
    plot.setLineDash([]);
  }

  trace(1, 0, "#d9f1a9", []);
  trace(gain, lag, "#ffc18b", [8, 5]);
}

if (plot) {
  frequency.addEventListener("change", drawWaveform);
  controls.disabled = false;
  drawWaveform();
  waveform.hidden = false;
  document.querySelector(".plot-key").hidden = false;
}
