package rates;

public final class Price {
    public static int total(int count) {
        return total(count, 149);
    }

    private static int total(int count, int each) {
        return count * each;
    }
}
