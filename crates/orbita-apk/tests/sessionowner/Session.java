package dev.orbita.sessionowner;

import android.content.Context;

/** Shared only by the screens of this process. This class lives in classes2.dex. */
public abstract class Session {
    public static Context owner;

    public static void open(Context application) {
        if (owner == null && application != null) {
            owner = application;
        }
    }

    public static Context current() {
        return owner;
    }

    public static void close() {
        owner = null;
    }
}
