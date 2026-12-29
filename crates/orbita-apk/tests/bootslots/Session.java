package dev.orbita.bootslots;

import android.content.Context;

/** Private to this process. This class lives in classes2.dex. */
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
