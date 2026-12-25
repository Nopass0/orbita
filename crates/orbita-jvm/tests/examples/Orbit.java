package demo;

/** A small Java 17 application. No Orbita-specific imports. */
public final class Orbit {
    private static int fibonacci(int n) {
        int a = 0, b = 1;
        for (int i = 0; i < n; i++) {
            int next = a + b;
            a = b;
            b = next;
        }
        return a;
    }

    public static void main(String[] args) {
        int n = args.length == 0 ? 10 : Integer.parseInt(args[0]);
        if (n < 0 || n > 46) {
            System.out.println("Use an integer from 0 to 46");
            return;
        }
        System.out.println("F(" + n + ") = " + fibonacci(n));
    }
}
