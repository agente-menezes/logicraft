# Oscilloscope

A bench scope repeatedly records a window around a trigger. The operator picks
the trigger source, edge, level and timing, then compares records on a common
axis. Persistence makes earlier records visible so repeated paths reinforce
each other and intermittent changes stand out. [Tektronix oscilloscope
primer](https://www.tek.com/en/documents/primer/oscilloscope-systems-and-controls)
· [Digital phosphor oscilloscope guide](https://www.tek.com/en/datasheet/digital-phosphor-oscilloscopes)

## Available now

1. Click the toolbar’s **Scope** button or press **F6**. In an analog circuit, use **Add signal…** in the scope to browse voltages and currents in the Inspector’s **Signals** tab. You can also plot live measurements from the Inspector or right-click a wire and choose **Plot voltage in scope**. In a digital circuit, right-click a wire or pin and choose **Add to timing view**. Open **More (…) → Signals** to control trace visibility.
   The **Undock** icon opens a separate, resizable window. The **Dock** icon
   and the window’s native close button return it to the workbench. The
   capture, zoom, cursors, and active analysis tool follow the scope.
2. Pick **More (…) → Trigger settings…**. Live scrolls without a trigger, Auto returns to
   the rolling view after 350 ms without a new sweep, Normal holds the last
   sweep, and Single captures one new sweep after arming. Pick a rising,
   falling, or either edge. Analog sources support a level and hysteresis in
   their measurement units. Record length, pre-trigger position, and holdoff
   control what surrounds the trigger and when the next sweep can start.
3. Compare sweeps at the orange **T** marker. Analog uses recorded simulation
   time, and digital can use simulation time or update order. Digital time
   view anchors the first complete record's time scale until the trigger is
   reconfigured. Digital traces grow to use the available height when only a
   few channels are visible. Ruler ticks align across the channels, and a
   guide follows the pointer to help compare edges. Scroll or pinch over a waveform to zoom around the pointer.
   Drag, scroll horizontally, or hold Shift while scrolling to pan. Double-click
   to fit the retained capture. Click to place cursor A and Shift-click to
   place cursor B. Use the follow control to return to live updates. The
   **More (…)** menu offers **Export CSV…** and, in digital circuits, **Export
   VCD…**. In a triggered mode, exports include the captured window.
4. Pick **More (…) → Persistence** to fade earlier waveforms over 750 ms or
   hold up to six. Live mode aligns history at the newest sample, and
   triggered modes align it at the trigger. Fading continues when you pause
   the simulation or freeze the foreground capture. The foreground and
   history use the same scale so earlier analog peaks remain visible.
5. Open **Measure** to see statistics for visible signals. Choose **Select
   range** and drag across the waveform, or Shift-drag to open the panel
   and place both cursors in one gesture. The highlighted A–B interval
   controls the measurements. With fewer than two cursors, measurements
   cover the visible window. Analog measurements include min, max,
   peak-to-peak, sample mean, and RMS. One-bit digital measurements
   include the percentage of time spent high. Frequency uses the time
   between observed rising crossings.
6. In the digital scope, open **Decode** and assign the captured
   single-bit signals. UART uses a chosen baud rate and 8N1 framing. I²C
   shows start, repeated start, stop, 7-bit address and direction, data, and
   ACK/NACK. SPI shows one 8-bit data lane with configurable sample edge,
   bit order and optional active-low select. Click an event in the panel to
   locate it with cursor A. Hover annotations in the waveform to see event
   details. Right-click a digital signal name to hide it or restore all
   signals. **More (…) → History depth** defaults to 96 updates and supports
   up to 2,048 for longer transactions. [NXP I²C specification](https://www.nxp.com/docs/en/user-guide/UM10204.pdf)
   · [Analog Devices logic analyzer tests](https://developer.analog.com/docs/scopy/latest/tests/plugins/m2k/logic_analyzer_tests.html)

## Proposed improvements

| Stage | Work | Verification |
| --- | --- | --- |
| Acquisition | Add segmented captures that retain every trigger event between UI snapshots, and expose time and voltage per division. | Each packet in a burst is retained at simulation rates above the UI's snapshot rate. Identical time and voltage divisions persist across runs. |
| Trigger types | Add pulse width, glitch, level window, digital pattern and protocol-field triggers. | Fixtures exercise exact threshold boundaries, minimum pulse widths, incomplete packets and pause/rearm behavior. |
| Display and measurement | Add per-channel vertical scale and offset, intensity density, min/max envelope downsampling, reference traces, spectrum view and saved measurement ranges. | Known sine, square and noisy signals match expected amplitudes, timing and spectrum. Large captures remain interactive. |
| Protocol analysis | Add simultaneous decoder lanes, UART framing variants, multi-lane SPI, extended I²C addressing, and decoder search and export. | Protocol fixtures and known-good captures produce the same decoded words and distinguish incomplete or invalid frames. |

The simulation worker evaluates the edge trigger on every recorded sample.
When the post-trigger samples complete, it retains that record for the scope,
so a one-shot pulse is captured after it has left the live history. Digital
history counts simulator updates and analog history counts recorded samples.
The worker holds one record until it publishes the next snapshot, about 120
times per second. Further edges in that interval are acquired only while they
remain in the live history, and holdoff is applied when the scope accepts a
record. Segmented records in the next stage remove this limit.
