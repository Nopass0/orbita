package dev.orbita.intervals;

/** Start and end are minutes since midnight. */
public final class Interval {
    private final int start;
    private final int end;

    public Interval(int start, int end) {
        this.start = start;
        this.end = end;
    }

    public int minutes() {
        return end - start;
    }
}
