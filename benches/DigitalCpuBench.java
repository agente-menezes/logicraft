import de.neemann.digital.cli.CircuitLoader;
import de.neemann.digital.core.Model;
import de.neemann.digital.gui.components.terminal.TerminalInterface;
import de.neemann.digital.gui.components.terminal.Terminal;
import java.util.Arrays;

public class DigitalCpuBench {
    static double replay(CircuitLoader loader) throws Exception {
        Model model = loader.createModel();
        StringBuilder transcript = new StringBuilder();
        TerminalInterface terminal = new TerminalInterface() {
            public void addChar(char value) { transcript.append(value); }
            public String getText() { return transcript.toString(); }
        };
        model.findNode(Terminal.class).getFirst().setTerminalInterface(terminal);
        model.init();
        var clock = model.getClocks().getFirst().getClockOutput();
        long start = System.nanoTime();
        for (int cycle = 0; cycle < 729; cycle++) {
            clock.setValue(1);
            model.doStep();
            clock.setValue(0);
            model.doStep();
        }
        long elapsed = System.nanoTime() - start;
        if (!terminal.getText().contains("6765")) {
            throw new IllegalStateException("Unexpected terminal output: " + terminal.getText());
        }
        model.close();
        return (double)elapsed / (729 * 2);
    }

    public static void main(String[] args) throws Exception {
        var loader = new CircuitLoader(args[0], false);
        for (int i = 0; i < 30; i++) replay(loader);
        double[] samples = new double[9];
        for (int i = 0; i < samples.length; i++) samples[i] = replay(loader);
        Arrays.sort(samples);
        System.out.printf("Digital headless ns/settled edge: %.1f; [%.1f, %.1f]%n",
                samples[4], samples[0], samples[8]);
    }
}
