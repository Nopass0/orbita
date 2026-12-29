package dev.orbita.blocks;

/** Count complete or partial blocks, including the final short block. */
public final class BlockPlan {
    private final int unit;

    public BlockPlan() {
        this(0, 1, null);
    }

    public BlockPlan(int value, int defaults, Object unused) {
        this((defaults & 1) != 0 ? 4096 : value);
    }

    public BlockPlan(Object unused) {
        this(65536);
    }

    public BlockPlan(int value) {
        unit = value;
    }

    public int blocks(int bytes) {
        return bytes == 0 ? 0 : 1 + (bytes - 1) / unit;
    }
}
