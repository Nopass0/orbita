/** A Java 8 application using integer arrays and string concatenation. */
public final class Sum {
    private static int sum(int[] values) {
        int total = 0;
        for (int value : values) {
            total += value;
        }
        return total;
    }

    public static void main(String[] args) {
        int[] values = {2, 3, 5, 8, 13};
        String label = args.length == 0 ? "Sum" : args[0];
        System.out.println(label + " = " + sum(values));
    }
}
