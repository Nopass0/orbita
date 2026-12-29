package dev.orbita.pnginfo;

/** Two PNG colour types that share a property (direct RGB or an alpha channel). */
public final class ColorSet {
    private final int[] keys;

    public ColorSet(int first, int second) {
        int[] pair = new int[2];
        pair[0] = first;
        pair[1] = second;
        keys = pair;
    }

    public ColorSet(int capacity, int first, int second) {
        int[] pair = new int[capacity];
        pair[0] = first;
        pair[1] = second;
        keys = pair;
    }

    public int indexOf(int value) {
        if (keys[0] == value) return 0;
        if (keys[1] == value) return 1;
        return -1;
    }

    public boolean contains(int value) {
        return indexOf(value) >= 0;
    }
}
