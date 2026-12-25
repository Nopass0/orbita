package checkout;

import rates.Price;

/** A multi-class executable JAR. Helpers have different access levels. */
public final class Order {
    public static void main(String[] args) {
        int count = args.length == 0 ? 3 : Integer.parseInt(args[0]);
        if (count < 0 || count > 100) {
            System.out.println("Use 0 to 100 items");
            return;
        }
        String label = Labels.name();
        // Equal literals in distinct constant pools denote the same object.
        if (label != "Items") {
            System.out.println("Different literal");
            return;
        }
        Labels.show(label, count, Price.total(count));
    }
}
