import de.neemann.digital.core.Model;
import de.neemann.digital.core.ObservableValue;
import de.neemann.digital.core.ObservableValues;
import de.neemann.digital.core.basic.Not;
import de.neemann.digital.core.element.ElementAttributes;
import java.util.Arrays;

public class DigitalGateBench {
    private static final int UPDATES = 4096;

    private static double replay(int lanes, int depth, int active, boolean verify) throws Exception {
        Model model = new Model();
        var sources = new ObservableValue[active];
        var endpoints = new ObservableValue[lanes];
        for (int lane = 0; lane < lanes; lane++) {
            var previous = new ObservableValue("input", 1).setValue(0);
            if (lane < active) sources[lane] = previous;
            for (int gate = 0; gate < depth; gate++) {
                var inverter = new Not(new ElementAttributes());
                inverter.setInputs(ObservableValues.ovs(previous));
                inverter.registerNodes(model);
                previous = inverter.getOutput();
            }
            endpoints[lane] = previous;
        }
        model.init();
        long start = System.nanoTime();
        long sum = 0;
        for (int update = 0; update < UPDATES; update++) {
            long level = (update + 1) & 1;
            for (var source : sources) source.setValue(level);
            model.doStep();
            for (int lane = 0; lane < lanes; lane++) {
                long read = endpoints[lane].getValue();
                if (verify && read != ((lane < active ? level : 0) ^ (depth & 1))) {
                    throw new IllegalStateException("bad output on " + update + ", lane " + lane);
                }
                sum += read;
            }
        }
        long elapsed = System.nanoTime() - start;
        long expected = (long) active * UPDATES / 2 + (long) (lanes - active) * (depth & 1) * UPDATES;
        if (sum != expected) throw new IllegalStateException("bad checksum");
        model.close();
        return (double) elapsed / UPDATES;
    }

    public static void main(String[] args) throws Exception {
        for (int[] shape : new int[][] {{16,31,16},{16,31,1},{176,1,176}}) {
            int lanes = shape[0], depth = shape[1], active = shape[2];
            replay(lanes, depth, active, true);
            for (int i = 0; i < 15; i++) replay(lanes, depth, active, false);
            double[] samples = new double[9];
            for (int i = 0; i < samples.length; i++) samples[i] = replay(lanes, depth, active, false);
            Arrays.sort(samples);
            System.out.printf("%d lanes, %d gates, %d active: %.1f ns/update [%.1f, %.1f]%n",
                    lanes, depth, active, samples[4], samples[0], samples[8]);
        }
    }
}
