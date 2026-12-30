package dev.orbita.origin;

/** Keep all three signed Java long values, without comparing unrelated clocks. */
public final class ClockSample {
    public final long utc, elapsed, awake;

    public ClockSample(long utc, long elapsed, long awake) {
        this.utc = utc;
        this.elapsed = elapsed;
        this.awake = awake;
    }

    public boolean ready() {
        return utc > 0 && elapsed >= 0 && awake >= 0;
    }
}
