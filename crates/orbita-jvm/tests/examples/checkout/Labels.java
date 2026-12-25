package checkout;

final class Labels {
    static String name() {
        return "Items";
    }

    static void show(String label, int count, int price) {
        System.out.println(label + " " + count + " = " + price);
    }
}
