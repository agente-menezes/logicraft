# Oscilloscope

A bench scope repeatedly records a window around a trigger. The operator picks
the trigger source, edge, level and timing, then compares records on a common
axis. Persistence makes earlier records visible so repeated paths reinforce
each other and intermittent changes stand out. [Tektronix oscilloscope
primer](https://www.tek.com/en/documents/primer/oscilloscope-systems-and-controls)
· [Digital phosphor oscilloscope guide](https://www.tek.com/en/datasheet/digital-phosphor-oscilloscopes)

## Available now

1. Click the toolbar’s **Scope** button or press **F6**. In an analog circuit, use **Add signal…** in the docked scope to browse voltages and currents in the Inspector’s **Signals** tab. You can also plot live measurements from the Inspector or right-click a wire and choose **Plot voltage in scope**. In a digital circuit, right-click a wire or pin and choose **Add to timing view**. The scope menu’s **Signals** submenu controls visibility of existing traces.
2. Pick **Scope → Trigger settings…**. Live scrolls without a trigger, Auto returns to
   the rolling view after 350 ms without a new sweep, Normal holds the last
   sweep, and Single captures one new sweep after arming. Pick a rising,
   falling, or either edge. Analog sources support a level and hysteresis in
   their measurement units. Record length, pre-trigger position, and holdoff
   control what surrounds the trigger and when the next sweep can start.
3. Compare sweeps at the orange **T** marker. Analog uses recorded simulation
   time, and digital can use simulation time or update order. Digital time
   view anchors the first complete record's time scale until the trigger is
   reconfigured. Both scopes support zoom, freeze, and A/B cursors. The scope’s download
   button offers **Export CSV…** and, in digital circuits, **Export VCD…**.
   In a triggered mode, exports include the captured window.
4. Pick **Scope → Persistence** to fade earlier waveforms over 750 ms or
   hold up to six. Live mode aligns history at the newest sample, and
   triggered modes align it at the trigger. Fading continues when you pause
   the simulation or freeze the foreground capture. The foreground and
   history use the same scale so earlier analog peaks remain visible.
   The measurements menu reports analog min, max, peak-to-peak, sample mean,
   and RMS, or digital time spent high. Frequency uses the time between
   observed rising crossings.
5. In the digital scope, pick **Scope → Decode** and assign the captured
   single-bit signals. UART uses a chosen baud rate and 8N1 framing. I²C
   shows start, repeated start, stop, 7-bit address and direction, data, and
   ACK/NACK. SPI shows one 8-bit data lane with configurable sample edge,
   bit order and optional active-low select. Hover a decoded annotation or
   click the decoder lane label to see the event list. **Scope → History
   depth** defaults to 96 updates and supports up to 2,048 for longer
   transactions. [NXP I²C specification](https://www.nxp.com/docs/en/user-guide/UM10204.pdf)
   · [Analog Devices logic analyzer tests](https://developer.analog.com/docs/scopy/latest/tests/plugins/m2k/logic_analyzer_tests.html)

## Proposed improvements

| Stage | Work | Verification |
| --- | --- | --- |
| Acquisition | Move trigger detection to the simulation worker, retain trigger events across UI snapshots, add segmented captures, and expose time and voltage per division. | A one-shot pulse or serial packet remains capturable at simulation rates above the UI's snapshot rate. Identical time and voltage divisions persist across runs. |
| Trigger types | Add pulse width, glitch, level window, digital pattern and protocol-field triggers. | Fixtures exercise exact threshold boundaries, minimum pulse widths, incomplete packets and pause/rearm behavior. |
| Display and measurement | Add per-channel vertical scale and offset, intensity density, min/max envelope downsampling, reference traces, spectrum view and measurement gates. | Known sine, square and noisy signals match expected amplitudes, timing and spectrum. Large captures remain interactive. |
| Protocol analysis | Add simultaneous decoder lanes, UART framing variants, multi-lane SPI, extended I²C addressing, and decoder search and export. | Protocol fixtures and known-good captures produce the same decoded words and distinguish incomplete or invalid frames. |

The current trigger scanner works from the retained simulation snapshots.
Digital history counts simulator updates and analog history counts recorded
samples. A short event that enters and leaves the ring between UI snapshots
can escape detection. This is the reason for worker-side acquisition and
segmented records in the next stage.
