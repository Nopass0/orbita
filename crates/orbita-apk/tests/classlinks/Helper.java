package dev.orbita.classlinks;

/** Both implementations live in classes2.dex. */
final class Helper {
    static boolean empty(byte[] values) {
        return values.length == 0;
    }

    static boolean empty(int[] values) {
        return values.length == 0;
    }
}
