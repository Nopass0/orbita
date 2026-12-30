package dev.orbita.origin;

/** Ordinary APK code. Let an invalid provider terminate initialization. */
public final class AuthorityChecks {
    public static void require(Object info, String message) {
        if (info == null) missing(message);
    }

    public static void missing(String message) {
        throw new NullPointerException(message);
    }

    public static void invalid(String message) {
        throw new IllegalStateException(message);
    }
}
