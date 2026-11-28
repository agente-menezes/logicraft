# Configurable op-amp and semiconductor models

This specification adds configurable device models to Logicraft, starting with op-amps and extending to diodes, BJTs, and MOSFETs. A part preset supplies a set of electrical parameters and enabled effects. Each instance can use the preset as supplied or override individual effects and parameters in the right-hand Inspector. Plots show the response of the configured model under stated test conditions.

The configurable op-amp provides Ideal and Generic presets, finite gain, rail-relative output swing, independent source and sink current limits, common-mode range diagnostics, small-signal bandwidth, and slew-rate limiting. The Inspector displays output swing and full-power response. The Generic model uses fixed headroom and current limits. The configurable discrete parts provide Generic and datasheet-based presets with independent effects and fixture plots.

## Components and presets

- Add a **Configurable op-amp** with inverting and noninverting inputs, output, positive supply, and negative supply. The supply connections define the rails for enabled rail-dependent effects. The **Ideal** preset works with the supply pins left open. If an enabled effect requires a rail and its pin is unconnected, report which connection is missing on the selected component.
- Keep the existing **Operational amplifier** and **741 transistor-level op-amp** as distinct components. Existing circuits and CircuitJS1 imports continue to instantiate their original parts with their saved values. A user places the new component explicitly.
- Provide **Ideal**, **Generic**, and an **LM101A** reference fit. Ideal disables every effect. Generic starts with documented nominal settings. LM101A names the exact device and reference compensation used by the fit. Additional devices can share the model when their behavior fits the same equations.
- Applying a preset replaces the instance's model settings in one undoable edit. Changing a parameter or switch marks the instance as **Custom** and retains its source preset for reset and reference overlays. Turning an effect off preserves its values for the next time it is enabled. **Disable all effects** preserves all configured values and produces the same electrical behavior as Ideal.

## Electrical behavior

An enabled effect changes the equations used by both simulation and model previews. A disabled effect contributes no constraint, current, or state of its own. Settings remain independent. Coupled effects share the relevant terminal quantities and are solved together.

| Effect | Enabled | Disabled |
| --- | --- | --- |
| **Finite open-loop gain** | Apply the configured differential gain. A part may supply gain variation with rail voltage and temperature. | Use infinite gain in the unconstrained operating region. |
| **Output swing** | Bound output drive using separate high- and low-side headroom curves versus output current, with rail and temperature dependence where fitted. | Remove amplifier-imposed voltage clipping. |
| **Output current limiting** | Bound sourced and sunk current independently. Allow each limit to depend on output voltage and temperature where fitted. Output voltage yields to the circuit when a current limit is active. | Remove the amplifier's current bounds. |
| **Input common-mode range** | Apply separate rail-relative upper and lower input limits and the preset's documented out-of-range response. If the response is unspecified, flag the point as outside the model's valid range. | Differential behavior is independent of common-mode voltage. |
| **Small-signal bandwidth** | Apply the preset's compensation dynamics. The generic model offers a dominant-pole parameter. | Remove small-signal compensation dynamics. |
| **Slew-rate limiting** | Bound positive and negative rates of change of the internal output drive. Derive full-power bandwidth from the resulting response. | Remove the large-signal rate bound. Small-signal dynamics still apply when enabled. |
| **Input offset and bias** | Apply configurable input offset voltage and separate input currents, with supply, common-mode, and temperature dependence where fitted. Expose voltage offset and input currents as separately switchable effects. | Zero input offset and zero modeled input current for the respective disabled effect. |
| **Supply current** | Load the supply pins using the preset's quiescent current and the applicable sourced or sunk output current. | Draw no current from the supply pins. |

In all-off mode the op-amp is a nullor in modified nodal analysis. Stamp zero differential input voltage and introduce an unconstrained output branch current. The inputs draw zero current. With feedback, finite gain and output limits relax the corresponding ideal equations only as configured. When the model uses infinite gain and clipping or current limiting takes over, replace the zero differential input constraint with the active output limit. Resolve transitions consistently in DC and transient analysis. Report incompatible or underdetermined ideal circuits through the analog diagnostic path, with the component identified when possible.

When clipping and current limiting are enabled together, the load line determines which limit is active. Use one sign convention throughout, with positive output current flowing from the amplifier into the load. Keep sourcing and sinking independent. A test circuit may exercise one limit with the other disabled, even at settings a physical part could never sustain.

Use the instance's configured temperature for temperature-dependent parameters. Input clamp conduction, overload recovery, thermal shutdown, damage, and noise can be added as separate effects when their behavior is specified and supported by reference data. Common-mode range status alone gives no prediction of phase reversal or latch-up. For the LM101A first fit, represent standard 30 pF compensation as an internal equivalent. A future externally compensated variant needs real compensation pins and circuit equations that respond to the connected network. The LM101A datasheet shows where the single-pole, two-pole and feedforward configurations differ. [TI compensation circuits](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf#page=8)

## Inspector

Use the existing analog **Properties** and **Live measurements** sections. Put the preset selector and the **Disable all effects** action above the effects. Each effect row has an on/off control, a short name, and an expandable editor with units and valid ranges. Show scalar values and, where the model uses a table, editable breakpoints. Require finite coordinates, strictly increasing independent values, and physically valid dependent values. Keep the last valid settings when an edit fails and show an inline reason. Parameter edits and toggles use the editor's undo and redo path.

Add a collapsible **Characteristic curves** section between Properties and Live measurements. Use one plot at a time with a selector, axis units, source/sink labels where applicable, and a cursor readout. Start with these plots.

Fit the existing 245- and 276-point Inspector widths. Budget for about 213 and 244 points of content after panel padding. Stack preset actions and plot conditions vertically when their labels or values would otherwise wrap awkwardly. Keep each effect's name and switch on one row when they fit, with its expanded parameters below. Use the pane's vertical scrolling. Keep one plot visible, reduce tick density at narrow widths, and place legends, cursor values, and reference conditions below the plot where they can wrap.

| Plot | Conditions and displayed quantities |
| --- | --- |
| **Output swing vs. output current** | Show the reachable output-voltage envelope with both polarities. Expose the two supply voltages and temperature. Show the voltage-clipping and current-limit knees when active. |
| **Maximum undistorted output swing vs. frequency** | Sweep sine-wave amplitude in a closed-loop fixture. Show peak-to-peak output swing just before steady-state clipping, current limiting or slew limiting begins, on a logarithmic frequency axis. Expose supply voltages, temperature, load and fixture gain, and state the DC bias. Match the reference fixture and label any difference in criterion when overlaying TI data. |

Plot conditions are explicit controls for a reference test. Editing them does not change the wired circuit or the instance temperature. Model edits update the plot while simulation is paused. Where a disabled limit leaves no finite bound, show **Unlimited in this model** instead of inventing an axis-bound curve. Hide inactive model curves or label them as inactive if explicitly displayed for comparison. The live circuit continues to have its own voltages, currents, and measurements.

The output swing fixture returns ordered source and sink series in signed amperes and volts. Each sample has its own status. Plot finite endpoints for **Bounded** samples and keep the exact current-limit knee visible. Leave gaps for **Unbounded** samples, **Infeasible** currents beyond the enabled limit, and **Unsupported** test conditions. The cursor readout identifies the status so an infeasible operating point is distinguishable from a gap in model coverage.

Offer a **Datasheet reference** overlay when the source has a curve for the same test conditions. Label the part, figure, conditions and whether it is typical or guaranteed. If the conditions differ, identify the mismatch and leave the overlay off by default. Preserve source points separately from fitted parameters. Show which ranges are characterized. Use bounded interpolation within measured ranges, and explicitly mark any extrapolated or unsupported region.

The first reference overlay uses digitized points from the 25 °C curve in TI Figure 11 at ±15 V. The datasheet plots magnitudes on both axes, so the Inspector mirrors the reference curve for the two polarities. Previewing different rails hides the overlay. [TI current-limiting curves](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf#page=6)

## Model libraries

Open **Model libraries…** from the analog component library or from a configurable component's Inspector. Create a library, copy a bundled preset, or use **Save component as preset** to start from the selected component's settings. Edit a preset's name, effects, and parameters in the library window. Apply a saved preset through **Model preset** in the Inspector.

Logicraft bundles the factory presets in [op-amps.json](../model-libraries/op-amps.json) and [discrete.json](../model-libraries/discrete.json). User libraries are separate JSON files under `~/Library/Application Support/Logicraft/Model Libraries` on macOS, `%APPDATA%\Logicraft\Model Libraries` on Windows, and `$XDG_DATA_HOME/logicraft/Model Libraries` on Linux (default `~/.local/share`). Use **Import JSON** and **Export JSON** to share user libraries, and **Reload JSON** after editing the files on disk.

Each library has `format` set to `logicraft-model-library`, `version` set to `1`, a `name`, and a `presets` array. A preset stores a positive `revision`, a stable numeric `id`, a `name`, a `family` (`opAmp`, `diode`, `bjt`, or `mosfet`), an array of `enabledEffects`, and a `parameters` object with case-sensitive names and numeric values in the Inspector units. `negative` is optional for PNP and P-channel models. IDs below 256 are reserved for bundled presets. Keep the ID stable and increase the revision when editing a preset externally.

Each circuit saves its applied values and the preset's provenance. Library edits affect future applications of the preset. To update a component that uses an earlier revision, explicitly apply the current preset in the Inspector. Circuits with missing libraries still use their saved settings.

## Solver and file format

- Store the enabled effects and effective values in a typed, optional configuration on the new analog kind. Record the source preset identifier and revision as provenance. A saved circuit must reproduce its settings after a preset revision and work offline. A missing or retired preset only removes the reset target or overlay when the effective values are present.
- Resolve presets and validate configuration on edit or compile. Use the same resolved model and constitutive equations for solver stamping and previews. Use isolated test fixtures for response sweeps, with no mutation of the live solver or circuit time. Cache plot results by effective model and preview conditions and refresh only the visible plot.
- Validate the configuration when loading a file. Normalize documented numeric ranges consistently with the native format. Reject malformed curves or unsupported model encodings with a component-specific error. Extend the pinned defaults fixture for the new kind and properties. Preserve the defaults and meaning of existing files under the current compatibility rules. [Logicraft file format](file-format.md#compatibility)
- Treat toggles that change stamps or add/remove dynamic state as structural edits. Recompile through the existing analog path. Preserve state for compatible, continuously enabled effects where the editor supports it. Initialize newly enabled state from the operating point or last accepted output as appropriate. Advance dynamic state only when the solver accepts a timestep.

### Analytical models and closed-form stepping

Represent output swing and source/sink current limits with piecewise-linear curves when the fit meets the preset's error tolerance. Each segment gives an affine terminal relation at fixed supply and temperature. In a resistive circuit with affine relations in the selected regions, solve the linear system for those regions and check the result against every active region's bounds. Use continuous segments where the device response is continuous. Fit gain, offset, and bias drift with directly evaluable functions or piecewise interpolation. When their inputs are circuit unknowns, the resulting circuit equations can still require iteration.

For eligible first-order circuits, integrate each region analytically. A constant target produces an exponential in the linear region. With slew limiting active, the internal drive follows a ramp at the configured positive or negative rate. Compute the first region crossing inside the step, carry the state continuously across it, and integrate the remainder in the new region. For a constant target and time constant `τ`, the transition from ramp to exponential occurs when the target-to-drive difference reaches `τ` times the applicable slew rate in magnitude. The fit approximates the physical device. Closed-form stepping solves the fitted equations within a region, up to floating-point error.

Extend the existing Hybrid integration path only for circuits where the region equations are supported and the earliest crossing can be resolved reliably. A crossing may require bounded numerical root finding even when the waveform within each region is analytical. If the circuit has coupled nonlinear unknowns outside the supported cases, or the solver cannot verify the region or crossing, retry from the last accepted state through the numerical solver using the same device equations. Use those equations for the Inspector plots as well. [Logicraft analog solver](analog.md#exact-linear-integration)

## Diodes, BJTs, and MOSFETs

Reuse the preset, effect toggle, persistence, and plot controls for configurable semiconductor parts. Existing parts and imports retain their current equations and defaults. Each new family starts with a **Generic** preset using the existing conduction law and a named reference fit. Turning off all optional effects leaves the family's basic nonlinear conduction law active. The op-amp's **Ideal** preset has its own electrical contract.

| Device | Baseline conduction | Optional effects | Inspector plots |
| --- | --- | --- | --- |
| **Diode** | Exponential forward conduction and baseline reverse leakage. A Zener preset enables its reverse-breakdown law. | Series resistance, reverse breakdown, voltage-dependent junction capacitance, stored charge and reverse recovery, and temperature dependence of the static curve. | Forward and reverse I–V, capacitance versus reverse bias, and reverse current versus time in a specified commutation test. [1N4148 datasheet](https://assets.nexperia.com/documents/data-sheet/1N4148_1N4448.pdf#page=3) |
| **BJT** | Forward and reverse junction transport with fixed gain parameters. | Current-dependent gain, bias-dependent terminal capacitances, stored charge and saturation recovery, and temperature dependence of gain and junction currents. | Current gain versus collector current, collector current versus collector–emitter voltage at several base currents, and turn-off current versus time after saturation. [2N3904 datasheet](https://www.onsemi.com/download/data-sheet/pdf/2n3904-d.pdf) |
| **MOSFET** | Square-law channel in cutoff, linear, and saturation regions. Generic retains the existing channel-length modulation and body-diode settings. | Fitted transfer and output curves, voltage-dependent terminal charge, optional body-diode conduction and reverse recovery, and temperature dependence of threshold and on-resistance. | Drain current versus gate voltage, drain current versus drain voltage at several gate voltages, and gate voltage versus injected charge under a stated drain-supply and load condition. [Infineon MOSFET characteristics](https://www.infineon.com/technology/mosfets) |

Each effect has its own switch except where the same physical state produces multiple observables. Model MOSFET capacitance and the Miller plateau through a shared terminal-charge law. The gate-charge plot evaluates that law in its test circuit. Likewise, diode and BJT recovery follow from stored charge and the test circuit. Disabling charge storage removes that contribution while enabled depletion capacitance remains active. Body-diode reverse recovery requires body-diode conduction. Temperature dependence uses the instance's configured junction temperature. Self-heating requires a separate thermal model.

Fit static curves with evaluable functions or piecewise interpolation and validate them over the stated bias and temperature range. Use circuit terminal charge to compute displacement currents and conserve charge across terminals. The same equations drive the simulator and preview fixtures. Fixture controls include the relevant bias, temperature, drive waveform, and load. Label datasheet reference curves with their conditions and distinguish typical data from guaranteed limits. Apply the analytical solver eligibility and fallback rules above to these devices as well.

### Implemented preset fits

Select **Configurable diode**, **Configurable BJT**, or **Configurable MOSFET** in the analog library. Set a **Model preset** in the Inspector and expand **Characteristic curves**. The **Plot conditions** apply to the isolated fixture. The datasheet overlay appears as an option when the selected test conditions match the recorded reference points. The BJT and MOSFET also support PNP and P-channel polarity in custom models.

| Preset | Model and reference checks |
| --- | --- |
| **1N4148** | At 25 °C, maximum forward-voltage error was 1.8 mV over 2 µA to 80 mA. Maximum reverse-leakage error was 9.2% over 2 V to 95 V. The 10 mA forward-voltage curve is checked at 75 °C and 150 °C. The 1 ns commutation fixture measured 2 ns recovery with 10 mA forward drive, a 6 V reverse drive, and 100 Ω. [Vishay 1N4148, page 2](https://www.vishay.com/docs/81857/1n4148.pdf#page=2) |
| **2N3904** | Maximum current-gain error was 3.4% over 0.1 mA to 100 mA at 5 V and 25 °C. Gain at 1 mA is checked at −40 °C and 125 °C. The 3 V switching fixture at approximately 10 mA collector current and ±1 mA base drive measured 136 ns storage and 10 ns fall time with 2 ns steps. [onsemi 2N3904, pages 2–3](https://www.onsemi.com/download/data-sheet/pdf/2n3904-d.pdf#page=2) |
| **IRLZ44N** | Maximum transfer-current error was 18.8% over 2.35 V to 6.2 V gate drive at 25 V drain bias and 25 °C. The three published on-resistance test points and normalized resistance at 100 °C and 175 °C are checked. Maximum gate-voltage error was 0.081 V on the 28 V, 25 A gate-charge curve. The clamped, current-ramp body-diode fixture at 25 A and 100 A/µs measured 67 ns and 217 nC with 1 ns steps. [Infineon IRLZ44N, pages 2–4](https://www.infineon.com/assets/row/public/documents/24/49/infineon-irlz44n-datasheet-en.pdf#page=2) |

The point errors describe the compact fits against digitized typical curves. The switching results depend on the stated fixtures and sampling intervals. Thermal behavior uses the configured junction temperature and covers the reference conditions above. Device ratings and guaranteed production limits remain datasheet specifications.

### Device Inspector screenshots

- **1N4148 diode.** Forward current versus voltage, with the Vishay reference enabled. The selected diode’s effects include junction capacitance, stored charge, and voltage-dependent leakage. [Full-size screenshot](screenshots/1n4148-diode.png)

  [![1N4148 diode model properties, effects, and forward current versus voltage in the Logicraft Inspector](screenshots/1n4148-diode.png)](screenshots/1n4148-diode.png)

- **2N3904 BJT.** Current gain versus collector current, with the onsemi reference at 5 V and 25 °C. [Full-size screenshot](screenshots/2n3904-bjt.png)

  [![2N3904 transistor model properties and current gain curve overlaid on an onsemi reference in the Logicraft Inspector](screenshots/2n3904-bjt.png)](screenshots/2n3904-bjt.png)

- **IRLZ44N MOSFET.** Gate charge at 28 V and 25 A, with the Infineon reference showing the Miller plateau. [Full-size screenshot](screenshots/irlz44n-mosfet.png)

  [![IRLZ44N model effects and gate-charge curve overlaid on the Infineon reference in the Logicraft Inspector](screenshots/irlz44n-mosfet.png)](screenshots/irlz44n-mosfet.png)

## Delivery and acceptance

The initial electrical slice implements the Ideal and Generic presets with
finite gain, constant rail headroom, separate source and sink limits, and a
rail-relative input common-mode window.
Generic uses a gain of 100,000 V/V, 1.5 V headroom at each rail, and 25 mA
in either direction. Common-mode checking is off in both presets and starts
with 2 V of input headroom at each rail when enabled. The configurable kind
defaults to Ideal. The supply pins act as voltage references for output
swing and common-mode checking. Both the numerical and Hybrid paths check
the common-mode window at the sampled operating point and diagnose a range
violation without predicting device behavior outside the window.

The dynamic slice adds independent bandwidth and slew-rate controls. Both
effects start disabled, with 1 MHz unity-gain bandwidth and 0.5 V/µs slew
rates in both directions as editable starting values. The frequency plot
uses a steady-state sine in a noninverting fixture with ideal feedback
attenuation and a ground-referenced resistive load. Its reported
peak-to-peak envelope accounts for output headroom, current, input
common-mode range and both slew-rate bounds. A transient test exercises
the same model just below and above the predicted onset of slew limiting.

1. **Core model and first plot.** Deliver the generic and ideal presets, finite gain, output swing, current limiting, common-mode limits, per-effect switches, undo and redo, native save and reload, and the output swing plot.
2. **Dynamic model and first device fit.** Deliver independent bandwidth and slew switches, the frequency plot, the LM101A fit with standard compensation, and reference overlays. Record the actual digitized points, test conditions, and fit errors before marking the preset available. Fit and validate output swing on both polarities, current limiting over the available temperatures, and large-signal response under the stated compensation and load. [TI LM101A family datasheet](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf)
3. **Operating-condition effects.** Add the input offset, input current and supply current effects and condition-dependent fits where reference data supports them. Record which effects and operating ranges each preset covers.
4. **Discrete semiconductor models.** Add the configurable diode, BJT, and MOSFET models. For each family, deliver the baseline, a named preset fitted to static curves, and the matching Inspector plots before adding charge-storage effects and switching previews. Record fit errors and test conditions for each enabled effect in the named presets.

Acceptance cases for the relevant delivery stage follow.

- An all-off instance and the Ideal preset give the same result. A follower and an inverting amplifier match analytic closed-loop gains within declared solver tolerance, with zero input current and no clipping at an output above the nominal rail. An open-loop ideal amp with incompatible input voltages yields a diagnostic.
- With finite gain alone the closed-loop gain matches the finite-gain expression. With swing and current limiting enabled, a load sweep enters and leaves the expected limiting regions on each polarity. Turning either effect off removes its limit from both the circuit solution and preview. Repeat the assertions with both effects off.
- A common-mode sweep on each side of the allowed window gives the specified response or range diagnostic, and disabling the effect removes that restriction. A small-signal step and a large-signal step exercise bandwidth and slew independently, including both slew directions. Verify transient results converge as the timestep is reduced.
- Check piecewise-linear DC regions against a hand-calculated load line. For a first-order step that leaves slew limiting inside a timestep, compare crossing time, state continuity, and endpoint against the analytical ramp and exponential in both directions. Exercise numerical fallback in a circuit with coupled nonlinear devices and compare its accepted solution with a run that starts on the numerical path.
- For each fitted plot, the preset records the fit error and a numerical acceptance tolerance under the reference conditions. Sample operating points in independent solver fixtures and compare them with the preview and digitized reference. A typical curve's fit tolerance does not represent a production guarantee.
- Verify each discrete device's baseline against its existing conduction law. Under matching datasheet conditions, check diode reverse recovery and BJT saturation recovery against stated timing or waveform tolerances, and MOSFET gate charge through the Miller plateau against the reference curve. Verify charge conservation and timestep convergence. Confirm that disabling a dynamic effect removes its switching contribution while preserving DC behavior and other enabled effects.
- Toggling effects off and back on restores their values. Undo and redo, duplicate, save and reload, and a simulated preset revision preserve the expected instance behavior. Invalid values leave the last valid model active. Existing generic-op-amp examples, 741 tests and CircuitJS1 import fixtures retain their behavior.
- At 213 and 244 points of usable Inspector width, verify the longest effect and plot labels, both axis units, an enabled comparison, and a keyboard-edited parameter. Each control remains reachable by vertical scrolling, with no horizontal scrolling or forced pane widening.
